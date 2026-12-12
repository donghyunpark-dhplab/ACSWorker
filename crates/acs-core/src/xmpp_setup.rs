//! The XMPP account of a device, set up by the ACS itself (the owner's decision for 0.1.0, as
//! Dhonomos does it): with XMPP on, a TR-181 device that sends an Inform and has no XMPP session
//! gets an XMPP connection to this ACS in a few ordinary jobs, which the job list and the SOAP log
//! show like any other:
//!
//! 1. GetParameterValues `Device.XMPP.Connection.` with ManagementServer.ConnReqXMPPConnection and
//!    ConnReqAllowedJabberIDs, so the values before the change are in the SOAP log;
//! 2. the connection with this ACS's user name, or one without a user name, or a new one
//!    (AddObject); then its first server row, or a new one (AddObject);
//! 3. one SetParameterValues: the account, the domain, TLS, the server table with this PC's
//!    address, the Connection Request settings, and last `Enable`.
//!
//! The user name is the serial number in lower case (another device's already: with its OUI); the
//! password is derived from the test CA's key (HMAC-SHA256 with a purpose label, so the key's
//! signing use and this one stay apart), the same after a restart without being written anywhere,
//! new when the CA is made again; it is hidden in an export like every password. A device without `Device.XMPP.`, or one that
//! refuses a step, is left alone until the ACS starts again.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use crate::jobs::{Params, Request};

/// The keep-alive a device is asked for, in seconds (the server's idle timeout is a few of these).
const KEEPALIVE: &str = "30";

/// What the ACS needs to set up a device's XMPP account.
#[derive(Clone)]
pub(crate) struct SetupConfig {
    pub domain: String,
    pub port: u16,
    /// The ACS's bind address: the server address a device is given when it is one address.
    pub bind: IpAddr,
    /// The HMAC key the passwords come from (the test CA's key file).
    pub key: Vec<u8>,
    /// The device's UseTLS.
    pub use_tls: bool,
    /// Tells this key from another (a hash; the key itself stays here).
    pub key_id: u64,
}

impl std::fmt::Debug for SetupConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupConfig").field("domain", &self.domain).field("port", &self.port).finish_non_exhaustive()
    }
}

/// Where a device's set-up is: the job it waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Reading(u64),
    AddingConnection(u64),
    AddingServer { connection: u32, job: u64 },
    Setting(u64),
    Done,
    Failed,
}

impl Step {
    pub(crate) fn job(self) -> Option<u64> {
        match self {
            Step::Reading(j) | Step::AddingConnection(j) | Step::Setting(j) => Some(j),
            Step::AddingServer { job, .. } => Some(job),
            Step::Done | Step::Failed => None,
        }
    }
}

/// What a JID's local part takes here: `[a-z0-9._-]`, after lower-casing; other characters go.
fn localpart(s: &str) -> String {
    s.chars()
        .map(|c| c.to_ascii_lowercase())
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        .collect()
}

/// The XMPP user name of a device: its serial number as a local part, or with its OUI in front
/// when `taken` says another device has that name already.
pub(crate) fn account_for(oui: &str, serial: &str, taken: impl Fn(&str) -> bool) -> String {
    let plain = localpart(serial);
    let plain = if plain.is_empty() { "device".to_owned() } else { plain };
    if taken(&plain) { format!("{}-{plain}", localpart(oui)) } else { plain }
}

/// The password of `account`: HMAC-SHA256 with `key` of a purpose label and the account, the
/// first 24 hex digits (letters and digits only, which every device takes).
pub(crate) fn password_for(key: &[u8], account: &str) -> String {
    let k = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key);
    let tag = ring::hmac::sign(&k, format!("ACSWorker XMPP password v1\0{account}").as_bytes());
    tag.as_ref().iter().take(12).fold(String::new(), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The address of this PC a device at `device` reaches: the bind address when it is one, else
/// the source address of the route to the device (no packet is sent), so a device on the wired
/// network is not given the Wi-Fi address.
pub(crate) fn server_host(bind: IpAddr, device: IpAddr) -> IpAddr {
    if !bind.is_unspecified() {
        return bind;
    }
    if device.is_loopback() {
        return IpAddr::V4(Ipv4Addr::LOCALHOST);
    }
    let routed = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| s.connect(SocketAddr::new(device, 9)).and_then(|()| s.local_addr()));
    routed.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |a| a.ip())
}

/// Whether the device already holds every value of `set` (a SetParameterValues of
/// [`set_values`]) as `params` read it, its password aside: devices read a password back empty.
/// Booleans compare as values (`1` is `true`).
pub(crate) fn already_set(params: &Params, set: &Request) -> bool {
    let Request::SetValues { values } = set else { return false };
    let norm = |v: &str, ty: &str| match (ty, v) {
        ("boolean", "1" | "true") => "true".to_owned(),
        ("boolean", "0" | "false") => "false".to_owned(),
        _ => v.to_owned(),
    };
    values.iter().filter(|(name, ..)| !name.ends_with("Password")).all(|(name, value, ty)| {
        params.get(name).and_then(|p| p.value.as_deref()).is_some_and(|have| norm(have, ty) == norm(value, ty))
    })
}

/// The instances of `table` (`…Connection.` or `…Server.`) that `params` knows, in order.
fn instances(params: &Params, table: &str) -> Vec<u32> {
    let mut out: Vec<u32> =
        params.keys().filter_map(|n| n.strip_prefix(table)?.split('.').next()?.parse().ok()).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// After reading `Device.XMPP.Connection.`: the connection to use (ours, or one without a user
/// name), or `None` when a new one is needed.
pub(crate) fn pick_connection(params: &Params, account: &str) -> Option<u32> {
    let table = "Device.XMPP.Connection.";
    let user = |i: u32| params.get(&format!("{table}{i}.Username")).and_then(|p| p.value.clone());
    let all = instances(params, table);
    all.iter()
        .copied()
        .find(|&i| user(i).is_some_and(|u| u.eq_ignore_ascii_case(account)))
        .or_else(|| all.iter().copied().find(|&i| user(i).is_some_and(|u| u.is_empty())))
}

/// The first server row of connection `connection`, if any.
pub(crate) fn pick_server(params: &Params, connection: u32) -> Option<u32> {
    instances(params, &format!("Device.XMPP.Connection.{connection}.Server.")).first().copied()
}

/// The one SetParameterValues that sets connection `connection` (server row `server`) up for this
/// ACS. Each value is sent as the type the device reported for it, else the TR-181 type.
pub(crate) fn set_values(
    params: &Params,
    config: &SetupConfig,
    account: &str,
    host: IpAddr,
    connection: u32,
    server: u32,
) -> Request {
    let conn = format!("Device.XMPP.Connection.{connection}.");
    let srv = format!("{conn}Server.{server}.");
    let password = password_for(&config.key, account);
    let host = host.to_string();
    let port = config.port.to_string();
    let allowed = format!("{}@{}", dhonomos_xmpp::ACS_LOCALPART, config.domain);
    let list: [(String, &str, &str); 13] = [
        (format!("{conn}Username"), account, "string"),
        (format!("{conn}Password"), &password, "string"),
        (format!("{conn}Domain"), &config.domain, "string"),
        (format!("{conn}UseTLS"), if config.use_tls { "true" } else { "false" }, "boolean"),
        (format!("{conn}ServerConnectAlgorithm"), "ServerTable", "string"),
        (format!("{conn}KeepAliveInterval"), KEEPALIVE, "long"),
        (format!("{srv}ServerAddress"), &host, "string"),
        (format!("{srv}Port"), &port, "unsignedInt"),
        (format!("{srv}Enable"), "true", "boolean"),
        ("Device.ManagementServer.ConnReqXMPPConnection".into(), &conn[..conn.len() - 1], "string"),
        ("Device.ManagementServer.ConnReqAllowedJabberIDs".into(), &allowed, "string"),
        (format!("{conn}Resource"), "", "string"),
        // Last: the connection starts with all of the above in place.
        (format!("{conn}Enable"), "true", "boolean"),
    ];
    let values = list
        .into_iter()
        .map(|(name, value, tr181)| {
            let ty = params
                .get(&name)
                .and_then(|p| p.xsd_type.clone())
                .filter(|t| !t.is_empty())
                .map(|t| t.trim_start_matches("xsd:").to_owned())
                .unwrap_or_else(|| tr181.to_owned());
            (name, value.to_owned(), ty)
        })
        .collect();
    Request::SetValues { values }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Param;

    fn param(value: &str) -> Param {
        Param { value: Some(value.into()), ..Param::default() }
    }

    #[test]
    fn the_account_and_password_are_stable_and_safe() {
        assert_eq!(account_for("02ACE5", "ACSW-DEMO-0001", |_| false), "acsw-demo-0001");
        assert_eq!(account_for("02ACE5", "AB C@D/1", |_| false), "abcd1");
        assert_eq!(account_for("02ACE5", "S1", |n| n == "s1"), "02ace5-s1");
        let p = password_for(b"key", "dev");
        assert_eq!(p.len(), 24);
        assert_eq!(p, password_for(b"key", "dev"));
        assert_ne!(p, password_for(b"key", "dev2"));
        assert_ne!(p, password_for(b"other", "dev"));
    }

    #[test]
    fn our_connection_comes_first_then_a_free_one() {
        let mut params = Params::new();
        params.insert("Device.XMPP.Connection.1.Username".into(), param("operator"));
        params.insert("Device.XMPP.Connection.2.Username".into(), param(""));
        params.insert("Device.XMPP.Connection.3.Username".into(), param("DEV"));
        params.insert("Device.XMPP.Connection.3.Server.2.Port".into(), param("5222"));
        assert_eq!(pick_connection(&params, "dev"), Some(3));
        assert_eq!(pick_connection(&params, "other"), Some(2));
        params.remove("Device.XMPP.Connection.2.Username");
        assert_eq!(pick_connection(&params, "other"), None);
        assert_eq!(pick_server(&params, 3), Some(2));
        assert_eq!(pick_server(&params, 1), None);
    }

    #[test]
    fn the_set_up_names_the_server_and_ends_with_enable() {
        let mut params = Params::new();
        params.insert(
            "Device.XMPP.Connection.2.KeepAliveInterval".into(),
            Param { xsd_type: Some("xsd:int".into()), ..param("-1") },
        );
        let config = SetupConfig {
            domain: "acsworker.test".into(),
            port: 5222,
            bind: "0.0.0.0".parse().unwrap(),
            key: b"k".to_vec(),
            use_tls: true,
            key_id: 1,
        };
        let Request::SetValues { values } = set_values(&params, &config, "dev", "192.0.2.10".parse().unwrap(), 2, 1)
        else {
            panic!("not a SetValues")
        };
        let get = |n: &str| values.iter().find(|(name, ..)| name == n).cloned().unwrap();
        assert_eq!(get("Device.XMPP.Connection.2.Server.1.ServerAddress").1, "192.0.2.10");
        assert_eq!(get("Device.XMPP.Connection.2.Server.1.Port").1, "5222");
        assert_eq!(get("Device.XMPP.Connection.2.Password").1, password_for(b"k", "dev"));
        assert_eq!(get("Device.ManagementServer.ConnReqXMPPConnection").1, "Device.XMPP.Connection.2");
        assert_eq!(get("Device.ManagementServer.ConnReqAllowedJabberIDs").1, "acs@acsworker.test");
        // The device's own type wins.
        assert_eq!(get("Device.XMPP.Connection.2.KeepAliveInterval").2, "int");
        assert_eq!(values.last().unwrap().0, "Device.XMPP.Connection.2.Enable");

        // Read back the same (booleans as 1, the password empty): already in place.
        let set = Request::SetValues { values: values.clone() };
        let mut read = Params::new();
        for (name, value, ty) in &values {
            let v = match (ty.as_str(), value.as_str(), name.ends_with("Password")) {
                (_, _, true) => String::new(),
                ("boolean", "true", _) => "1".into(),
                _ => value.clone(),
            };
            read.insert(name.clone(), param(&v));
        }
        assert!(already_set(&read, &set));
        read.insert("Device.XMPP.Connection.2.UseTLS".into(), param("0"));
        assert!(!already_set(&read, &set));
    }

    #[test]
    fn a_device_reaches_the_bind_address_or_the_route_to_it() {
        let one: IpAddr = "192.0.2.10".parse().unwrap();
        assert_eq!(server_host(one, "198.51.100.1".parse().unwrap()), one);
        assert_eq!(
            server_host("0.0.0.0".parse().unwrap(), "127.0.0.1".parse().unwrap()),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
    }
}
