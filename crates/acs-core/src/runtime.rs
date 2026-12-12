//! Starting and stopping the listener. It runs on its own tokio runtime (two worker threads), so
//! the UI thread never blocks on network work; only [`Acs::start`] and [`Acs::stop`] wait, briefly.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use dhonomos_cwmp_server::{
    AcsServer, AddressPolicy, AuthMode, Config, ConnReqCredentials, ConnReqError, connection_request,
};
use dhonomos_xmpp::{CrOutcome, XmppConfig, XmppServer};
use tokio::runtime::Runtime;
use tokio::sync::oneshot;

use crate::backend::AppBackend;
use crate::config::{AcsConfig, Auth, ConfigError};
use crate::devices::{CrFailure, CrState, DeviceKey, Devices};
use crate::fileserver;
use crate::ifaces::Interface;
use crate::jobs::Request;
use crate::xmpp::{XmppAccounts, relay};

/// The realm of the Basic and Digest challenge.
const REALM: &str = "ACSWorker";
/// How long [`Acs::stop`] waits for open sessions before it drops them.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// How long a Connection Request may take (resolve, connect, the GETs).
const CR_TIMEOUT: Duration = Duration::from_secs(5);

/// Which of the ACS's servers a start error is about (each has its own port).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
    /// The CWMP server (ACS port).
    Acs,
    /// The file server for Download (file server port).
    Files,
    /// The XMPP server (XMPP port).
    Xmpp,
}

/// Why the ACS did not start. The UI words each kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// The settings have problems (all of them).
    Config(Vec<ConfigError>),
    /// Another program listens on the port.
    AddrInUse(Server, SocketAddr),
    /// The OS refused the port (e.g. below 1024 on Linux without the right).
    PermissionDenied(Server, SocketAddr),
    /// The address is not one of this PC's.
    AddrNotAvailable(Server, SocketAddr),
    /// Anything else, with the OS's own message (shown as it is).
    Other(Server, SocketAddr, String),
    /// The test CA or the server certificate could not be made or read (the message as it is).
    Tls(String),
}

/// A running ACS. Dropping it stops it as [`Acs::stop`] does.
pub struct Acs {
    local_addr: SocketAddr,
    /// The file server's address, when it runs.
    file_addr: Option<SocketAddr>,
    /// With HTTPS: the CA certificate to give a device, and the server certificate's names.
    tls: Option<(std::path::PathBuf, Vec<String>)>,
    /// The addresses a device may use, with their interface's name (see [`device_hosts`]).
    hosts: Vec<(std::net::IpAddr, Option<String>)>,
    devices: Devices,
    cr_credentials: Option<ConnReqCredentials>,
    /// The XMPP server and its address, when it runs.
    xmpp: Option<(XmppServer, SocketAddr)>,
    /// One per server (CWMP, XMPP).
    stop: Vec<oneshot::Sender<()>>,
    runtime: Option<Runtime>,
}

impl std::fmt::Debug for Acs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Acs").field("local_addr", &self.local_addr).finish_non_exhaustive()
    }
}

fn start_error(server: Server, addr: SocketAddr, e: io::Error) -> StartError {
    match e.kind() {
        io::ErrorKind::AddrInUse => StartError::AddrInUse(server, addr),
        io::ErrorKind::PermissionDenied => StartError::PermissionDenied(server, addr),
        io::ErrorKind::AddrNotAvailable => StartError::AddrNotAvailable(server, addr),
        _ => StartError::Other(server, addr, e.to_string()),
    }
}

impl Acs {
    /// Listens on `config.addr()` and answers CPEs until stopped. Every Inform goes to `devices`.
    pub fn start(config: &AcsConfig, devices: Devices) -> Result<Acs, StartError> {
        let problems = config.problems();
        if !problems.is_empty() {
            return Err(StartError::Config(problems));
        }
        // No XMPP set-up until this start has an XMPP server (a failed start leaves none).
        devices.set_xmpp_setup(None);
        let addr = config.addr();
        let hosts = device_hosts(config.bind, crate::tls::main_ipv4(), &crate::ifaces::ipv4_interfaces());
        // TLS first: a CA that cannot be read should not leave a half-started ACS behind. XMPP is
        // always TLS, so it needs the certificate too, with its domain in it.
        let domains = if config.xmpp { vec![config.xmpp_domain.clone()] } else { Vec::new() };
        let tls = if config.https || config.xmpp {
            let dir = config.tls_dir.clone().ok_or_else(|| StartError::Tls("no TLS folder".into()))?;
            Some(crate::tls::prepare(&dir, hosts.iter().map(|(ip, _)| *ip), &domains).map_err(StartError::Tls)?)
        } else {
            None
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("acs")
            .enable_all()
            .build()
            .map_err(|e| StartError::Other(Server::Acs, addr, e.to_string()))?;
        let listener = runtime.block_on(async { listen(addr) }).map_err(|e| start_error(Server::Acs, addr, e))?;
        let local_addr = listener.local_addr().map_err(|e| start_error(Server::Acs, addr, e))?;
        // The file server, when a folder is set: same address, its own port.
        let files = match &config.files_dir {
            Some(dir) => {
                let faddr = SocketAddr::new(config.bind, config.file_port);
                let l = runtime.block_on(async { listen(faddr) }).map_err(|e| start_error(Server::Files, faddr, e))?;
                let at = l.local_addr().map_err(|e| start_error(Server::Files, faddr, e))?;
                Some((l, at, dir.clone()))
            }
            None => None,
        };
        let file_addr = files.as_ref().map(|(_, at, _)| *at);
        // The XMPP server: same address, its own port, the same certificate.
        let xmpp = match (&tls, config.xmpp) {
            (Some(t), true) => {
                let xaddr = SocketAddr::new(config.bind, config.xmpp_port);
                let l = runtime.block_on(async { listen(xaddr) }).map_err(|e| start_error(Server::Xmpp, xaddr, e))?;
                let at = l.local_addr().map_err(|e| start_error(Server::Xmpp, xaddr, e))?;
                let acceptor =
                    dhonomos_xmpp::tls_acceptor(t.resolver.clone()).map_err(|e| StartError::Tls(e.to_string()))?;
                // The CA's key (made by `prepare` above) is where the per-device passwords come from.
                let dir = config.tls_dir.clone().unwrap_or_default();
                let key =
                    std::fs::read(dir.join(crate::tls::CA_KEY_FILE)).map_err(|e| StartError::Tls(e.to_string()))?;
                let plain = if config.xmpp_tls {
                    None
                } else {
                    Some(Arc::new(crate::xmpp::Plain::new(&t.ca_file, &config.xmpp_domain).map_err(StartError::Tls)?))
                };
                crate::refusals::install();
                let accounts = Arc::new(XmppAccounts::new(&config.xmpp_password, key.clone(), devices.clone()));
                let logins = Arc::clone(&accounts.logins);
                // Every device comes through the relay, so Dhonomos sees 127.0.0.1 only: no limit
                // per address.
                let xconfig = XmppConfig { max_connections_per_ip: 0, ..XmppConfig::new(config.xmpp_domain.clone()) };
                let server = XmppServer::new(xconfig, accounts, acceptor);
                // Dhonomos listens on loopback only (no firewall prompt); devices reach it through
                // the relay on the bind address.
                let iaddr = SocketAddr::from(([127, 0, 0, 1], 0));
                let il = runtime.block_on(async { listen(iaddr) }).map_err(|e| start_error(Server::Xmpp, iaddr, e))?;
                let inner = il.local_addr().map_err(|e| start_error(Server::Xmpp, iaddr, e))?;
                // Last: a start that fails above leaves no set-up behind.
                devices.set_xmpp_setup(Some(crate::xmpp_setup::SetupConfig {
                    domain: config.xmpp_domain.clone(),
                    port: config.xmpp_port,
                    bind: config.bind,
                    key: key.clone(),
                    use_tls: config.xmpp_tls,
                    key_id: {
                        use std::hash::{Hash as _, Hasher as _};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        key.hash(&mut h);
                        h.finish()
                    },
                }));
                Some((l, il, inner, logins, plain, at, server))
            }
            _ => None,
        };
        if let Some((l, _, dir)) = files {
            runtime.spawn(fileserver::serve(l, dir, devices.clone()));
        }
        let cr_credentials = (!config.cr_username.is_empty())
            .then(|| ConnReqCredentials { username: config.cr_username.clone(), password: config.cr_password.clone() });
        let (auth, login) = match config.auth {
            Auth::None => (AuthMode::None, None),
            Auth::Basic => (AuthMode::Basic, Some((config.username.clone(), config.password.clone()))),
            Auth::Digest => (AuthMode::Digest, Some((config.username.clone(), config.password.clone()))),
        };
        let server = AcsServer::new(
            Config { auth, realm: REALM.into(), ..Config::default() },
            AppBackend { devices: devices.clone(), login },
        );
        let (stop, stopped) = oneshot::channel::<()>();
        let mut stops = vec![stop];
        // XMPP alone makes the certificate too; the CWMP URL is https only with HTTPS on.
        let shown_tls = tls.as_ref().filter(|_| config.https).map(|t| (t.ca_file.clone(), t.names.clone()));
        let stopped = async {
            let _ = stopped.await;
        };
        let xmpp = xmpp.map(|(l, il, inner, logins, plain, at, server)| {
            let (stop, stopped) = oneshot::channel::<()>();
            stops.push(stop);
            let serving = server.clone();
            runtime.spawn(async move {
                let _ = serving
                    .serve(il, async {
                        let _ = stopped.await;
                    })
                    .await;
            });
            // The relay and its connections end with the runtime.
            runtime.spawn(relay(l, inner, devices.clone(), logins, plain));
            (server, at)
        });
        match tls.filter(|_| config.https) {
            Some(t) => runtime.spawn(async move {
                let _ = server.serve_tls(listener, t.acceptor, stopped).await;
            }),
            None => runtime.spawn(async move {
                let _ = server.serve(listener, stopped).await;
            }),
        };
        Ok(Acs {
            local_addr,
            file_addr,
            tls: shown_tls,
            hosts,
            devices,
            cr_credentials,
            xmpp,
            stop: stops,
            runtime: Some(runtime),
        })
    }

    /// The address it listens on (the real port when the settings asked for port 0 in a test).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// With HTTPS: the CA certificate file to give a device, and the names in the server
    /// certificate.
    pub fn tls(&self) -> Option<(&std::path::Path, &[String])> {
        self.tls.as_ref().map(|(f, n)| (f.as_path(), n.as_slice()))
    }

    /// The URL a device is set to (its ManagementServer.URL), for this PC's address `host`.
    pub fn url_for(&self, host: std::net::IpAddr) -> String {
        let scheme = if self.tls.is_some() { "https" } else { "http" };
        match host {
            std::net::IpAddr::V4(a) => format!("{scheme}://{a}:{}/", self.local_addr.port()),
            std::net::IpAddr::V6(a) => format!("{scheme}://[{a}]:{}/", self.local_addr.port()),
        }
    }

    /// The URLs to set on a device (its ManagementServer.URL), each with its interface's name when
    /// known: the bind address when it is one, else one per IPv4 address of this PC, the main one
    /// (the route to the outside) first. Read when the ACS started. On loopback only this PC's own
    /// programs reach the ACS ([`Acs::loopback_only`]).
    pub fn device_urls(&self) -> Vec<(String, Option<String>)> {
        self.hosts.iter().map(|(ip, name)| (self.url_for(*ip), name.clone())).collect()
    }

    /// The first of [`Acs::device_urls`].
    pub fn device_url(&self) -> String {
        self.device_urls().into_iter().next().map(|(url, _)| url).unwrap_or_default()
    }

    /// Whether the ACS listens on a loopback address only, so no other device can reach it.
    pub fn loopback_only(&self) -> bool {
        self.local_addr.ip().is_loopback()
    }

    /// The file server's address, when it runs.
    pub fn file_addr(&self) -> Option<SocketAddr> {
        self.file_addr
    }

    /// The XMPP server's address, when it runs.
    pub fn xmpp_addr(&self) -> Option<SocketAddr> {
        self.xmpp.as_ref().map(|(_, at)| *at)
    }

    /// The XMPP server addresses to set on a device (its XMPP.Connection server, `host:port`), each
    /// with its interface's name when known, as [`Acs::device_urls`].
    pub fn xmpp_servers(&self) -> Vec<(String, Option<String>)> {
        let Some(port) = self.xmpp_addr().map(|a| a.port()) else { return Vec::new() };
        self.hosts.iter().map(|(ip, name)| (SocketAddr::new(*ip, port).to_string(), name.clone())).collect()
    }

    /// The Download URL of `name` for a device at `device`, when the file server runs.
    pub fn file_url(&self, device: std::net::IpAddr, name: &str) -> Option<String> {
        fileserver::file_url(device, self.file_addr?.port(), name).ok()
    }

    /// Calls the device to open a session now (TR-069 3.2.2), on the ACS's own threads: this returns
    /// at once, and [`Devices::cr_state`] says how it went. Any address is allowed (a desk lab: the
    /// device is often on a private or link-local network), and so is Basic over plain http, which
    /// some devices ask for.
    ///
    /// A device with a live session on the built-in XMPP server gets it over XMPP (Annex K); its
    /// row in the SOAP log then names `xmpp:<its address>` instead of a URL.
    pub fn connection_request(&self, key: &DeviceKey) {
        let devices = self.devices.clone();
        let key = key.clone();
        if let (Some((server, _)), Some(account), Some(runtime)) =
            (&self.xmpp, devices.xmpp_account(&key), self.runtime.as_ref())
        {
            let label =
                format!("xmpp:{}", server.jid(&account).unwrap_or_else(|| format!("{account}@{}", server.domain())));
            let server = server.clone();
            let (user, password) =
                self.cr_credentials.as_ref().map(|c| (c.username.clone(), c.password.clone())).unwrap_or_default();
            devices.set_cr(&key, Some(&label), CrState::Sending);
            runtime.spawn(async move {
                let state = match server.send_connection_request(&account, &user, &password, CR_TIMEOUT).await {
                    Ok(CrOutcome::Acknowledged) => CrState::Accepted,
                    Ok(CrOutcome::Rejected(c)) if c == "not-authorized" => CrState::Failed(CrFailure::Unauthorized),
                    Ok(CrOutcome::Rejected(c)) => CrState::Failed(CrFailure::Other(c)),
                    Ok(CrOutcome::TimedOut) => CrState::Failed(CrFailure::Timeout),
                    Ok(CrOutcome::NotConnected) => CrState::Failed(CrFailure::XmppGone),
                    Err(e) => CrState::Failed(CrFailure::Other(e.to_string())),
                };
                devices.set_cr(&key, Some(&label), state);
            });
            return;
        }
        let Some(url) = devices.get(&key).and_then(|d| d.connection_request_url).filter(|u| !u.is_empty()) else {
            devices.set_cr(&key, None, CrState::Failed(CrFailure::NoUrl));
            return;
        };
        let Some(runtime) = self.runtime.as_ref() else { return };
        let credentials = self.cr_credentials.clone();
        devices.set_cr(&key, Some(&url), CrState::Sending);
        runtime.spawn(async move {
            let result =
                connection_request(&url, credentials.as_ref(), CR_TIMEOUT, &AddressPolicy::permit_all(), true).await;
            let state = match result {
                Ok(()) => CrState::Accepted,
                Err(e) => CrState::Failed(match e {
                    ConnReqError::InvalidUrl(u) => CrFailure::InvalidUrl(u),
                    ConnReqError::Connect(m) => CrFailure::Connect(m),
                    ConnReqError::Timeout => CrFailure::Timeout,
                    ConnReqError::Unauthorized => CrFailure::Unauthorized,
                    ConnReqError::Status(s) => CrFailure::Status(s.as_u16()),
                    other => CrFailure::Other(other.to_string()),
                }),
            };
            devices.set_cr(&key, Some(&url), state);
        });
    }

    /// Queues `request` for the device's next session (as [`Devices::queue`]); returns the job's id.
    /// A device the ACS can call ([`Acs::callable`]) is called at once with a Connection Request,
    /// so the request goes now instead of at its next periodic Inform; without an answer it goes
    /// when the device next connects (G-179).
    pub fn queue(&self, key: &DeviceKey, request: Request) -> u64 {
        let id = self.devices.queue(key, request);
        if self.callable(key) && !matches!(self.devices.cr_state(key), Some((_, CrState::Sending))) {
            self.connection_request(key);
        }
        id
    }

    /// Whether the ACS can call the device: it has an XMPP session here, or it named a
    /// Connection Request URL.
    pub fn callable(&self, key: &DeviceKey) -> bool {
        (self.xmpp.is_some() && self.devices.xmpp_account(key).is_some())
            || self.devices.get(key).and_then(|d| d.connection_request_url).is_some_and(|u| !u.is_empty())
    }

    /// Stops listening and ends the open sessions. The port is free when this returns.
    pub fn stop(mut self) {
        self.shut_down();
    }

    fn shut_down(&mut self) {
        if self.xmpp.is_some() {
            self.devices.set_xmpp_setup(None);
        }
        for stop in self.stop.drain(..) {
            let _ = stop.send(());
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(STOP_WAIT);
        }
        // A Connection Request still on its way was dropped with the runtime: it ends here, so
        // that the next start can send one again (a request left "sending" blocks the next).
        self.devices.end_sending_crs(CrState::Failed(crate::devices::CrFailure::Stopped));
    }
}

impl Drop for Acs {
    fn drop(&mut self) {
        self.shut_down();
    }
}

/// The hosts of the device URLs, each with its interface's name when known: `bind` when it is one
/// address; on 0.0.0.0 every IPv4 address in `ifaces`, `main` (this PC's address on the route to
/// the outside) first, the others in the OS's order; none: loopback.
fn device_hosts(
    bind: std::net::IpAddr,
    main: Option<std::net::IpAddr>,
    ifaces: &[Interface],
) -> Vec<(std::net::IpAddr, Option<String>)> {
    let name_of =
        |ip: std::net::IpAddr| ifaces.iter().find(|i| std::net::IpAddr::V4(i.addr) == ip).map(|i| i.name.clone());
    if !bind.is_unspecified() {
        return vec![(bind, name_of(bind))];
    }
    let mut hosts: Vec<_> = ifaces.iter().map(|i| (std::net::IpAddr::V4(i.addr), Some(i.name.clone()))).collect();
    if let Some(at) = main.and_then(|m| hosts.iter().position(|(ip, _)| *ip == m)) {
        let first = hosts.remove(at);
        hosts.insert(0, first);
    }
    if hosts.is_empty() {
        hosts.push((std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), None));
    }
    hosts
}

/// The listening socket. Not Dhonomos `bind`: it sets SO_REUSEADDR, and on Windows that lets a
/// second program bind the same address and port without an error, so a second ACSWorker would
/// share the port silently. The standard library sets SO_REUSEADDR on Unix only (where it only
/// allows a restart while old connections wait in TIME_WAIT). Needs the runtime's reactor.
fn listen(addr: SocketAddr) -> io::Result<tokio::net::TcpListener> {
    let listener = std::net::TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(listener)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(name: &str, addr: &str) -> Interface {
        Interface { name: name.into(), addr: addr.parse().unwrap() }
    }

    fn ip(s: &str) -> std::net::IpAddr {
        s.parse().unwrap()
    }

    /// Interfaces as the OS might give them (documentation addresses): wired to the device, Wi-Fi
    /// to the outside, a VPN.
    #[test]
    fn the_device_hosts_are_the_bind_address_or_every_interface_main_first() {
        let list = [iface("Ethernet", "192.0.2.184"), iface("Wi-Fi", "198.51.100.128"), iface("VPN", "203.0.113.7")];
        let any = ip("0.0.0.0");
        assert_eq!(
            device_hosts(any, Some(ip("198.51.100.128")), &list),
            [
                (ip("198.51.100.128"), Some("Wi-Fi".into())),
                (ip("192.0.2.184"), Some("Ethernet".into())),
                (ip("203.0.113.7"), Some("VPN".into())),
            ]
        );
        // The main address is not an interface's (or unknown): the OS's order.
        assert_eq!(device_hosts(any, None, &list)[0], (ip("192.0.2.184"), Some("Ethernet".into())));
        // One bind address: that one only, named when it is an interface's.
        assert_eq!(device_hosts(ip("192.0.2.184"), None, &list), [(ip("192.0.2.184"), Some("Ethernet".into()))]);
        assert_eq!(device_hosts(ip("127.0.0.1"), None, &list), [(ip("127.0.0.1"), None)]);
        // No interface: loopback.
        assert_eq!(device_hosts(any, None, &[]), [(ip("127.0.0.1"), None)]);
    }
}
