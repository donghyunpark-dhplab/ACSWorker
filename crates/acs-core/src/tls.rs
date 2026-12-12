//! HTTPS for the ACS (A7): a test CA kept in the app's config folder, and a server certificate
//! issued from it at every start, on the spot, for the names a device on the desk may use.
//!
//! The CA stays between runs, so a device that checks the ACS's certificate needs its `ca.pem`
//! once. Its key is a test CA's key on this PC, not a password; it signs only ACSWorker's own
//! server certificates. The key stays in the user's own config folder (on Linux the folder is
//! 0700 and the key 0600; on Windows the profile's folder is the user's only) and is never logged
//! or exported. [`regenerate_ca`] replaces both files when the key may have leaked.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dhonomos_cwmp_server::acceptor_with_resolver;
use dhonomos_pki::tls::CertResolver;
use dhonomos_pki::{Ca, Profile};

/// The CA's common name.
const CA_NAME: &str = "ACSWorker test CA";
/// The server certificate's validity: new at every start, so short is enough.
const SERVER_DAYS: u32 = 30;
/// The USP EndpointID in the server certificate (TR-369 "self" authority).
const ENDPOINT_ID: &str = "self::acsworker";
/// The CA certificate's file in the TLS folder (what a device needs).
pub const CA_FILE: &str = "ca.pem";
/// The CA's private key, next to it (the name Dhonomos pki uses).
pub(crate) const CA_KEY_FILE: &str = "ca.key";

/// What the ACS needs to answer over TLS, and what the UI shows.
pub struct Tls {
    pub acceptor: tokio_rustls::TlsAcceptor,
    /// The server certificate, for the XMPP server's own acceptor.
    pub resolver: Arc<CertResolver>,
    /// The CA certificate to give a device.
    pub ca_file: PathBuf,
    /// The names in the server certificate.
    pub names: Vec<String>,
}

/// This PC's address on the route to the outside (no packet is sent): the address a device on the
/// same network most likely uses.
pub(crate) fn main_ipv4() -> Option<IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(s.local_addr().ok()?.ip())
}

/// The names of the server certificate: localhost and `domains` (the XMPP domain, which a device
/// checks the certificate against), the loopback addresses, and every address a device may use
/// (the bind address, or on 0.0.0.0 every IPv4 address of this PC).
pub fn server_names(hosts: impl IntoIterator<Item = IpAddr>, domains: &[String]) -> (Vec<String>, Vec<IpAddr>) {
    let mut ips = vec![IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V6(Ipv6Addr::LOCALHOST)];
    ips.extend(hosts);
    let mut seen = Vec::new();
    ips.retain(|ip| {
        let new = !seen.contains(ip);
        seen.push(*ip);
        new
    });
    let mut dns = vec!["localhost".to_owned()];
    dns.extend(domains.iter().filter(|d| !d.eq_ignore_ascii_case("localhost")).cloned());
    (dns, ips)
}

/// Makes `dir` if missing, readable by this user only on Unix.
fn private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Throws the CA in `dir` away and makes a new one: devices that trusted the old CA no longer
/// trust the ACS until they get the new `ca.pem`. A running ACS keeps its certificate until it
/// restarts.
pub fn regenerate_ca(dir: &Path) -> Result<(), String> {
    for name in [CA_FILE, CA_KEY_FILE] {
        match std::fs::remove_file(dir.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", dir.join(name).display())),
        }
    }
    private_dir(dir)?;
    Ca::load_or_create(dir, CA_NAME).map(|_| ()).map_err(|e| e.to_string())
}

/// Makes the CA in `dir` when there is none yet (as the first start would), so that its
/// `ca.pem` can go on a device before the ACS starts. An existing CA is left as it is.
pub fn ensure_ca(dir: &Path) -> Result<(), String> {
    private_dir(dir)?;
    Ca::load_or_create(dir, CA_NAME).map(|_| ()).map_err(|e| e.to_string())
}

/// Loads (or the first time makes) the CA in `dir` and issues a server certificate for `hosts`
/// and `domains`.
pub fn prepare(dir: &Path, hosts: impl IntoIterator<Item = IpAddr>, domains: &[String]) -> Result<Tls, String> {
    private_dir(dir)?;
    let (ca, _created) = Ca::load_or_create(dir, CA_NAME).map_err(|e| e.to_string())?;
    let (dns_names, ip_addresses) = server_names(hosts, domains);
    let profile = Profile {
        // Dhonomos pki puts a USP EndpointID in every certificate (a SAN URI); CWMP ignores it.
        endpoint_id: ENDPOINT_ID.into(),
        dns_names: dns_names.clone(),
        ip_addresses: ip_addresses.clone(),
        server: true,
        days: SERVER_DAYS,
    };
    let (chain, key) = ca.issue_chain(&profile).map_err(|e| e.to_string())?;
    let resolver = CertResolver::from_pem(&chain, &key).map_err(|e| e.reason)?;
    let acceptor = acceptor_with_resolver(resolver.clone()).map_err(|e| e.to_string())?;
    let names = dns_names.into_iter().chain(ip_addresses.iter().map(IpAddr::to_string)).collect();
    Ok(Tls { acceptor, resolver, ca_file: dir.join(CA_FILE), names })
}
