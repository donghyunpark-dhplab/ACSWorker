//! The ACS end to end on 127.0.0.1 with a small CPE client of these tests (the Dhonomos simulator
//! does not build on Windows): no login, Basic and Digest.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use acs_core::{
    Acs, AcsConfig, Answer as JobAnswer, Auth, ConfigError, DeviceKey, Devices, JobState, StartError, WireKind,
};
use bytes::Bytes;
use dhonomos_cwmp_codec::{
    Body, CwmpNamespace, DeviceId, Envelope, EventStruct, GetParameterValuesResponse, Inform, ParameterValue, Rpc,
};
use dhonomos_cwmp_server::{DigestInput, digest_response};
use http_body_util::{BodyExt as _, Full};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// A port that was free a moment ago (the ACS refuses port 0, which a CPE could not know).
fn free_port() -> u16 {
    std::net::TcpListener::bind((LOCAL, 0)).unwrap().local_addr().unwrap().port()
}

fn config(auth: Auth) -> AcsConfig {
    AcsConfig {
        bind: LOCAL,
        port: free_port(),
        auth,
        username: "cpe".into(),
        password: "secret".into(),
        ..AcsConfig::default()
    }
}

fn counted() -> (Devices, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    (
        Devices::new(Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        })),
        calls,
    )
}

/// The ACS starts from a plain (non-async) caller, as the UI does: start it off the test runtime.
async fn start(config: AcsConfig, devices: Devices) -> Acs {
    tokio::task::spawn_blocking(move || Acs::start(&config, devices)).await.unwrap().unwrap()
}

async fn stop(acs: Acs) {
    tokio::task::spawn_blocking(move || acs.stop()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cpe_without_login_shows_up_in_the_device_list() {
    let (devices, calls) = counted();
    let acs = start(config(Auth::None), devices.clone()).await;
    let addr = acs.local_addr();
    let first = session(addr, &inform_body("SIM0001", "1 BOOT"), None).await;
    assert_eq!(first, (StatusCode::OK, StatusCode::NO_CONTENT));
    session(addr, &inform_body("SIM0001", "2 PERIODIC"), None).await;

    let (_, list) = devices.snapshot();
    assert_eq!(list.len(), 1);
    let d = &list[0];
    assert_eq!((d.key.serial.as_str(), d.key.product_class.as_str()), ("SIM0001", "Box"));
    assert_eq!(d.events, ["2 PERIODIC"]);
    assert_eq!(d.informs, 2);
    assert_eq!(d.remote.ip(), LOCAL);
    // Once per Inform at least (the SOAP log tells the UI too).
    assert!(calls.load(Ordering::SeqCst) >= 2);
    stop(acs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_in_use_is_reported_and_stop_frees_the_port() {
    let (devices, _) = counted();
    let cfg = config(Auth::None);
    let first = start(cfg.clone(), devices.clone()).await;
    let again = cfg.clone();
    let d = devices.clone();
    let second = tokio::task::spawn_blocking(move || Acs::start(&again, d).map(|acs| acs.stop())).await.unwrap();
    // A second ACSWorker on the same port must be told, not share the port silently.
    assert_eq!(second, Err(StartError::AddrInUse(acs_core::Server::Acs, cfg.addr())));
    stop(first).await;
    let third = start(cfg, devices).await;
    stop(third).await;
}

#[test]
fn bad_settings_do_not_start() {
    let (devices, _) = counted();
    let cfg = AcsConfig { password: String::new(), ..config(Auth::Digest) };
    let err = Acs::start(&cfg, devices).unwrap_err();
    assert_eq!(err, StartError::Config(vec![ConfigError::PasswordEmpty]));
}

// ---- a CPE client with login ----

fn inform_body(serial: &str, event: &str) -> String {
    Envelope::rpc(
        CwmpNamespace::V1_0,
        "1",
        Inform {
            device_id: DeviceId {
                manufacturer: "Maker".into(),
                oui: "00AABB".into(),
                product_class: "Box".into(),
                serial_number: serial.into(),
            },
            events: vec![EventStruct { event_code: event.into(), command_key: String::new() }],
            max_envelopes: 1,
            ..Inform::default()
        },
    )
    .encode()
}

struct Answer {
    status: StatusCode,
    challenge: Option<String>,
    body: Bytes,
}

type Sender = hyper::client::conn::http1::SendRequest<Full<Bytes>>;

async fn connect(addr: SocketAddr) -> Sender {
    let stream = TcpStream::connect(addr).await.unwrap();
    let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(conn);
    sender
}

async fn send(sender: &mut Sender, body: &str, authorization: Option<&str>) -> Answer {
    let mut req = Request::post("/").header("content-type", "text/xml");
    if let Some(a) = authorization {
        req = req.header("authorization", a);
    }
    // The connection takes the next request only once the last answer was read through.
    sender.ready().await.unwrap();
    let resp = sender.send_request(req.body(Full::new(Bytes::from(body.to_owned()))).unwrap()).await.unwrap();
    let status = resp.status();
    let challenge = resp.headers().get("www-authenticate").map(|v| v.to_str().unwrap().to_owned());
    let body = resp.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
    Answer { status, challenge, body }
}

/// One request on a new connection.
async fn post(addr: SocketAddr, body: &str, authorization: Option<&str>) -> Answer {
    send(&mut connect(addr).await, body, authorization).await
}

/// A whole session without login: the Inform, then the empty post that hands the turn to the ACS
/// (which has nothing to ask, so it ends the session with 204). Returns both statuses.
async fn session(addr: SocketAddr, inform: &str, authorization: Option<&str>) -> (StatusCode, StatusCode) {
    let mut sender = connect(addr).await;
    let first = send(&mut sender, inform, authorization).await.status;
    let second = send(&mut sender, "", authorization).await.status;
    (first, second)
}

/// `name="value"` of a challenge.
fn param(challenge: &str, name: &str) -> String {
    let at = challenge.find(&format!("{name}=\"")).unwrap_or_else(|| panic!("{name} in {challenge}"));
    let rest = &challenge[at + name.len() + 2..];
    rest[..rest.find('"').unwrap()].to_owned()
}

fn digest(challenge: &str, user: &str, password: &str) -> String {
    let (realm, nonce) = (param(challenge, "realm"), param(challenge, "nonce"));
    let input = DigestInput {
        sha256: false,
        username: user,
        realm: &realm,
        password,
        method: "POST",
        uri: "/",
        nonce: &nonce,
        nc: "00000001",
        cnonce: "0a4f113b",
    };
    let response = digest_response(&input);
    format!(
        "Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"/\", qop=auth, \
         nc=00000001, cnonce=\"0a4f113b\", response=\"{response}\""
    )
}

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn digest_login_lets_the_right_password_in_only() {
    let (devices, _) = counted();
    let acs = start(config(Auth::Digest), devices.clone()).await;
    let addr = acs.local_addr();

    let first = post(addr, &inform_body("D1", "1 BOOT"), None).await;
    assert_eq!(first.status, StatusCode::UNAUTHORIZED);
    let challenge = first.challenge.unwrap();
    assert!(challenge.starts_with("Digest "), "{challenge}");
    assert_eq!(param(&challenge, "realm"), "ACSWorker");

    let wrong = post(addr, &inform_body("D1", "1 BOOT"), Some(&digest(&challenge, "cpe", "nope"))).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(devices.snapshot().1.is_empty());

    let fresh = post(addr, &inform_body("D1", "1 BOOT"), None).await.challenge.unwrap();
    let right = post(addr, &inform_body("D1", "1 BOOT"), Some(&digest(&fresh, "cpe", "secret"))).await;
    assert_eq!(right.status, StatusCode::OK);
    assert_eq!(devices.snapshot().1[0].key.serial, "D1");
    stop(acs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn basic_login_lets_the_right_password_in_only() {
    let (devices, _) = counted();
    let acs = start(config(Auth::Basic), devices.clone()).await;
    let addr = acs.local_addr();

    let first = post(addr, &inform_body("B1", "1 BOOT"), None).await;
    assert_eq!(first.status, StatusCode::UNAUTHORIZED);
    assert!(first.challenge.unwrap().starts_with("Basic "));
    let wrong = format!("Basic {}", base64(b"cpe:nope"));
    assert_eq!(post(addr, &inform_body("B1", "1 BOOT"), Some(&wrong)).await.status, StatusCode::UNAUTHORIZED);
    let right = format!("Basic {}", base64(b"cpe:secret"));
    assert_eq!(post(addr, &inform_body("B1", "1 BOOT"), Some(&right)).await.status, StatusCode::OK);
    assert_eq!(devices.snapshot().1.len(), 1);
    stop(acs).await;
}

#[test]
fn the_tests_base64_is_right() {
    assert_eq!(base64(b"cpe:secret"), "Y3BlOnNlY3JldA==");
    assert_eq!(base64(b"ab"), "YWI=");
    assert_eq!(base64(b"abc"), "YWJj");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_request_goes_out_in_the_next_session_and_its_answer_is_kept() {
    let (devices, _) = counted();
    let acs = start(config(Auth::None), devices.clone()).await;
    let addr = acs.local_addr();
    let key = DeviceKey { oui: "00AABB".into(), product_class: "Box".into(), serial: "Q1".into() };
    let id = devices.queue(&key, acs_core::Request::GetValues { names: vec!["Device.DeviceInfo.".into()] });
    assert_eq!(devices.jobs(&key)[0].state, JobState::Queued);

    let mut sender = connect(addr).await;
    assert_eq!(send(&mut sender, &inform_body("Q1", "2 PERIODIC"), None).await.status, StatusCode::OK);
    // The empty post hands the turn to the ACS: it asks the queued request.
    let ask = send(&mut sender, "", None).await;
    assert_eq!(ask.status, StatusCode::OK);
    let env = Envelope::decode(&ask.body).unwrap().unwrap();
    let Body::Rpc(Rpc::GetParameterValues(get)) = &env.body else { panic!("{:?}", env.body) };
    assert_eq!(get.parameter_names, ["Device.DeviceInfo."]);
    assert_eq!(devices.jobs(&key)[0].state, JobState::Sent);

    let reply = Envelope::rpc(
        CwmpNamespace::V1_0,
        env.header.id.clone().unwrap_or_default(),
        GetParameterValuesResponse {
            parameter_list: vec![ParameterValue::new("Device.DeviceInfo.SoftwareVersion", "1.0.1", "string")],
        },
    );
    let end = send(&mut sender, &reply.encode(), None).await;
    assert_eq!(end.status, StatusCode::NO_CONTENT);

    let job = devices.jobs(&key).into_iter().find(|j| j.id == id).unwrap();
    assert_eq!(job.state, JobState::Done(JobAnswer::Values(1)));
    assert_eq!(devices.params(&key)["Device.DeviceInfo.SoftwareVersion"].value.as_deref(), Some("1.0.1"));
    assert!(devices.params(&key).contains_key("Device.DeviceInfo."), "parents are there");
    stop(acs).await;
}

// ---- Connection Request and the file server ----

/// An Inform whose ConnectionRequestURL is `cr_url`, on a new connection.
async fn inform_with_cr(addr: SocketAddr, serial: &str, cr_url: &str) {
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
            parameter_list: vec![ParameterValue::new("Device.ManagementServer.ConnectionRequestURL", cr_url, "string")],
            ..Inform::default()
        },
    )
    .encode();
    assert_eq!(session(addr, &body, None).await.0, StatusCode::OK);
}

fn key(serial: &str) -> DeviceKey {
    DeviceKey { oui: "00AABB".into(), product_class: "Box".into(), serial: serial.into() }
}

/// Waits (up to `secs`) until the device's Connection Request is no longer being sent.
async fn cr_result(devices: &Devices, key: &DeviceKey, secs: u64) -> acs_core::CrState {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        let state = devices.cr_state(key).map(|(_, s)| s);
        if let Some(s) = state.filter(|s| *s != acs_core::CrState::Sending) {
            return s;
        }
        assert!(std::time::Instant::now() < end, "still sending");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_request_that_reaches_nobody_fails_without_blocking_the_caller() {
    let (devices, _) = counted();
    let acs = start(config(Auth::None), devices.clone()).await;
    // Nothing listens on port 1 (a free port picked here could be taken by another test at once).
    inform_with_cr(acs.local_addr(), "C1", "http://127.0.0.1:1/cr").await;
    let before = std::time::Instant::now();
    acs.connection_request(&key("C1"));
    assert!(before.elapsed() < std::time::Duration::from_millis(200), "returns at once");
    // Still sending, or already failed: a refused connect can end before this line (Linux).
    assert!(
        matches!(
            devices.cr_state(&key("C1")).map(|(_, s)| s),
            Some(acs_core::CrState::Sending | acs_core::CrState::Failed(acs_core::CrFailure::Connect(_)))
        ),
        "{:?}",
        devices.cr_state(&key("C1"))
    );
    let state = cr_result(&devices, &key("C1"), 10).await;
    assert!(
        matches!(state, acs_core::CrState::Failed(acs_core::CrFailure::Connect(_) | acs_core::CrFailure::Timeout)),
        "{state:?}"
    );
    // A device without a URL fails at once.
    session(acs.local_addr(), &inform_body("C2", "1 BOOT"), None).await;
    acs.connection_request(&key("C2"));
    assert_eq!(
        devices.cr_state(&key("C2")).map(|(_, s)| s),
        Some(acs_core::CrState::Failed(acs_core::CrFailure::NoUrl))
    );
    stop(acs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_request_is_a_line_of_the_soap_log_without_the_account() {
    let (devices, _) = counted();
    let config = AcsConfig { cr_username: "cruser".into(), cr_password: "crsecret".into(), ..config(Auth::None) };
    let acs = start(config, devices.clone()).await;
    // Nothing listens on port 1; the URL carries user info, which the log drops.
    inform_with_cr(acs.local_addr(), "C4", "http://who:pw@127.0.0.1:1/cr").await;
    acs.connection_request(&key("C4"));
    let state = cr_result(&devices, &key("C4"), 10).await;
    assert!(matches!(state, acs_core::CrState::Failed(_)), "{state:?}");
    let log = devices.wire_log();
    let crs: Vec<_> = log.iter().filter(|e| matches!(e.kind, WireKind::ConnectionRequest { .. })).collect();
    assert_eq!(crs.len(), 1, "one line once it ended, none while sending: {log:?}");
    let e = crs[0];
    assert!(e.is_failed_cr());
    assert_eq!(e.device, Some(key("C4")));
    assert_eq!(e.kind, WireKind::ConnectionRequest { url: Some("http://127.0.0.1:1/cr".into()), state });
    assert_eq!(e.remote, "127.0.0.1:1".parse().unwrap());
    let all = format!("{crs:?}");
    for secret in ["cruser", "crsecret", "who", "pw@"] {
        assert!(!all.contains(secret), "{secret} in {all}");
    }
    // A device without a URL: a line too, with no URL.
    session(acs.local_addr(), &inform_body("C5", "1 BOOT"), None).await;
    acs.connection_request(&key("C5"));
    let last = devices.wire_log().pop().unwrap();
    assert_eq!(
        last.kind,
        WireKind::ConnectionRequest { url: None, state: acs_core::CrState::Failed(acs_core::CrFailure::NoUrl) }
    );
    stop(acs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_request_answered_with_204_is_accepted() {
    let (devices, _) = counted();
    let acs = start(config(Auth::None), devices.clone()).await;
    // A device's Connection Request listener: answers every GET with 204.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let _ = s.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        }
    });
    inform_with_cr(acs.local_addr(), "C3", &format!("http://{cr}/cr")).await;
    acs.connection_request(&key("C3"));
    assert_eq!(cr_result(&devices, &key("C3"), 10).await, acs_core::CrState::Accepted);
    stop(acs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_server_sends_files_of_its_folder_only() {
    let dir = std::env::temp_dir().join(format!("acsworker-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fw.bin"), b"firmware").unwrap();
    std::fs::write(dir.join("has space.bin"), b"x").unwrap();
    assert_eq!(acs_core::files(&dir).unwrap(), [("fw.bin".to_owned(), 8)]);

    let (devices, _) = counted();
    let cfg = AcsConfig { files_dir: Some(dir.clone()), file_port: free_port(), ..config(Auth::None) };
    let acs = start(cfg, devices.clone()).await;
    let files = acs.file_addr().expect("file server runs");
    assert_eq!(acs.file_url(LOCAL, "fw.bin").unwrap(), format!("http://127.0.0.1:{}/fw.bin", files.port()));

    let get = |path: &'static str| async move {
        let mut sender = connect(files).await;
        let resp = sender.send_request(Request::get(path).body(Full::new(Bytes::new())).unwrap()).await.unwrap();
        let status = resp.status();
        (status, resp.into_body().collect().await.unwrap().to_bytes())
    };
    assert_eq!(get("/fw.bin").await, (StatusCode::OK, Bytes::from_static(b"firmware")));
    assert_eq!(get("/../Cargo.toml").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/nothing.bin").await.0, StatusCode::NOT_FOUND);
    let served = devices.served();
    assert_eq!((served.len(), served[0].name.as_str(), served[0].bytes), (1, "fw.bin", 8));
    stop(acs).await;
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- HTTPS ----

fn tls_connector(ca_pem: Option<&std::path::Path>) -> tokio_rustls::TlsConnector {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    if let Some(path) = ca_pem {
        for cert in CertificateDer::pem_file_iter(path).unwrap() {
            roots.add(cert.unwrap()).unwrap();
        }
    }
    // The same provider as the Dhonomos server (ring); deprecated in this rustls for lacking
    // post-quantum key exchange, which a test of the certificate does not need.
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
}

#[tokio::test(flavor = "multi_thread")]
async fn https_answers_a_device_that_trusts_the_test_ca() {
    let dir = std::env::temp_dir().join(format!("acsworker-tls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (devices, _) = counted();
    let cfg = AcsConfig { https: true, tls_dir: Some(dir.clone()), ..config(Auth::None) };
    let acs = start(cfg.clone(), devices.clone()).await;
    let (ca, names) = acs.tls().map(|(f, n)| (f.to_path_buf(), n.to_vec())).expect("https");
    assert!(ca.is_file());
    assert!(names.iter().any(|n| n == "127.0.0.1") && names.iter().any(|n| n == "localhost"), "{names:?}");
    assert_eq!(acs.url_for(LOCAL), format!("https://127.0.0.1:{}/", acs.local_addr().port()));

    // A device with the CA: an Inform over TLS.
    let tcp = TcpStream::connect(acs.local_addr()).await.unwrap();
    let name = rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap();
    let tls = tls_connector(Some(&ca)).connect(name.clone(), tcp).await.expect("the certificate is trusted");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await.unwrap();
    tokio::spawn(conn);
    assert_eq!(send(&mut sender, &inform_body("T1", "1 BOOT"), None).await.status, StatusCode::OK);
    assert_eq!(devices.snapshot().1[0].key.serial, "T1");

    // Without the CA the handshake fails.
    let tcp = TcpStream::connect(acs.local_addr()).await.unwrap();
    assert!(tls_connector(None).connect(name, tcp).await.is_err());
    stop(acs).await;

    // The CA stays: the next start uses the same file.
    let before = std::fs::read(&ca).unwrap();
    let acs = start(cfg, devices).await;
    assert_eq!(std::fs::read(&ca).unwrap(), before);
    stop(acs).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regenerating_the_ca_replaces_it() {
    let dir = std::env::temp_dir().join(format!("acsworker-regen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    acs_core::regenerate_ca(&dir).unwrap();
    let first = std::fs::read(dir.join(acs_core::CA_FILE)).unwrap();
    acs_core::regenerate_ca(&dir).unwrap();
    let second = std::fs::read(dir.join(acs_core::CA_FILE)).unwrap();
    assert_ne!(first, second);
    assert!(dir.join("ca.key").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the SOAP log ----

#[tokio::test(flavor = "multi_thread")]
async fn the_log_has_every_body_and_tells_a_challenge_from_a_failed_login() {
    let (devices, _) = counted();
    let acs = start(config(Auth::Digest), devices.clone()).await;
    let addr = acs.local_addr();

    // A wrong password: the challenge (no username), then the refusal with the username.
    let challenge = post(addr, &inform_body("L1", "1 BOOT"), None).await.challenge.unwrap();
    post(addr, &inform_body("L1", "1 BOOT"), Some(&digest(&challenge, "cpe", "nope"))).await;
    // The right one, on one connection: Inform, InformResponse, empty post, 204.
    let mut sender = connect(addr).await;
    let fresh = send(&mut sender, &inform_body("L1", "1 BOOT"), None).await.challenge.unwrap();
    let auth = digest(&fresh, "cpe", "secret");
    assert_eq!(send(&mut sender, &inform_body("L1", "1 BOOT"), Some(&auth)).await.status, StatusCode::OK);
    assert_eq!(send(&mut sender, "", Some(&auth)).await.status, StatusCode::NO_CONTENT);

    let log = devices.wire_log();
    let refused: Vec<(u16, Option<&str>)> = log
        .iter()
        .filter_map(|e| match &e.kind {
            acs_core::WireKind::Refused { status, username } => Some((*status, username.as_deref())),
            _ => None,
        })
        .collect();
    assert_eq!(refused, [(401, None), (401, Some("cpe")), (401, None)]);
    assert_eq!(log.iter().filter(|e| e.is_challenge()).count(), 2);

    let bodies: Vec<(&acs_core::WireKind, Option<&str>)> = log
        .iter()
        .filter(|e| !matches!(e.kind, acs_core::WireKind::Refused { .. }))
        .map(|e| (&e.kind, e.method()))
        .collect();
    assert_eq!(
        bodies,
        [
            (&acs_core::WireKind::FromCpe, Some("Inform")),
            (&acs_core::WireKind::ToCpe, Some("InformResponse")),
            (&acs_core::WireKind::FromCpe, None),
            (&acs_core::WireKind::ToCpe, None),
        ]
    );
    // The accepted session's entries belong to the device; the Inform body was raw XML.
    let inform = log.iter().find(|e| e.method() == Some("Inform")).unwrap();
    assert_eq!(inform.device.as_ref().map(|k| k.serial.as_str()), Some("L1"));
    assert!(inform.body.contains("<SerialNumber>L1</SerialNumber>"), "{}", inform.body);
    stop(acs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_device_url_names_the_bind_address() {
    let (devices, _) = counted();
    let local = start(config(Auth::None), devices.clone()).await;
    assert_eq!(local.device_url(), format!("http://127.0.0.1:{}/", local.local_addr().port()));
    assert!(local.loopback_only());
    // Not bound to 0.0.0.0 here: that would make the Windows firewall ask the user about the test
    // program. The host choice for 0.0.0.0 has a unit test (runtime.rs).
    stop(local).await;
}

/// N-V5: stop does not wait for a connection a device leaves open or half sent (the window must
/// not freeze on [Stop ACS] or a restart). Measured at under 1 ms on Windows; the limit is wide.
#[tokio::test(flavor = "multi_thread")]
async fn stop_does_not_wait_for_open_connections() {
    let (devices, _) = counted();
    let cfg = config(Auth::None);
    let acs = start(cfg.clone(), devices).await;
    let addr = cfg.addr();
    let _idle = std::net::TcpStream::connect(addr).unwrap();
    let mut half = std::net::TcpStream::connect(addr).unwrap();
    use std::io::Write as _;
    half.write_all(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\n<soap").unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let t0 = std::time::Instant::now();
    tokio::task::spawn_blocking(move || acs.stop()).await.unwrap();
    assert!(t0.elapsed() < std::time::Duration::from_millis(500), "{:?}", t0.elapsed());
}
