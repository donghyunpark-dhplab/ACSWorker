//! Connection Requests over XMPP (TR-069 Annex K) end to end on 127.0.0.1, with a small XMPP
//! client of these tests standing in for a device's xmppc: STARTTLS with the test CA, SASL PLAIN,
//! resource binding, then the ACS's Connection Request on that connection.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use acs_core::{Acs, AcsConfig, Auth, CrState, DeviceKey, Devices, WireKind, XmppEvent};
use dhonomos_cwmp_codec::{CwmpNamespace, DeviceId, Envelope, EventStruct, Inform, ParameterValue};
use http_body_util::{BodyExt as _, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const DOMAIN: &str = "acsworker.test";
const XMPP_PASSWORD: &str = "xmpp-secret";
const CR_USER: &str = "cruser";
const CR_PASSWORD: &str = "crsecret";
const WAIT: Duration = Duration::from_secs(10);

fn free_port() -> u16 {
    std::net::TcpListener::bind((LOCAL, 0)).unwrap().local_addr().unwrap().port()
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("acsworker-xmpp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn config(tls_dir: &Path) -> AcsConfig {
    AcsConfig {
        bind: LOCAL,
        port: free_port(),
        auth: Auth::None,
        cr_username: CR_USER.into(),
        cr_password: CR_PASSWORD.into(),
        tls_dir: Some(tls_dir.to_owned()),
        xmpp: true,
        xmpp_port: free_port(),
        xmpp_domain: DOMAIN.into(),
        xmpp_password: XMPP_PASSWORD.into(),
        ..AcsConfig::default()
    }
}

async fn start(config: AcsConfig, devices: Devices) -> Acs {
    tokio::task::spawn_blocking(move || Acs::start(&config, devices)).await.unwrap().unwrap()
}

async fn stop(acs: Acs) {
    tokio::task::spawn_blocking(move || acs.stop()).await.unwrap();
}

fn key(serial: &str) -> DeviceKey {
    DeviceKey { oui: "00AABB".into(), product_class: "Box".into(), serial: serial.into() }
}

/// An Inform naming the device's Jabber ID, and the empty post that ends the session.
async fn inform(addr: SocketAddr, serial: &str, jabber_id: &str) {
    let body = Envelope::rpc(
        CwmpNamespace::V1_0,
        "1",
        Inform {
            device_id: DeviceId {
                manufacturer: "Maker".into(),
                oui: "00AABB".into(),
                product_class: "Box".into(),
                serial_number: serial.into(),
            },
            events: vec![EventStruct { event_code: "1 BOOT".into(), command_key: String::new() }],
            max_envelopes: 1,
            parameter_list: vec![
                ParameterValue::new("Device.ManagementServer.ConnectionRequestURL", "http://127.0.0.1:1/cr", "string"),
                ParameterValue::new("Device.ManagementServer.ConnReqJabberID", jabber_id, "string"),
            ],
            ..Inform::default()
        },
    )
    .encode();
    let stream = TcpStream::connect(addr).await.unwrap();
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(conn);
    for body in [body, String::new()] {
        let req =
            Request::post("/").header("content-type", "text/xml").body(Full::new(bytes::Bytes::from(body))).unwrap();
        let resp = sender.send_request(req).await.unwrap();
        let _ = resp.into_body().collect().await;
    }
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(A[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn tls_connector(ca_pem: &Path) -> tokio_rustls::TlsConnector {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(ca_pem).unwrap() {
        roots.add(cert.unwrap()).unwrap();
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(config))
}

fn stream_open() -> String {
    format!(
        "<?xml version='1.0'?><stream:stream to='{DOMAIN}' xmlns='jabber:client' \
         xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>"
    )
}

/// A device's XMPP client after STARTTLS.
struct Client {
    tls: TlsStream<TcpStream>,
    seen: String,
}

/// Reads until `needle` (all before and with it), or `None` when the connection ends.
async fn read_until<S: tokio::io::AsyncRead + Unpin>(io: &mut S, seen: &mut String, needle: &str) -> Option<String> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        if let Some(i) = seen.find(needle) {
            return Some(seen.drain(..i + needle.len()).collect());
        }
        let mut buf = [0u8; 8192];
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, io.read(&mut buf)).await {
            Err(_) => panic!("timed out waiting for {needle:?}; got {seen:?}"),
            Ok(Ok(0) | Err(_)) => return None,
            Ok(Ok(n)) => seen.push_str(&String::from_utf8_lossy(&buf[..n])),
        }
    }
}

impl Client {
    /// TCP, the first stream, STARTTLS, and a TLS handshake that checks the certificate against
    /// the XMPP domain with the test CA.
    async fn connect(addr: SocketAddr, ca_pem: &Path) -> Client {
        let mut tcp = TcpStream::connect(addr).await.unwrap();
        let mut seen = String::new();
        tcp.write_all(stream_open().as_bytes()).await.unwrap();
        let features = read_until(&mut tcp, &mut seen, "</stream:features>").await.unwrap();
        assert!(features.contains("<required/>"), "STARTTLS is required: {features}");
        tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>").await.unwrap();
        read_until(&mut tcp, &mut seen, "<proceed").await.unwrap();
        read_until(&mut tcp, &mut seen, "/>").await.unwrap();
        let name = rustls::pki_types::ServerName::try_from(DOMAIN).unwrap();
        let tls = tls_connector(ca_pem).connect(name, tcp).await.unwrap();
        Client { tls, seen: String::new() }
    }

    async fn send(&mut self, s: &str) {
        let _ = self.tls.write_all(s.as_bytes()).await;
        let _ = self.tls.flush().await;
    }

    async fn until(&mut self, needle: &str) -> Option<String> {
        read_until(&mut self.tls, &mut self.seen, needle).await
    }

    /// SASL PLAIN as `user`; whether the server took it.
    async fn auth(&mut self, user: &str, password: &str) -> bool {
        self.send(&stream_open()).await;
        self.until("</stream:features>").await.unwrap();
        let plain = base64(format!("\0{user}\0{password}").as_bytes());
        self.send(&format!("<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{plain}</auth>")).await;
        let answer = self.until("/>").await.unwrap_or_default();
        answer.contains("<success")
    }

    /// Logs in and binds `resource`; returns the full JID.
    async fn login(&mut self, user: &str, password: &str, resource: &str) -> String {
        assert!(self.auth(user, password).await, "login refused");
        self.send(&stream_open()).await;
        self.until("</stream:features>").await.unwrap();
        self.send(&format!(
            "<iq type='set' id='bind1'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>{resource}</resource></bind></iq>"
        ))
        .await;
        let result = self.until("</iq>").await.unwrap();
        result.split("<jid>").nth(1).and_then(|s| s.split("</jid>").next()).unwrap().to_owned()
    }
}

/// Attribute `name` of the first element in `xml`.
fn attr(xml: &str, name: &str) -> String {
    let tag = &xml[xml.find("<iq").unwrap()..];
    let tag = tag.split('>').next().unwrap();
    let key = format!(" {name}=\"");
    tag.split(&key).nth(1).and_then(|s| s.split('"').next()).unwrap().to_owned()
}

async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Every logged entry as text, to look for secrets.
fn log_text(devices: &Devices) -> String {
    devices.wire_log().iter().map(|e| format!("{e:?}")).collect::<Vec<_>>().join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_request_goes_over_the_devices_xmpp_session() {
    let dir = temp_dir("cr");
    let devices = Devices::new(Arc::new(|| {}));
    let acs = start(config(&dir), devices.clone()).await;
    let xmpp = acs.xmpp_addr().expect("the XMPP server runs");
    assert_eq!(acs.xmpp_servers(), [(format!("127.0.0.1:{}", xmpp.port()), None)]);
    // XMPP is always TLS, but the CWMP URL stays http without HTTPS.
    assert!(acs.device_url().starts_with("http://"), "{}", acs.device_url());
    assert!(acs.tls().is_none());

    inform(acs.local_addr(), "X1", &format!("dev1@{DOMAIN}/cwmp")).await;
    let mut device = Client::connect(xmpp, &dir.join(acs_core::CA_FILE)).await;
    let jid = device.login("dev1", XMPP_PASSWORD, "cwmp").await;
    assert_eq!(jid, format!("dev1@{DOMAIN}/cwmp"));
    wait_for("the session", || devices.xmpp_online() == ["dev1"]).await;
    assert_eq!(devices.xmpp_account(&key("X1")).as_deref(), Some("dev1"));

    acs.connection_request(&key("X1"));
    let request = device.until("</iq>").await.unwrap();
    assert!(
        request.contains("<connectionRequest xmlns=\"urn:broadband-forum-org:cwmp:xmppConnReq-1-0\">"),
        "{request}"
    );
    assert!(request.contains(&format!("<username>{CR_USER}</username><password>{CR_PASSWORD}</password>")));
    let (id, from) = (attr(&request, "id"), attr(&request, "from"));
    device.send(&format!("<iq type='result' id='{id}' to='{from}'/>")).await;
    wait_for("the answer", || matches!(devices.cr_state(&key("X1")), Some((_, CrState::Accepted)))).await;

    let log = devices.wire_log();
    let url = format!("xmpp:dev1@{DOMAIN}/cwmp");
    let cr = log.iter().find(|e| matches!(e.kind, WireKind::ConnectionRequest { .. })).unwrap();
    assert_eq!(cr.kind, WireKind::ConnectionRequest { url: Some(url), state: CrState::Accepted });
    assert_eq!((cr.device.clone(), cr.remote.ip()), (Some(key("X1")), LOCAL));
    assert!(
        log.iter()
            .any(|e| e.kind == WireKind::Xmpp { account: "dev1".into(), event: XmppEvent::Connected, failed: None }
                && e.device == Some(key("X1")))
    );
    let text = log_text(&devices);
    for secret in [XMPP_PASSWORD, CR_PASSWORD, CR_USER] {
        assert!(!text.contains(secret), "{secret} in the log: {text}");
    }

    // A request queued for the device wakes it over XMPP at once.
    let before = devices.wire_log().len();
    acs.queue(&key("X1"), acs_core::Request::GetValues { names: vec!["Device.".into()] });
    let request = device.until("</iq>").await.unwrap();
    assert!(request.contains("connectionRequest"), "{request}");
    let (id, from) = (attr(&request, "id"), attr(&request, "from"));
    device.send(&format!("<iq type='result' id='{id}' to='{from}'/>")).await;
    wait_for("the second answer", || {
        devices.wire_log()[before..]
            .iter()
            .any(|e| matches!(e.kind, WireKind::ConnectionRequest { state: CrState::Accepted, .. }))
    })
    .await;

    // The session ends: a line, and the next Connection Request goes over HTTP again.
    drop(device);
    wait_for("the end", || devices.xmpp_online().is_empty()).await;
    assert!(
        devices
            .wire_log()
            .iter()
            .any(|e| e.kind == WireKind::Xmpp { account: "dev1".into(), event: XmppEvent::Disconnected, failed: None })
    );
    acs.connection_request(&key("X1"));
    wait_for("the HTTP request", || {
        devices
            .wire_log()
            .iter()
            .filter(|e| matches!(&e.kind, WireKind::ConnectionRequest { url: Some(u), .. } if u.starts_with("http://")))
            .count()
            == 1
    })
    .await;
    stop(acs).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_xmpp_password_is_a_line_of_the_log() {
    let dir = temp_dir("refused");
    let devices = Devices::new(Arc::new(|| {}));
    let acs = start(config(&dir), devices.clone()).await;
    let mut device = Client::connect(acs.xmpp_addr().unwrap(), &dir.join(acs_core::CA_FILE)).await;
    assert!(!device.auth("dev2", "wrong").await);
    wait_for("the refused login", || {
        devices
            .wire_log()
            .iter()
            .any(|e| e.kind == WireKind::Xmpp { account: "dev2".into(), event: XmppEvent::LoginRefused, failed: None })
    })
    .await;
    assert!(devices.xmpp_online().is_empty());
    assert!(!log_text(&devices).contains("wrong"));
    stop(acs).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_xmpp_port_in_use_is_reported() {
    let dir = temp_dir("busy");
    let taken = std::net::TcpListener::bind((LOCAL, 0)).unwrap();
    let cfg = AcsConfig { xmpp_port: taken.local_addr().unwrap().port(), ..config(&dir) };
    let err = tokio::task::spawn_blocking(move || Acs::start(&cfg, Devices::new(Arc::new(|| {}))))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(err, acs_core::StartError::AddrInUse(acs_core::Server::Xmpp, taken.local_addr().unwrap()));
    let _ = std::fs::remove_dir_all(&dir);
}

fn closed_early(devices: &Devices) -> usize {
    devices
        .wire_log()
        .iter()
        .filter(|e| matches!(e.kind, WireKind::Xmpp { event: XmppEvent::ClosedBeforeLogin, .. }))
        .count()
}

/// A device that stops after STARTTLS (as one that does not trust the certificate) is a red
/// line; a device that logs in is not; stopping the ACS closes the relay.
#[tokio::test(flavor = "multi_thread")]
async fn the_relay_tells_a_connection_that_ends_before_login() {
    let dir = temp_dir("relay");
    let devices = Devices::new(Arc::new(|| {}));
    let acs = start(config(&dir), devices.clone()).await;
    let xmpp = acs.xmpp_addr().unwrap();
    let ca = dir.join(acs_core::CA_FILE);

    let gone = Client::connect(xmpp, &ca).await;
    drop(gone);
    wait_for("the red line", || closed_early(&devices) == 1).await;
    let attempts = |d: &Devices| {
        d.wire_log().iter().filter(|e| matches!(e.kind, WireKind::Xmpp { event: XmppEvent::Attempt, .. })).count()
    };
    assert_eq!(attempts(&devices), 1);
    let red = devices
        .wire_log()
        .into_iter()
        .find(|e| matches!(e.kind, WireKind::Xmpp { event: XmppEvent::ClosedBeforeLogin, .. }))
        .unwrap();
    assert_eq!(red.remote.ip(), LOCAL);

    // A login and a goodbye: no red line.
    let mut device = Client::connect(xmpp, &ca).await;
    device.login("dev3", XMPP_PASSWORD, "cwmp").await;
    wait_for("the session", || devices.xmpp_online() == ["dev3"]).await;
    drop(device);
    wait_for("the end", || devices.xmpp_online().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(closed_early(&devices), 1);
    assert_eq!(attempts(&devices), 2);
    assert!(!log_text(&devices).contains(XMPP_PASSWORD));

    // Stopped: nothing listens on the XMPP port any more.
    stop(acs).await;
    assert!(TcpStream::connect(xmpp).await.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// With XMPP TLS off (a device that cannot trust the test CA), a device talks plain XMPP: no
/// STARTTLS is offered, it logs in, and a Connection Request reaches it.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_without_tls_logs_in_through_the_relay() {
    let dir = temp_dir("plain");
    let devices = Devices::new(Arc::new(|| {}));
    let acs = start(AcsConfig { xmpp_tls: false, ..config(&dir) }, devices.clone()).await;
    inform(acs.local_addr(), "P1", &format!("dev9@{DOMAIN}/cwmp")).await;
    let mut tcp = TcpStream::connect(acs.xmpp_addr().unwrap()).await.unwrap();
    let mut seen = String::new();
    tcp.write_all(stream_open().as_bytes()).await.unwrap();
    let features = read_until(&mut tcp, &mut seen, "</stream:features>").await.unwrap();
    assert!(!features.contains("starttls") && features.contains("PLAIN"), "{features}");
    let plain = base64(format!("\0dev9\0{XMPP_PASSWORD}").as_bytes());
    tcp.write_all(
        format!("<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{plain}</auth>").as_bytes(),
    )
    .await
    .unwrap();
    assert!(read_until(&mut tcp, &mut seen, "/>").await.unwrap().contains("<success"));
    tcp.write_all(stream_open().as_bytes()).await.unwrap();
    read_until(&mut tcp, &mut seen, "</stream:features>").await.unwrap();
    tcp.write_all(
        b"<iq type='set' id='b'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>cwmp</resource></bind></iq>",
    )
    .await
    .unwrap();
    read_until(&mut tcp, &mut seen, "</iq>").await.unwrap();
    wait_for("the session", || devices.xmpp_online() == ["dev9"]).await;
    acs.connection_request(&key("P1"));
    let request = read_until(&mut tcp, &mut seen, "</iq>").await.unwrap();
    assert!(request.contains("connectionRequest"), "{request}");
    stop(acs).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A device that does not trust the test CA: its row says why the TLS handshake failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_certificate_is_named_on_the_red_row() {
    let dir = temp_dir("untrusted");
    let devices = Devices::new(Arc::new(|| {}));
    let acs = start(config(&dir), devices.clone()).await;
    let mut tcp = TcpStream::connect(acs.xmpp_addr().unwrap()).await.unwrap();
    let mut seen = String::new();
    tcp.write_all(stream_open().as_bytes()).await.unwrap();
    read_until(&mut tcp, &mut seen, "</stream:features>").await.unwrap();
    tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>").await.unwrap();
    read_until(&mut tcp, &mut seen, "<proceed").await.unwrap();
    read_until(&mut tcp, &mut seen, "/>").await.unwrap();
    // Trusts nothing: an empty file of roots.
    let empty = dir.join("none.pem");
    std::fs::write(&empty, "").unwrap();
    let name = rustls::pki_types::ServerName::try_from(DOMAIN).unwrap();
    assert!(tls_connector(&empty).connect(name, tcp).await.is_err());
    wait_for("the reason", || {
        devices
            .wire_log()
            .iter()
            .any(|e| matches!(e.close_reason(), Some(acs_core::CloseReason::Tls(ref m)) if m.contains("UnknownCA")))
    })
    .await;
    stop(acs).await;
    let _ = std::fs::remove_dir_all(&dir);
}
