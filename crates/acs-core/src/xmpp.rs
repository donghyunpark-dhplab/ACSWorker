//! Connection Requests over XMPP (TR-069 Annex K) with the Dhonomos XMPP server: a device keeps a
//! TLS connection to it (STARTTLS is required, with the server certificate of the test CA), and
//! the ACS sends its Connection Requests over that connection, so they reach a device the ACS
//! cannot call over HTTP.
//!
//! The accounts: a device the ACS set up logs in with the password derived for its user name
//! (see `xmpp_setup`); a device set up by hand may use the one password of the settings, when set.
//! Passwords are in memory only. A refused login, a session that starts and
//! one that ends are lines of the SOAP log.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use dhonomos_xmpp::{Accounts, Credential, Unavailable};

use crate::devices::{Devices, XmppEvent};

/// How long after the account lookup a login counts as refused when it was not accepted. Dhonomos
/// compares the password right after the lookup and tells only an accepted login, so silence
/// means refused (or the connection dropped while logging in).
const LOGIN_WINDOW: Duration = Duration::from_secs(3);

/// The accounts the XMPP server asks about: any user name, the one password.
pub(crate) struct XmppAccounts {
    /// The settings' password (empty: none).
    password: Vec<u8>,
    /// The key the per-account passwords come from.
    key: Vec<u8>,
    devices: Devices,
    /// Logins looked up but not accepted yet: account -> attempt number.
    trying: Arc<Mutex<HashMap<String, u64>>>,
    next: Mutex<u64>,
    /// The start of each account's live session (a newer session replaces an older one).
    sessions: Mutex<HashMap<String, SystemTime>>,
    /// Goes up with every login the server looks up: a relayed connection that saw none ended
    /// before any login.
    pub(crate) logins: Arc<AtomicU64>,
}

impl XmppAccounts {
    pub(crate) fn new(password: &str, key: Vec<u8>, devices: Devices) -> Self {
        XmppAccounts {
            password: password.as_bytes().to_vec(),
            key,
            devices,
            trying: Arc::default(),
            next: Mutex::new(0),
            sessions: Mutex::default(),
            logins: Arc::default(),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[async_trait::async_trait]
impl Accounts for XmppAccounts {
    async fn credentials(&self, account: &str) -> Result<Vec<Credential>, Unavailable> {
        self.logins.fetch_add(1, Ordering::SeqCst);
        let attempt = {
            let mut next = lock(&self.next);
            *next += 1;
            *next
        };
        let derived = crate::xmpp_setup::password_for(&self.key, account).into_bytes();
        lock(&self.trying).insert(account.to_owned(), attempt);
        let (trying, devices, account) = (Arc::clone(&self.trying), self.devices.clone(), account.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(LOGIN_WINDOW).await;
            let refused = {
                let mut t = lock(&trying);
                let still = t.get(&account) == Some(&attempt);
                if still {
                    t.remove(&account);
                }
                still
            };
            if refused {
                devices.xmpp_event(&account, XmppEvent::LoginRefused);
            }
        });
        let mut out = vec![Credential { password: derived, pending: false }];
        if !self.password.is_empty() {
            out.push(Credential { password: self.password.clone(), pending: false });
        }
        Ok(out)
    }

    async fn accepted(&self, account: &str, _credential: &Credential) {
        lock(&self.trying).remove(account);
    }

    async fn connected(&self, account: &str, at: SystemTime) {
        lock(&self.sessions).insert(account.to_owned(), at);
        self.devices.xmpp_event(account, XmppEvent::Connected);
    }

    async fn disconnected(&self, account: &str, at: SystemTime) {
        let ended = {
            let mut s = lock(&self.sessions);
            let own = s.get(account) == Some(&at);
            if own {
                s.remove(account);
            }
            own
        };
        if ended {
            self.devices.xmpp_event(account, XmppEvent::Disconnected);
        }
    }
}

/// The connections the relay carries now: each one's number and whether another one was open at
/// any time during it (then a login seen cannot be told apart).
#[derive(Default)]
struct Open {
    next: u64,
    shared: HashMap<u64, bool>,
}

/// The XMPP port as devices see it: every connection is carried byte for byte to the Dhonomos
/// server on `inner` (127.0.0.1), so TLS still runs between the device and Dhonomos. The relay
/// sees what Dhonomos does not tell: a connection, and one that ends before any login (a refused
/// certificate, a device that gives up). It says "ended before login" only when no login was
/// looked up while it was open and no other connection was open with it: a wrong red line is
/// worse than a missing one.
/// Plain XMPP for devices (`xmpp_tls` off): the relay opens the stream to Dhonomos itself, does
/// its STARTTLS with the test CA, and carries the device's plain stream inside that TLS. The device
/// then sees a server that offers no TLS, and logs in on the stream Dhonomos opens after TLS.
pub(crate) struct Plain {
    pub connector: tokio_rustls::TlsConnector,
    pub domain: String,
}

impl Plain {
    /// A client that trusts only the test CA in `ca_pem`.
    pub(crate) fn new(ca_pem: &std::path::Path, domain: &str) -> Result<Plain, String> {
        use tokio_rustls::rustls;
        use tokio_rustls::rustls::pki_types::pem::PemObject as _;
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls::pki_types::CertificateDer::pem_file_iter(ca_pem).map_err(|e| e.to_string())? {
            roots.add(cert.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        }
        // The same provider as the Dhonomos server (ring); deprecated in this rustls for lacking
        // post-quantum key exchange, which a hop inside this PC does not need.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Plain { connector: tokio_rustls::TlsConnector::from(Arc::new(config)), domain: domain.to_owned() })
    }

    /// The TLS stream to Dhonomos, ready for the device's stream header.
    async fn secure(
        &self,
        inner: SocketAddr,
    ) -> std::io::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut tcp = tokio::net::TcpStream::connect(inner).await?;
        let header = format!(
            "<?xml version='1.0'?><stream:stream to='{}' xmlns='jabber:client' \
             xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>",
            self.domain
        );
        tcp.write_all(header.as_bytes()).await?;
        let mut seen = Vec::new();
        let mut until = async |tcp: &mut tokio::net::TcpStream, needle: &[u8]| -> std::io::Result<()> {
            loop {
                if let Some(at) = seen.windows(needle.len()).position(|w| w == needle) {
                    seen.drain(..at + needle.len());
                    return Ok(());
                }
                let mut buf = [0u8; 4096];
                let n = tcp.read(&mut buf).await?;
                if n == 0 || seen.len() > 64 * 1024 {
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
                seen.extend_from_slice(&buf[..n]);
            }
        };
        until(&mut tcp, b"</stream:features>").await?;
        tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>").await?;
        until(&mut tcp, b"<proceed").await?;
        until(&mut tcp, b"/>").await?;
        let name = tokio_rustls::rustls::pki_types::ServerName::try_from(self.domain.clone())
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        self.connector.connect(name, tcp).await
    }
}

pub(crate) async fn relay(
    listener: tokio::net::TcpListener,
    inner: SocketAddr,
    devices: Devices,
    logins: Arc<AtomicU64>,
    plain: Option<Arc<Plain>>,
) {
    let open: Arc<Mutex<Open>> = Arc::default();
    loop {
        let Ok((mut outside, peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        devices.xmpp_peer_event(peer, XmppEvent::Attempt, "");
        let id = {
            let mut o = lock(&open);
            o.next += 1;
            let id = o.next;
            let others = !o.shared.is_empty();
            for v in o.shared.values_mut() {
                *v = true;
            }
            o.shared.insert(id, others);
            id
        };
        let (devices, logins, open, plain) = (devices.clone(), Arc::clone(&logins), Arc::clone(&open), plain.clone());
        tokio::spawn(async move {
            let before = logins.load(Ordering::SeqCst);
            let said = crate::refusals::mark();
            let _ = outside.set_nodelay(true);
            match plain {
                Some(plain) => {
                    let secured = tokio::time::timeout(Duration::from_secs(10), plain.secure(inner)).await;
                    if let Ok(Ok(mut to_server)) = secured {
                        let _ = tokio::io::copy_bidirectional(&mut outside, &mut to_server).await;
                    }
                }
                None => {
                    if let Ok(mut to_server) = tokio::net::TcpStream::connect(inner).await {
                        let _ = to_server.set_nodelay(true);
                        let _ = tokio::io::copy_bidirectional(&mut outside, &mut to_server).await;
                    }
                }
            }
            let shared = lock(&open).shared.remove(&id).unwrap_or(true);
            if !shared && logins.load(Ordering::SeqCst) == before {
                let reason = crate::refusals::since(said).map(|r| r.encode()).unwrap_or_default();
                devices.xmpp_peer_event(peer, XmppEvent::ClosedBeforeLogin, &reason);
            }
        });
    }
}
