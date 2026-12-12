//! A developer tool that plays one or more fake CPEs against a running ACS, so the app's screens can be
//! captured (the Dhonomos simulator does not build on Windows). It is not shipped.
//!
//! ```text
//! cargo run -p acs-core --example fake_cpe -- [--acs 127.0.0.1:7547] [--count 2] [--auth none|basic|digest]
//!     [--user cpe] [--password secret] [--every 0] [--events "1 BOOT"]
//!     [--cr-user U --cr-password P] [--serve]
//!     [--xmpp 127.0.0.1:5222 --xmpp-password P --ca <ca.pem> [--xmpp-domain acsworker.test]]
//!     [--xmpp-auto --ca <ca.pem>]
//! ```
//!
//! For every CPE one CWMP session runs on a new connection: the Inform (with Basic or Digest login when the
//! ACS asks for it), then the empty post that hands the turn to the ACS. The ACS may then send its queued
//! requests; the CPE answers them from a small TR-181 data model that lives as long as the process
//! (GetParameterNames, GetParameterValues, SetParameterValues, AddObject, DeleteObject; anything else gets
//! Fault 9000). With `--every N` (N > 0) a session per CPE is repeated every N seconds with the event
//! `2 PERIODIC` until Ctrl+C. `--events` takes event codes separated by commas. `--self-test` starts an ACS
//! inside this process, runs the sessions, queues requests and checks the answers and the device list.
//!
//! Device commands: Reboot and FactoryReset restart the fake CPE (the next Inform carries `1 BOOT`,
//! `M Reboot` or `0 BOOTSTRAP`; a factory reset restores the start values). Download fetches the URL with an
//! HTTP GET and reports the result in a session of its own (`7 TRANSFER COMPLETE`, TransferComplete). Every
//! CPE also listens for Connection Requests on 127.0.0.1:{7600+i}: `--cr-user` and `--cr-password` ask for
//! Digest login (none by default), and `--serve` keeps a single-shot run alive to answer them.
//!
//! With `--xmpp` every CPE also logs in to the ACS's XMPP server (TR-069 Annex K) as its serial in lower
//! case, over STARTTLS that trusts `--ca`, names that address in its Inform (ConnReqJabberID) and answers a
//! Connection Request that comes over XMPP with a session, as over HTTP. With `--xmpp-auto` the CPEs have
//! an empty `Device.XMPP.` model instead: the ACS sets the account up (AddObject, SetParameterValues) and
//! each CPE logs in with what it was given, to the server address it was given.
//!
//! The identities are invented (manufacturer "Example Networks", the locally administered OUI 02ACE5,
//! serials `ACSW-DEMO-0001`, ...), none of them belongs to a real device.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use acs_core::{Acs, AcsConfig, Answer, Auth, CrState, DeviceKey, Devices, Failure, JobState, Request};
use bytes::Bytes;
use dhonomos_cwmp_codec::{
    AddObjectResponse, Body, CwmpNamespace, DeleteObjectResponse, DeviceId, DownloadResponse, Envelope, EventStruct,
    FactoryResetResponse, Fault, GetParameterNamesResponse, GetParameterValuesResponse, Header, Inform, ParameterInfo,
    ParameterValue, RebootResponse, Rpc, SetParameterValuesFault, SetParameterValuesResponse, TransferComplete,
    TransferFault,
};
use dhonomos_cwmp_server::{DigestInput, digest_response};
use http_body_util::{BodyExt as _, Full};
use hyper::{Request as HttpRequest, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

const OUI: &str = "02ACE5";
const CNONCE: &str = "0a4f113b";
const MAX_ROUNDS: usize = 20;
const ROOT: &str = "Device.";
const SSID_TABLE: &str = "Device.WiFi.SSID.";
const SSID_COUNT: &str = "Device.WiFi.SSIDNumberOfEntries";
const PARAMETER_KEY: &str = "Device.ManagementServer.ParameterKey";
const UP_TIME: &str = "Device.DeviceInfo.UpTime";
const XMPP_TABLE: &str = "Device.XMPP.Connection.";

#[derive(Clone)]
struct Args {
    acs: SocketAddr,
    count: u32,
    auth: Auth,
    user: String,
    password: String,
    every: u64,
    events: Vec<String>,
    self_test: bool,
    /// Connection Request login of the fake CPEs (none: they accept every request).
    cr_user: Option<String>,
    cr_password: String,
    /// Keep listening for Connection Requests after the single-shot run.
    serve: bool,
    /// The ACS's XMPP server, its domain, the password and the CA certificate to trust.
    xmpp: Option<SocketAddr>,
    xmpp_domain: String,
    xmpp_password: String,
    ca: Option<std::path::PathBuf>,
    /// The CPEs have an XMPP model the ACS fills in.
    xmpp_auto: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        acs: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 7547),
        count: 2,
        auth: Auth::None,
        user: "cpe".into(),
        password: "secret".into(),
        every: 0,
        events: vec!["1 BOOT".into()],
        self_test: false,
        cr_user: None,
        cr_password: String::new(),
        serve: false,
        xmpp: None,
        xmpp_domain: "acsworker.test".into(),
        xmpp_password: String::new(),
        ca: None,
        xmpp_auto: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--self-test" => {
                args.self_test = true;
                continue;
            }
            "--serve" => {
                args.serve = true;
                continue;
            }
            "--xmpp-auto" => {
                args.xmpp_auto = true;
                continue;
            }
            _ => {}
        }
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--acs" => args.acs = value()?.parse().map_err(|e| format!("--acs: {e}"))?,
            "--count" => args.count = value()?.parse().map_err(|e| format!("--count: {e}"))?,
            "--auth" => {
                args.auth = match value()?.as_str() {
                    "none" => Auth::None,
                    "basic" => Auth::Basic,
                    "digest" => Auth::Digest,
                    other => return Err(format!("--auth: unknown mode {other}")),
                }
            }
            "--user" => args.user = value()?,
            "--password" => args.password = value()?,
            "--cr-user" => args.cr_user = Some(value()?),
            "--cr-password" => args.cr_password = value()?,
            "--every" => args.every = value()?.parse().map_err(|e| format!("--every: {e}"))?,
            "--events" => args.events = value()?.split(',').map(|e| e.trim().to_owned()).collect(),
            "--xmpp" => args.xmpp = Some(value()?.parse().map_err(|e| format!("--xmpp: {e}"))?),
            "--xmpp-domain" => args.xmpp_domain = value()?,
            "--xmpp-password" => args.xmpp_password = value()?,
            "--ca" => args.ca = Some(value()?.into()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

fn serial(i: u32) -> String {
    format!("ACSW-DEMO-{i:04}")
}

fn product_class(i: u32) -> &'static str {
    if i % 2 == 1 { "DemoGateway" } else { "DemoONT" }
}

// ---- the data model of one fake CPE ----

/// One object (name ends in `.`, `ty` is empty) or parameter of the model.
struct Entry {
    value: String,
    ty: &'static str,
    writable: bool,
}

/// The TR-181 subset of one CPE; it keeps its changes for the life of the process.
struct Model {
    i: u32,
    acs_url: String,
    user: String,
    entries: BTreeMap<String, Entry>,
    next_instance: u32,
    started: Instant,
    /// Events (with CommandKey) the next Inform carries on top of the caller's: set by Reboot and FactoryReset.
    pending_events: Vec<EventStruct>,
    /// A Download taken on (status 1) and not fetched yet.
    download: Option<DownloadTask>,
    /// The result of a Download, to be sent as TransferComplete in the next session.
    transfer: Option<Transfer>,
}

struct DownloadTask {
    command_key: String,
    file_type: String,
    url: String,
    size: u32,
}

struct Transfer {
    command_key: String,
    code: u32,
    text: &'static str,
    /// A firmware image was installed: the CPE restarts with a new SoftwareVersion.
    upgraded: bool,
}

fn event(code: &str, command_key: &str) -> EventStruct {
    EventStruct { event_code: code.into(), command_key: command_key.into() }
}

/// Whether `name` is a direct child of `path` (`path` ends in `.`).
fn direct_child(name: &str, path: &str) -> bool {
    match name.strip_prefix(path) {
        Some(rest) if !rest.is_empty() => !rest.trim_end_matches('.').contains('.'),
        _ => false,
    }
}

fn is_object(name: &str) -> bool {
    name.ends_with('.')
}

fn is_instance(name: &str) -> bool {
    name.strip_prefix(SSID_TABLE).is_some_and(|rest| !rest.is_empty() && is_object(name))
}

fn valid_value(ty: &str, value: &str) -> bool {
    match ty {
        "boolean" => matches!(value, "true" | "false" | "1" | "0"),
        "unsignedInt" => value.parse::<u32>().is_ok(),
        "long" | "int" => value.parse::<i64>().is_ok(),
        _ => true,
    }
}

impl Model {
    fn new(i: u32, acs_url: &str, user: &str) -> Self {
        let mut m = Model {
            i,
            acs_url: acs_url.into(),
            user: user.into(),
            entries: BTreeMap::new(),
            next_instance: 1,
            started: Instant::now(),
            pending_events: Vec::new(),
            download: None,
            transfer: None,
        };
        for (name, writable) in [
            (ROOT, false),
            ("Device.DeviceInfo.", false),
            ("Device.ManagementServer.", false),
            ("Device.WiFi.", false),
            (SSID_TABLE, true),
        ] {
            m.put(name, "", "", writable);
        }
        m.put("Device.DeviceInfo.Manufacturer", "Example Networks", "string", false);
        m.put("Device.DeviceInfo.ModelName", product_class(i), "string", false);
        m.put("Device.DeviceInfo.SerialNumber", &serial(i), "string", false);
        m.put("Device.DeviceInfo.SoftwareVersion", &format!("1.0.{i}"), "string", false);
        m.put("Device.DeviceInfo.HardwareVersion", "A", "string", false);
        m.put(UP_TIME, "0", "unsignedInt", false);
        m.put("Device.ManagementServer.URL", acs_url, "string", true);
        m.put("Device.ManagementServer.PeriodicInformEnable", "true", "boolean", true);
        m.put("Device.ManagementServer.PeriodicInformInterval", "300", "unsignedInt", true);
        m.put(
            "Device.ManagementServer.ConnectionRequestURL",
            &format!("http://127.0.0.1:{}/cr", 7600 + i),
            "string",
            false,
        );
        m.put("Device.ManagementServer.Username", user, "string", true);
        m.put("Device.ManagementServer.ConnReqJabberID", "", "string", false);
        m.put(PARAMETER_KEY, "", "string", false);
        m.put(SSID_COUNT, "0", "unsignedInt", false);
        m.add_instance("demo-24g");
        m.add_instance("demo-5g");
        m
    }

    /// An empty TR-181 XMPP model (no connection yet) for the ACS to fill in.
    fn add_xmpp_model(&mut self) {
        self.put("Device.XMPP.", "", "", false);
        self.put(XMPP_TABLE, "", "", true);
        self.put("Device.ManagementServer.ConnReqXMPPConnection", "", "string", true);
        self.put("Device.ManagementServer.ConnReqAllowedJabberIDs", "", "string", true);
    }

    /// The next instance number of `table`.
    fn next_of(&self, table: &str) -> u32 {
        self.entries
            .keys()
            .filter_map(|n| n.strip_prefix(table)?.split('.').next()?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The enabled XMPP connection the ACS set up: server address, port, domain, user, password.
    fn xmpp_login(&self) -> Option<(String, u16, String, String, String)> {
        let v = |n: String| self.entries.get(&n).map(|e| e.value.clone()).unwrap_or_default();
        (1..self.next_of(XMPP_TABLE)).find_map(|c| {
            let conn = format!("{XMPP_TABLE}{c}.");
            if v(format!("{conn}Enable")) != "true" {
                return None;
            }
            let srv = format!("{conn}Server.1.");
            let port = v(format!("{srv}Port")).parse().ok()?;
            Some((
                v(format!("{srv}ServerAddress")),
                port,
                v(format!("{conn}Domain")),
                v(format!("{conn}Username")),
                v(format!("{conn}Password")),
            ))
        })
    }

    /// Whether the enabled XMPP connection asks for TLS.
    fn xmpp_use_tls(&self) -> bool {
        let v = |n: String| self.entries.get(&n).map(|e| e.value.clone()).unwrap_or_default();
        (1..self.next_of(XMPP_TABLE))
            .find(|c| v(format!("{XMPP_TABLE}{c}.Enable")) == "true")
            .is_none_or(|c| matches!(v(format!("{XMPP_TABLE}{c}.UseTLS")).as_str(), "true" | "1"))
    }

    fn put(&mut self, name: &str, value: &str, ty: &'static str, writable: bool) {
        self.entries.insert(name.to_owned(), Entry { value: value.to_owned(), ty, writable });
    }

    fn add_instance(&mut self, ssid: &str) -> u32 {
        let n = self.next_instance;
        self.next_instance += 1;
        self.put(&format!("{SSID_TABLE}{n}."), "", "", true);
        self.put(&format!("{SSID_TABLE}{n}.Enable"), if ssid.is_empty() { "false" } else { "true" }, "boolean", true);
        self.put(&format!("{SSID_TABLE}{n}.SSID"), ssid, "string", true);
        self.count_instances();
        n
    }

    fn count_instances(&mut self) {
        let n = self.entries.keys().filter(|k| is_instance(k)).count();
        self.put(SSID_COUNT, &n.to_string(), "unsignedInt", false);
    }

    /// The Inform of the next session: `events` of the caller, the events a restart or a finished Download
    /// left behind, and the model's own SoftwareVersion.
    fn build_inform(&mut self, events: &[String]) -> String {
        let mut list: Vec<EventStruct> = events.iter().map(|e| event(e, "")).collect();
        if let Some(t) = &self.transfer {
            list.push(event("7 TRANSFER COMPLETE", ""));
            list.push(event("M Download", &t.command_key));
            if t.upgraded {
                list.push(event("1 BOOT", ""));
                let version = format!("2.0.{}", self.i);
                self.put("Device.DeviceInfo.SoftwareVersion", &version, "string", false);
                self.started = Instant::now();
            }
        }
        list.append(&mut self.pending_events);
        let mut seen = Vec::new();
        list.retain(|e| {
            let key = (e.event_code.clone(), e.command_key.clone());
            !seen.contains(&key) && {
                seen.push(key);
                true
            }
        });
        let value = |name: &str| self.entries.get(name).map(|e| e.value.clone()).unwrap_or_default();
        let param = |name: &str| ParameterValue::new(name, value(name), "string");
        Envelope::rpc(
            CwmpNamespace::V1_2,
            "1",
            Inform {
                device_id: DeviceId {
                    manufacturer: "Example Networks".into(),
                    oui: OUI.into(),
                    product_class: product_class(self.i).into(),
                    serial_number: serial(self.i),
                },
                events: list,
                max_envelopes: 1,
                current_time: "2026-01-01T00:00:00+00:00".into(),
                parameter_list: vec![
                    param("Device.DeviceInfo.SoftwareVersion"),
                    param("Device.ManagementServer.ConnectionRequestURL"),
                    param("Device.ManagementServer.ConnReqJabberID"),
                    param("Device.DeviceInfo.HardwareVersion"),
                ],
                ..Inform::default()
            },
        )
        .encode()
    }

    /// The TransferComplete of a finished Download, once (the session sends it right after the Inform).
    fn take_transfer_complete(&mut self) -> Option<String> {
        let t = self.transfer.take()?;
        let (fault_code, fault_string) = if t.code == 0 { (0, String::new()) } else { (t.code, t.text.to_owned()) };
        let time = "2026-01-01T00:00:00+00:00".to_owned();
        Some(
            Envelope::rpc(
                CwmpNamespace::V1_2,
                "2",
                TransferComplete {
                    command_key: t.command_key,
                    fault: TransferFault { fault_code, fault_string },
                    start_time: time.clone(),
                    complete_time: time,
                },
            )
            .encode(),
        )
    }

    fn take_download(&mut self) -> Option<DownloadTask> {
        self.download.take()
    }

    fn finish_download(&mut self, task: &DownloadTask, code: u32, text: &'static str) {
        let upgraded = code == 0 && task.file_type.starts_with("1 ");
        self.transfer = Some(Transfer { command_key: task.command_key.clone(), code, text, upgraded });
    }

    fn set_key(&mut self, key: &str) {
        self.put(PARAMETER_KEY, key, "string", false);
    }

    /// The answer body for the ACS's request (a response or a SOAP Fault).
    fn answer(&mut self, request: &[u8]) -> String {
        let env = Envelope::decode(request).ok().flatten();
        let id = env.as_ref().and_then(|e| e.header.id.clone()).unwrap_or_else(|| "1".into());
        self.put(UP_TIME, &self.started.elapsed().as_secs().to_string(), "unsignedInt", false);
        let result = match env.map(|e| e.body) {
            Some(Body::Rpc(rpc)) => self.handle(rpc),
            _ => Err(Fault::new(9000, "Method not supported")),
        };
        match result {
            Ok(rpc) => Envelope::rpc(CwmpNamespace::V1_2, id, rpc),
            Err(fault) => Envelope {
                namespace: CwmpNamespace::V1_2,
                header: Header { id: Some(id), ..Header::default() },
                body: Body::Fault(fault),
            },
        }
        .encode()
    }

    fn handle(&mut self, rpc: Rpc) -> Result<Rpc, Fault> {
        match rpc {
            Rpc::GetParameterNames(r) => self.get_names(&r.parameter_path, r.next_level),
            Rpc::GetParameterValues(r) => self.get_values(&r.parameter_names),
            Rpc::SetParameterValues(r) => self.set_values(&r.parameter_list, &r.parameter_key),
            Rpc::AddObject(r) => self.add_object(&r.object_name, &r.parameter_key),
            Rpc::DeleteObject(r) => self.delete_object(&r.object_name, &r.parameter_key),
            Rpc::Reboot(r) => {
                self.pending_events = vec![event("1 BOOT", ""), event("M Reboot", &r.command_key)];
                self.started = Instant::now();
                Ok(RebootResponse {}.into())
            }
            Rpc::FactoryReset(_) => {
                let mut fresh = Model::new(self.i, &self.acs_url, &self.user);
                if self.entries.contains_key("Device.XMPP.") {
                    fresh.add_xmpp_model();
                }
                fresh.pending_events = vec![event("0 BOOTSTRAP", ""), event("1 BOOT", "")];
                *self = fresh;
                Ok(FactoryResetResponse {}.into())
            }
            Rpc::Download(r) => {
                let (command_key, file_type, url, size) = (r.command_key, r.file_type, r.url, r.file_size);
                self.download = Some(DownloadTask { command_key, file_type, url, size });
                let time = "0001-01-01T00:00:00+00:00".to_owned();
                Ok(DownloadResponse { status: 1, start_time: time.clone(), complete_time: time }.into())
            }
            _ => Err(Fault::new(9000, "Method not supported")),
        }
    }

    fn get_names(&self, path: &str, next_level: bool) -> Result<Rpc, Fault> {
        let path = if path.is_empty() { ROOT } else { path };
        let entry = self.entries.get(path).ok_or_else(|| Fault::new(9005, "Invalid parameter name"))?;
        let list: Vec<ParameterInfo> = if is_object(path) {
            self.entries
                .iter()
                .filter(|(name, _)| if next_level { direct_child(name, path) } else { name.starts_with(path) })
                .map(|(name, e)| ParameterInfo { name: name.clone(), writable: e.writable })
                .collect()
        } else if next_level {
            return Err(Fault::new(9003, "Invalid arguments"));
        } else {
            vec![ParameterInfo { name: path.to_owned(), writable: entry.writable }]
        };
        Ok(GetParameterNamesResponse { parameter_list: list }.into())
    }

    fn get_values(&self, names: &[String]) -> Result<Rpc, Fault> {
        let mut list = Vec::new();
        for name in names {
            let name = if name.is_empty() { ROOT } else { name };
            if !self.entries.contains_key(name) {
                return Err(Fault::new(9005, "Invalid parameter name"));
            }
            for (n, e) in self.entries.iter().filter(|(n, e)| !e.ty.is_empty() && n.starts_with(name)) {
                if is_object(name) || *n == name {
                    list.push(ParameterValue::new(n, &e.value, e.ty));
                }
            }
        }
        Ok(GetParameterValuesResponse { parameter_list: list }.into())
    }

    fn set_values(&mut self, values: &[ParameterValue], key: &str) -> Result<Rpc, Fault> {
        let mut faults = Vec::new();
        for v in values {
            let (code, text) = match self.entries.get(&v.name) {
                Some(e) if !e.ty.is_empty() => {
                    if !e.writable {
                        (9008, "Attempt to set a non-writable parameter")
                    } else if !valid_value(e.ty, &v.value) {
                        (9007, "Invalid parameter value")
                    } else {
                        continue;
                    }
                }
                _ => (9005, "Invalid parameter name"),
            };
            faults.push(SetParameterValuesFault {
                parameter_name: v.name.clone(),
                fault_code: code,
                fault_string: text.into(),
            });
        }
        if !faults.is_empty() {
            let mut fault = Fault::new(9003, "Invalid arguments");
            fault.set_parameter_values_faults = faults;
            return Err(fault);
        }
        for v in values {
            if let Some(e) = self.entries.get_mut(&v.name) {
                e.value.clone_from(&v.value);
            }
        }
        // A connection the ACS enabled: the CPE names its address for Connection Requests.
        if let Some((_, _, domain, user, _)) = self.xmpp_login() {
            self.put("Device.ManagementServer.ConnReqJabberID", &format!("{user}@{domain}/cwmp"), "string", false);
        }
        self.set_key(key);
        Ok(SetParameterValuesResponse { status: 0 }.into())
    }

    fn add_object(&mut self, name: &str, key: &str) -> Result<Rpc, Fault> {
        let entry = self.entries.get(name).filter(|_| is_object(name));
        let Some(entry) = entry else { return Err(Fault::new(9005, "Invalid parameter name")) };
        let server_table = name.starts_with(XMPP_TABLE) && name.ends_with(".Server.");
        if name == XMPP_TABLE || server_table {
            let n = self.next_of(name);
            let at = format!("{name}{n}.");
            self.put(&at, "", "", true);
            if server_table {
                self.put(&format!("{at}Enable"), "false", "boolean", true);
                self.put(&format!("{at}ServerAddress"), "", "string", true);
                self.put(&format!("{at}Port"), "5222", "unsignedInt", true);
            } else {
                for (p, v, t) in [
                    ("Enable", "false", "boolean"),
                    ("Username", "", "string"),
                    ("Password", "", "string"),
                    ("Domain", "", "string"),
                    ("Resource", "", "string"),
                    ("UseTLS", "false", "boolean"),
                    ("ServerConnectAlgorithm", "DNS-SRV", "string"),
                    ("KeepAliveInterval", "-1", "long"),
                ] {
                    self.put(&format!("{at}{p}"), v, t, true);
                }
                self.put(&format!("{at}Server."), "", "", true);
            }
            self.set_key(key);
            return Ok(AddObjectResponse { instance_number: n, status: 0 }.into());
        }
        if name != SSID_TABLE || !entry.writable {
            return Err(Fault::new(9003, "Invalid arguments"));
        }
        let instance = self.add_instance("");
        self.put(&format!("{SSID_TABLE}{instance}.Enable"), "false", "boolean", true);
        self.set_key(key);
        Ok(AddObjectResponse { instance_number: instance, status: 0 }.into())
    }

    fn delete_object(&mut self, name: &str, key: &str) -> Result<Rpc, Fault> {
        if !self.entries.contains_key(name) || !is_object(name) {
            return Err(Fault::new(9005, "Invalid parameter name"));
        }
        if !is_instance(name) {
            return Err(Fault::new(9003, "Invalid arguments"));
        }
        self.entries.retain(|n, _| !n.starts_with(name));
        self.count_instances();
        self.set_key(key);
        Ok(DeleteObjectResponse { status: 0 }.into())
    }
}

/// What every task of the tool shares: the settings and the models of all fake CPEs (CPE `i` is `models[i - 1]`).
struct Shared {
    args: Args,
    models: Vec<Mutex<Model>>,
}

fn shared(args: Args) -> Arc<Shared> {
    let url = format!("http://{}/", args.acs);
    let models = (1..=args.count)
        .map(|i| {
            let mut m = Model::new(i, &url, &args.user);
            if args.xmpp_auto {
                m.add_xmpp_model();
            } else if args.xmpp.is_some() {
                let jid = format!("{}@{}/cwmp", xmpp_account(i), args.xmpp_domain);
                m.put("Device.ManagementServer.ConnReqJabberID", &jid, "string", false);
            }
            Mutex::new(m)
        })
        .collect();
    Arc::new(Shared { args, models })
}

/// Runs `f` on the model of CPE `i` (never hold the lock across an await).
fn with<R>(sh: &Shared, i: u32, f: impl FnOnce(&mut Model) -> R) -> R {
    f(&mut sh.models[(i - 1) as usize].lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

// ---- the HTTP side ----

struct Reply {
    status: StatusCode,
    challenge: Option<String>,
    body: Bytes,
}

type Sender = hyper::client::conn::http1::SendRequest<Full<Bytes>>;

async fn connect(addr: SocketAddr) -> Result<Sender, String> {
    let stream = TcpStream::connect(addr).await.map_err(|e| format!("connect {addr}: {e}"))?;
    let (sender, conn) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| e.to_string())?;
    tokio::spawn(conn);
    Ok(sender)
}

async fn send(sender: &mut Sender, body: &str, authorization: Option<&str>) -> Result<Reply, String> {
    let mut req = HttpRequest::post("/").header("content-type", "text/xml");
    if let Some(a) = authorization {
        req = req.header("authorization", a);
    }
    let req = req.body(Full::new(Bytes::from(body.to_owned()))).map_err(|e| e.to_string())?;
    let resp = sender.send_request(req).await.map_err(|e| format!("request: {e}"))?;
    let status = resp.status();
    let challenge = resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = resp.into_body().collect().await.map_err(|e| format!("body: {e}"))?.to_bytes();
    Ok(Reply { status, challenge, body })
}

/// `name="value"` of a challenge.
fn param(challenge: &str, name: &str) -> Result<String, String> {
    let at = challenge.find(&format!("{name}=\"")).ok_or_else(|| format!("no {name} in {challenge}"))?;
    let rest = &challenge[at + name.len() + 2..];
    let end = rest.find('"').ok_or_else(|| format!("unterminated {name} in {challenge}"))?;
    Ok(rest[..end].to_owned())
}

fn digest(challenge: &str, user: &str, password: &str) -> Result<String, String> {
    let (realm, nonce) = (param(challenge, "realm")?, param(challenge, "nonce")?);
    let input = DigestInput {
        sha256: false,
        username: user,
        realm: &realm,
        password,
        method: "POST",
        uri: "/",
        nonce: &nonce,
        nc: "00000001",
        cnonce: CNONCE,
    };
    let response = digest_response(&input);
    Ok(format!(
        "Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"/\", qop=auth, \
         nc=00000001, cnonce=\"{CNONCE}\", response=\"{response}\""
    ))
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

/// One session of CPE `i` on a new connection. Returns the report line.
async fn session(sh: &Shared, i: u32, events: &[String]) -> Result<String, String> {
    let args = &sh.args;
    let mut sender = connect(args.acs).await?;
    let inform = with(sh, i, |m| m.build_inform(events));
    let mut authorization = None;
    let mut first = send(&mut sender, &inform, None).await?;
    if first.status == StatusCode::UNAUTHORIZED {
        let challenge = first.challenge.take().ok_or("401 without a challenge")?;
        let header = if challenge.starts_with("Digest ") {
            digest(&challenge, &args.user, &args.password)?
        } else if challenge.starts_with("Basic ") {
            format!("Basic {}", base64(format!("{}:{}", args.user, args.password).as_bytes()))
        } else {
            return Err(format!("unknown challenge {challenge}"));
        };
        first = send(&mut sender, &inform, Some(&header)).await?;
        authorization = Some(header);
    }
    if first.status != StatusCode::OK {
        return Err(format!("{} Inform answered {}", serial(i), first.status.as_u16()));
    }
    // A finished Download is reported right after the InformResponse.
    let mut note = String::new();
    if let Some(body) = with(sh, i, Model::take_transfer_complete) {
        let done = send(&mut sender, &body, authorization.as_deref()).await?;
        if done.status != StatusCode::OK {
            return Err(format!("{} TransferComplete answered {}", serial(i), done.status.as_u16()));
        }
        note.push_str("  TransferComplete");
    }
    let mut last = send(&mut sender, "", authorization.as_deref()).await?;
    let mut answered = 0;
    for _ in 0..MAX_ROUNDS {
        if last.status != StatusCode::OK {
            break;
        }
        let body = with(sh, i, |m| m.answer(&last.body));
        last = send(&mut sender, &body, authorization.as_deref()).await?;
        answered += 1;
    }
    if last.status != StatusCode::NO_CONTENT {
        return Err(format!("{} session ended with {}", serial(i), last.status.as_u16()));
    }
    if answered > 0 {
        note.push_str(&format!("  answered {answered}"));
    }
    Ok(format!("{}  Inform {}  end {}{note}", serial(i), first.status.as_u16(), last.status.as_u16()))
}

/// Fetches a Download's URL with an HTTP GET. Returns the TransferComplete fault code and text (0: success).
async fn fetch(task: &DownloadTask) -> (u32, &'static str) {
    const FAILED: (u32, &str) = (9010, "Download failure");
    let Some(rest) = task.url.strip_prefix("http://") else { return (9016, "Unsupported protocol") };
    let (authority, path) = rest.split_once('/').map_or((rest, "/".to_owned()), |(a, p)| (a, format!("/{p}")));
    let target = if authority.contains(':') { authority.to_owned() } else { format!("{authority}:80") };
    let get = async {
        let addr = tokio::net::lookup_host(target).await.ok()?.next()?;
        let mut sender = connect(addr).await.ok()?;
        let req = HttpRequest::get(path).header("host", authority).body(Full::new(Bytes::new())).ok()?;
        let resp = sender.send_request(req).await.ok()?;
        let status = resp.status();
        let body = resp.into_body().collect().await.ok()?.to_bytes();
        Some((status, body.len()))
    };
    match tokio::time::timeout(Duration::from_secs(10), get).await {
        Ok(Some((StatusCode::OK, len))) if task.size == 0 || u32::try_from(len).is_ok_and(|l| l == task.size) => {
            (0, "")
        }
        _ => FAILED,
    }
}

/// A session of CPE `i`, and what follows it: a Download taken on in it is fetched, then reported in a session
/// of its own at once.
async fn run_session(sh: &Shared, i: u32, events: &[String]) -> Result<(), String> {
    let mut events = events.to_vec();
    loop {
        println!("{}", session(sh, i, &events).await?);
        let Some(task) = with(sh, i, Model::take_download) else { return Ok(()) };
        let (code, text) = fetch(&task).await;
        println!("{}  Download {}  {}", serial(i), task.url, if code == 0 { "fetched" } else { text });
        with(sh, i, |m| m.finish_download(&task, code, text));
        events.clear();
    }
}

/// One session per CPE; returns whether all of them worked.
async fn round(sh: &Shared, events: &[String]) -> bool {
    let mut ok = true;
    for i in 1..=sh.args.count {
        if let Err(e) = run_session(sh, i, events).await {
            eprintln!("{}  failed: {e}", serial(i));
            ok = false;
        }
    }
    ok
}

// ---- the Connection Request listener of the fake CPEs ----

const CR_REALM: &str = "fake_cpe";
const CR_NONCE: &str = "5ca1ab1e0d15ea5e";

/// The value of `name` in a Digest `Authorization` header.
fn digest_field<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.trim_start_matches("Digest ").split(',').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == name).then(|| v.trim_matches('"'))
    })
}

/// Whether a Connection Request with this `Authorization` header gets in.
fn cr_authorized(args: &Args, method: &str, authorization: Option<&str>) -> bool {
    let Some(user) = &args.cr_user else { return true };
    let Some(h) = authorization.filter(|h| h.starts_with("Digest ")) else { return false };
    let f = |name: &str| digest_field(h, name);
    let (Some(u), Some(realm), Some(nonce), Some(uri), Some(nc), Some(cnonce), Some(response)) =
        (f("username"), f("realm"), f("nonce"), f("uri"), f("nc"), f("cnonce"), f("response"))
    else {
        return false;
    };
    if u != user || realm != CR_REALM || nonce != CR_NONCE {
        return false;
    }
    let input = DigestInput {
        sha256: false,
        username: user,
        realm,
        password: &args.cr_password,
        method,
        uri,
        nonce,
        nc,
        cnonce,
    };
    digest_response(&input) == response
}

/// Answers the requests of one connection; an accepted Connection Request opens a session at once.
fn serve_cr(mut stream: std::net::TcpStream, sh: &Arc<Shared>, handle: &tokio::runtime::Handle, i: u32) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let head_end = loop {
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            let mut chunk = [0u8; 2048];
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
            if buf.len() > 16 * 1024 {
                return;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        buf.drain(..head_end);
        let method = head.split_whitespace().next().unwrap_or_default().to_owned();
        let authorization = head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("authorization").then(|| v.trim().to_owned())
        });
        let answer = if method != "GET" {
            "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n".to_owned()
        } else if cr_authorized(&sh.args, &method, authorization.as_deref()) {
            let (sh, i) = (sh.clone(), i);
            handle.spawn(async move {
                if let Err(e) = run_session(&sh, i, &["6 CONNECTION REQUEST".to_owned()]).await {
                    eprintln!("{}  failed: {e}", serial(i));
                }
            });
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        } else {
            format!(
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Digest realm=\"{CR_REALM}\", nonce=\"{CR_NONCE}\", \
                 qop=\"auth\"\r\nContent-Length: 0\r\n\r\n"
            )
        };
        if stream.write_all(answer.as_bytes()).is_err() {
            return;
        }
    }
}

/// Starts the Connection Request listener of every CPE (127.0.0.1:{7600+i}), each on threads of its own.
fn start_listeners(sh: &Arc<Shared>) -> Result<(), String> {
    let handle = tokio::runtime::Handle::current();
    for i in 1..=sh.args.count {
        let port = u16::try_from(7600 + i).map_err(|e| e.to_string())?;
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
        let listener =
            std::net::TcpListener::bind(addr).map_err(|e| format!("Connection Request listener {addr}: {e}"))?;
        let (sh, handle) = (sh.clone(), handle.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (sh, handle) = (sh.clone(), handle.clone());
                std::thread::spawn(move || serve_cr(stream, &sh, &handle, i));
            }
        });
    }
    Ok(())
}

// ---- XMPP (Annex K) ----

fn xmpp_account(i: u32) -> String {
    serial(i).to_lowercase()
}

/// Reads until `needle` (all before and with it); `None` when the connection ends.
async fn xmpp_until<S: tokio::io::AsyncRead + Unpin>(io: &mut S, seen: &mut String, needle: &str) -> Option<String> {
    use tokio::io::AsyncReadExt as _;
    loop {
        if let Some(at) = seen.find(needle) {
            return Some(seen.drain(..at + needle.len()).collect());
        }
        let mut buf = [0u8; 8192];
        match io.read(&mut buf).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => seen.push_str(&String::from_utf8_lossy(&buf[..n])),
        }
    }
}

fn xmpp_stream(domain: &str) -> String {
    format!(
        "<?xml version='1.0'?><stream:stream to='{domain}' xmlns='jabber:client' \
         xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>"
    )
}

/// The XMPP side of CPE `i`, for as long as the process runs. Set up by the ACS, the CPE connects
/// again when its connection ends; after a refused login it waits for a new account (the server
/// locks an account out after a few refusals).
fn spawn_xmpp(sh: &Arc<Shared>, i: u32) {
    let sh = sh.clone();
    tokio::spawn(async move {
        let mut refused: Option<(String, u16, String, String, String)> = None;
        loop {
            if sh.args.xmpp_auto && refused.is_some() && with(&sh, i, |m| m.xmpp_login()) == refused {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
            let tried = with(&sh, i, |m| m.xmpp_login());
            match xmpp_client(sh.clone(), i).await {
                Err(e) if e.contains("refused") => refused = tried,
                Err(e) => eprintln!("{}  {e}", serial(i)),
                Ok(()) => {}
            }
            if !sh.args.xmpp_auto {
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    });
}

/// One XMPP connection of CPE `i`: STARTTLS, login, bind, then Connection Requests until it ends.
async fn xmpp_client(sh: Arc<Shared>, i: u32) -> Result<(), String> {
    use rustls::pki_types::pem::PemObject as _;
    use tokio::io::AsyncWriteExt as _;
    let args = &sh.args;
    let ca = args.ca.clone().ok_or("--xmpp needs --ca")?;
    // By hand: the options; set up by the ACS: what it wrote into the model (waits for it).
    let (addr, domain, account, password) = if args.xmpp_auto {
        loop {
            if let Some((host, port, domain, user, pw)) = with(&sh, i, |m| m.xmpp_login()) {
                let ip: IpAddr = host.parse().map_err(|e| format!("XMPP server {host}: {e}"))?;
                break (SocketAddr::new(ip, port), domain, user, pw);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    } else {
        (args.xmpp.ok_or("no --xmpp")?, args.xmpp_domain.clone(), xmpp_account(i), args.xmpp_password.clone())
    };
    // UseTLS false (set up by the ACS with XMPP TLS off): plain XMPP, no STARTTLS.
    let use_tls = !args.xmpp_auto || with(&sh, i, |m| m.xmpp_use_tls());
    let mut tcp = TcpStream::connect(addr).await.map_err(|e| format!("XMPP {addr}: {e}"))?;
    if !use_tls {
        return xmpp_session(sh.clone(), i, tcp, &domain, &account, &password).await;
    }
    let mut seen = String::new();
    tcp.write_all(xmpp_stream(&domain).as_bytes()).await.map_err(|e| e.to_string())?;
    xmpp_until(&mut tcp, &mut seen, "</stream:features>").await.ok_or("XMPP: no features")?;
    tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>").await.map_err(|e| e.to_string())?;
    xmpp_until(&mut tcp, &mut seen, "<proceed").await.ok_or("XMPP: no STARTTLS")?;
    xmpp_until(&mut tcp, &mut seen, "/>").await.ok_or("XMPP: no STARTTLS")?;
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls::pki_types::CertificateDer::pem_file_iter(&ca).map_err(|e| format!("{}: {e}", ca.display()))? {
        roots.add(cert.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(domain.clone()).map_err(|e| e.to_string())?;
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(|e| format!("XMPP TLS: {e}"))?;
    xmpp_session(sh.clone(), i, tls, &domain, &account, &password).await
}

/// Login, bind and Connection Requests on `tls` (TLS or plain).
async fn xmpp_session<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    sh: Arc<Shared>,
    i: u32,
    mut tls: S,
    domain: &str,
    account: &str,
    password: &str,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;
    let domain = domain.to_owned();
    let mut seen = String::new();
    let send = |s: String| s.into_bytes();
    tls.write_all(&send(xmpp_stream(&domain))).await.map_err(|e| e.to_string())?;
    xmpp_until(&mut tls, &mut seen, "</stream:features>").await.ok_or("XMPP: closed")?;
    let plain = base64(format!("\0{account}\0{password}").as_bytes());
    tls.write_all(&send(format!("<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{plain}</auth>")))
        .await
        .map_err(|e| e.to_string())?;
    let answer = xmpp_until(&mut tls, &mut seen, "/>").await.ok_or("XMPP: closed")?;
    if !answer.contains("<success") {
        return Err(format!("XMPP login of {account} refused"));
    }
    tls.write_all(&send(xmpp_stream(&domain))).await.map_err(|e| e.to_string())?;
    xmpp_until(&mut tls, &mut seen, "</stream:features>").await.ok_or("XMPP: closed")?;
    tls.write_all(b"<iq type='set' id='bind1'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>cwmp</resource></bind></iq>")
        .await
        .map_err(|e| e.to_string())?;
    xmpp_until(&mut tls, &mut seen, "</iq>").await.ok_or("XMPP: closed")?;
    println!("{}  XMPP {account}@{domain}/cwmp", serial(i));
    let handle = tokio::runtime::Handle::current();
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    ping.tick().await;
    loop {
        let stanza = tokio::select! {
            s = xmpp_until(&mut tls, &mut seen, ">") => s,
            _ = ping.tick() => {
                let _ = tls.write_all(b"<iq type='get' id='ping'><ping xmlns='urn:xmpp:ping'/></iq>").await;
                continue;
            }
        };
        let Some(open) = stanza else { return Err("XMPP: the server closed the connection".into()) };
        if !(open.contains("<iq") && open.contains("type=\"get\"")) {
            continue;
        }
        let body = xmpp_until(&mut tls, &mut seen, "</iq>").await.ok_or("XMPP: closed")?;
        if !body.contains("connectionRequest") {
            continue;
        }
        let field = |name: &str| {
            let key = format!(" {name}=\"");
            open.split(&key).nth(1).and_then(|r| r.split('"').next()).unwrap_or_default().to_owned()
        };
        let reply = format!("<iq type='result' id='{}' to='{}'/>", field("id"), field("from"));
        tls.write_all(reply.as_bytes()).await.map_err(|e| e.to_string())?;
        let sh = sh.clone();
        handle.spawn(async move {
            if let Err(e) = run_session(&sh, i, &["6 CONNECTION REQUEST".to_owned()]).await {
                eprintln!("{}  failed: {e}", serial(i));
            }
        });
    }
}

// ---- the self test ----

const WAIT: Duration = Duration::from_secs(15);
const FW_NAME: &str = "fw.bin";
const FW_LEN: u32 = 3000;

fn key(i: u32) -> DeviceKey {
    DeviceKey { oui: OUI.into(), product_class: product_class(i).into(), serial: serial(i) }
}

fn set(name: &str, value: &str) -> Request {
    Request::SetValues { values: vec![(name.into(), value.into(), "string".into())] }
}

/// Queues the six test requests on CPE `i`; returns the job ids.
fn queue_all(devices: &Devices, i: u32) -> Vec<u64> {
    let requests = [
        Request::GetNames { path: ROOT.into(), next_level: false },
        Request::GetValues { names: vec![ROOT.into()] },
        set("Device.WiFi.SSID.1.SSID", "lab"),
        set(UP_TIME, "5"),
        Request::AddObject { path: SSID_TABLE.into() },
        Request::DeleteObject { path: format!("{SSID_TABLE}2.") },
    ];
    requests.into_iter().map(|r| devices.queue(&key(i), r)).collect()
}

fn check_jobs(devices: &Devices, i: u32, ids: &[u64], fresh: &Model) -> Result<(), String> {
    let jobs = devices.jobs(&key(i));
    let state = |n: usize| jobs.iter().find(|j| j.id == ids[n]).map(|j| j.state.clone());
    let names = fresh.entries.len();
    let values = fresh.entries.values().filter(|e| !e.ty.is_empty()).count();
    let fault_ok = matches!(
        state(3),
        Some(JobState::Failed(Failure::Fault { code: 9003, ref params, .. }))
            if params.len() == 1 && params[0].0 == UP_TIME && params[0].1 == 9008
    );
    let ok = state(0) == Some(JobState::Done(Answer::Names(names)))
        && state(1) == Some(JobState::Done(Answer::Values(values)))
        && state(2) == Some(JobState::Done(Answer::Set { status: 0 }))
        && fault_ok
        && state(4) == Some(JobState::Done(Answer::Added { instance: 3, status: 0 }))
        && state(5) == Some(JobState::Done(Answer::Deleted { status: 0 }));
    if !ok {
        return Err(format!("{} jobs: {jobs:#?}", serial(i)));
    }
    let params = devices.params(&key(i));
    let ssid = params.get("Device.WiFi.SSID.1.SSID").and_then(|p| p.value.as_deref());
    if ssid != Some("lab") || !params.contains_key("Device.WiFi.SSID.3.") || params.contains_key("Device.WiFi.SSID.2.")
    {
        return Err(format!("{} params: SSID.1.SSID {ssid:?}, instances wrong", serial(i)));
    }
    Ok(())
}

/// Polls `done` until it holds; fails with `what` after [`WAIT`].
async fn wait_for(what: &str, mut done: impl FnMut() -> bool) -> Result<(), String> {
    let end = Instant::now() + WAIT;
    while !done() {
        if Instant::now() > end {
            return Err(format!("timed out waiting for {what}"));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

fn job_state(devices: &Devices, i: u32, id: u64) -> Option<JobState> {
    devices.jobs(&key(i)).into_iter().find(|j| j.id == id).map(|j| j.state)
}

async fn wait_job(
    devices: &Devices,
    i: u32,
    id: u64,
    want: impl Fn(&JobState) -> bool,
    what: &str,
) -> Result<(), String> {
    wait_for(&format!("{what} of CPE {i}"), || job_state(devices, i, id).is_some_and(|s| want(&s)))
        .await
        .map_err(|e| format!("{e}; the job is {:?}", job_state(devices, i, id)))
}

fn has_event(devices: &Devices, i: u32, code: &str) -> bool {
    devices.get(&key(i)).is_some_and(|d| d.events.iter().any(|e| e == code))
}

/// Calls CPE `i` with a Connection Request and waits until it has opened a session.
async fn trigger(acs: &Acs, devices: &Devices, i: u32) -> Result<(), String> {
    let k = key(i);
    let before = devices.get(&k).map_or(0, |d| d.informs);
    acs.connection_request(&k);
    let failed = || matches!(devices.cr_state(&k), Some((_, CrState::Failed(_))));
    wait_for(&format!("the session of CPE {i} after its Connection Request"), || {
        devices.get(&k).is_some_and(|d| d.informs > before) || failed()
    })
    .await?;
    wait_for(&format!("the Connection Request result of CPE {i}"), || {
        !matches!(devices.cr_state(&k), None | Some((_, CrState::Sending)))
    })
    .await?;
    match devices.cr_state(&k) {
        Some((_, CrState::Accepted)) => Ok(()),
        other => Err(format!("Connection Request of CPE {i}: {other:?}")),
    }
}

fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

/// Starts an ACS in this process, runs the sessions against it, queues requests and checks the results.
async fn self_test(mut args: Args) -> Result<(), String> {
    if args.count < 2 {
        return Err("--self-test needs --count 2 or more".into());
    }
    let dir = std::env::temp_dir().join(format!("fake_cpe_selftest_{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut result = self_test_in(&mut args, &dir).await;
    if result.is_ok() {
        result = self_test_xmpp(&args, &dir).await.map_err(|e| format!("XMPP: {e}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Stops `acs` (never dropped inside the runtime), then fails with `why`.
async fn fail(acs: Acs, why: String) -> Result<(), String> {
    stop_acs(acs).await?;
    Err(why)
}

async fn start_acs(config: AcsConfig, devices: &Devices) -> Result<Acs, String> {
    let d = devices.clone();
    tokio::task::spawn_blocking(move || Acs::start(&config, d))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("ACS start: {e:?}"))
}

async fn stop_acs(acs: Acs) -> Result<(), String> {
    tokio::task::spawn_blocking(move || acs.stop()).await.map_err(|e| e.to_string())
}

fn xmpp_rows(devices: &Devices, i: u32, event: acs_core::XmppEvent) -> usize {
    devices
        .wire_log()
        .iter()
        .filter(|e| {
            e.device == Some(key(i)) && matches!(&e.kind, acs_core::WireKind::Xmpp { event: ev, .. } if *ev == event)
        })
        .count()
}

/// The ACS sets up the XMPP account of CPE 1 (CPE 2 has no `Device.XMPP.`): it logs in, a queued
/// request wakes it over XMPP, the password is hidden in an export, a restart keeps the account,
/// and a new CA gives it a new password at its next Inform.
async fn self_test_xmpp(base: &Args, dir: &std::path::Path) -> Result<(), String> {
    use acs_core::XmppEvent;
    let tls = dir.join("tls");
    let mut args = base.clone();
    args.count = 2;
    args.xmpp_auto = true;
    args.ca = Some(tls.join(acs_core::CA_FILE));
    args.cr_user = None;
    let config = AcsConfig {
        bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: free_port()?,
        auth: Auth::None,
        tls_dir: Some(tls.clone()),
        xmpp: true,
        xmpp_port: free_port()?,
        ..AcsConfig::default()
    };
    let devices = Devices::new(Arc::new(|| {}));
    let acs = start_acs(config.clone(), &devices).await?;
    args.acs = acs.local_addr();
    let sh = shared(args);
    with(&sh, 2, |m| m.entries.retain(|n, _| !n.starts_with("Device.XMPP.")));
    for i in 1..=2 {
        spawn_xmpp(&sh, i);
    }
    let boot = vec!["1 BOOT".to_owned()];
    if !round(&sh, &boot).await {
        return fail(acs, "first round".into()).await;
    }
    if let Err(e) = wait_for("CPE 1 logs in", || devices.xmpp_online() == ["acsw-demo-0001"]).await {
        return fail(acs, e).await;
    }
    if xmpp_rows(&devices, 1, XmppEvent::SetupDone) != 1 || xmpp_rows(&devices, 2, XmppEvent::SetupFailed) != 1 {
        return fail(acs, "set-up rows".into()).await;
    }
    // The password went to the device in the log, and an export hides it.
    let password = with(&sh, 1, |m| m.xmpp_login()).map(|l| l.4).unwrap_or_default();
    let bodies: String = devices.wire_log().iter().map(|e| e.body.clone()).collect();
    if password.len() < 20 || !bodies.contains(&password) || acs_core::mask_passwords(&bodies).contains(&password) {
        return fail(acs, "password masking".into()).await;
    }
    // A request goes at once over XMPP.
    let id = acs.queue(&key(1), Request::GetValues { names: vec![UP_TIME.into()] });
    if let Err(e) = wait_job(&devices, 1, id, |s| matches!(s, JobState::Done(_)), "the XMPP-woken read").await {
        return fail(acs, e).await;
    }
    // CPE 2 is not asked again.
    round(&sh, &["2 PERIODIC".to_owned()]).await;
    let reads = devices
        .jobs(&key(2))
        .iter()
        .filter(|j| matches!(&j.request, Request::GetValues { names } if names.iter().any(|n| n.starts_with("Device.XMPP."))))
        .count();
    if reads != 1 || xmpp_rows(&devices, 2, XmppEvent::SetupFailed) != 1 {
        return fail(acs, format!("CPE 2 asked again ({reads} reads)")).await;
    }
    // A restart: the same password logs in again.
    stop_acs(acs).await?;
    let acs = start_acs(config.clone(), &devices).await?;
    if let Err(e) = wait_for("CPE 1 logs in again", || devices.xmpp_online() == ["acsw-demo-0001"]).await {
        return fail(acs, e).await;
    }
    // A new CA: refused, then set up again at the next Inform with a new password.
    stop_acs(acs).await?;
    acs_core::regenerate_ca(&tls)?;
    let acs = start_acs(config.clone(), &devices).await?;
    if let Err(e) = wait_for("the refused login", || xmpp_rows(&devices, 1, XmppEvent::LoginRefused) >= 1).await {
        return fail(acs, e).await;
    }
    round(&sh, &["2 PERIODIC".to_owned()]).await;
    if let Err(e) =
        wait_for("CPE 1 logs in with the new password", || devices.xmpp_online() == ["acsw-demo-0001"]).await
    {
        return fail(acs, e).await;
    }
    let new = with(&sh, 1, |m| m.xmpp_login()).map(|l| l.4).unwrap_or_default();
    if new == password || xmpp_rows(&devices, 1, XmppEvent::SetupDone) != 2 {
        return fail(acs, "no new password after a new CA".into()).await;
    }
    // A CPE whose XMPP table was emptied (a factory reset): after a restart of the ACS it is set up
    // again from what it now has (a new connection), not written to the connection it had.
    stop_acs(acs).await?;
    with(&sh, 1, |m| {
        let mut fresh = Model::new(m.i, &m.acs_url.clone(), &m.user.clone());
        fresh.add_xmpp_model();
        *m = fresh;
    });
    let acs = start_acs(config.clone(), &devices).await?;
    let applied = xmpp_rows(&devices, 1, XmppEvent::SetupDone);
    round(&sh, &["2 PERIODIC".to_owned()]).await;
    if let Err(e) = wait_for("CPE 1 set up again after a reset", || {
        xmpp_rows(&devices, 1, XmppEvent::SetupDone) == applied + 1 && devices.xmpp_online() == ["acsw-demo-0001"]
    })
    .await
    {
        return fail(acs, e).await;
    }
    if xmpp_rows(&devices, 1, XmppEvent::SetupFailed) != 0 {
        return fail(acs, "a set-up failed after the reset".into()).await;
    }
    // XMPP TLS off: at its next Inform the CPE is set to UseTLS false and logs in in plain XMPP.
    stop_acs(acs).await?;
    let acs = start_acs(AcsConfig { xmpp_tls: false, ..config }, &devices).await?;
    round(&sh, &["2 PERIODIC".to_owned()]).await;
    if let Err(e) = wait_for("CPE 1 logs in without TLS", || {
        devices.xmpp_online() == ["acsw-demo-0001"] && !with(&sh, 1, |m| m.xmpp_use_tls())
    })
    .await
    {
        return fail(acs, e).await;
    }
    stop_acs(acs).await
}

async fn self_test_in(args: &mut Args, dir: &std::path::Path) -> Result<(), String> {
    let bytes: Vec<u8> = (0..FW_LEN).map(|n| (n % 251) as u8).collect();
    std::fs::write(dir.join(FW_NAME), bytes).map_err(|e| e.to_string())?;
    args.cr_user = Some("cr".into());
    args.cr_password = "crpw".into();
    let config = AcsConfig {
        bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: free_port()?,
        auth: args.auth,
        username: args.user.clone(),
        password: args.password.clone(),
        cr_username: "cr".into(),
        cr_password: "crpw".into(),
        file_port: free_port()?,
        files_dir: Some(dir.to_path_buf()),
        ..AcsConfig::default()
    };
    let devices = Devices::new(Arc::new(|| {}));
    let d = devices.clone();
    let acs = tokio::task::spawn_blocking(move || Acs::start(&config, d))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("ACS start: {e:?}"))?;
    args.acs = acs.local_addr();
    let sh = shared(args.clone());
    let result = match start_listeners(&sh) {
        Ok(()) => run_checks(&sh, &devices, &acs).await,
        Err(e) => Err(e),
    };
    tokio::task::spawn_blocking(move || acs.stop()).await.map_err(|e| e.to_string())?;
    result
}

async fn run_checks(sh: &Arc<Shared>, devices: &Devices, acs: &Acs) -> Result<(), String> {
    let count = sh.args.count;
    if !round(sh, &sh.args.events).await {
        return Err("a session failed".into());
    }
    let (_, list) = devices.snapshot();
    let mut serials: Vec<_> = list.iter().map(|d| d.key.serial.clone()).collect();
    serials.sort();
    let expected: Vec<_> = (1..=count).map(serial).collect();
    if serials != expected {
        return Err(format!("device list {serials:?}, expected {expected:?}"));
    }
    let queued: Vec<_> = (1..=count).map(|i| queue_all(devices, i)).collect();
    let fresh = Model::new(1, "", "");
    if !round(sh, &["2 PERIODIC".to_owned()]).await {
        return Err("a session with requests failed".into());
    }
    for (i, ids) in (1..=count).zip(&queued) {
        check_jobs(devices, i, ids, &fresh)?;
    }
    device_commands(sh, devices, acs).await
}

/// Download, Reboot and FactoryReset, each in a session that a Connection Request opens.
async fn device_commands(sh: &Arc<Shared>, devices: &Devices, acs: &Acs) -> Result<(), String> {
    let url = acs.file_url(IpAddr::V4(Ipv4Addr::LOCALHOST), FW_NAME).ok_or("the ACS has no file server")?;
    let download = |url: String, size: u32| Request::Download {
        file_type: "1 Firmware Upgrade Image".into(),
        file_name: FW_NAME.into(),
        url,
        size,
    };
    let dl = devices.queue(&key(1), download(url, FW_LEN));
    let reboot = devices.queue(&key(2), Request::Reboot);
    trigger(acs, devices, 1).await?;
    trigger(acs, devices, 2).await?;
    wait_job(devices, 1, dl, |s| *s == JobState::Done(Answer::Transferred), "the Download").await?;
    wait_job(devices, 2, reboot, |s| *s == JobState::Done(Answer::Accepted), "the Reboot").await?;
    if !devices.served().iter().any(|s| s.name == FW_NAME && s.complete) {
        return Err(format!("the file server did not serve {FW_NAME}: {:?}", devices.served()));
    }
    let version = devices.get(&key(1)).and_then(|d| d.software_version);
    if !has_event(devices, 1, "7 TRANSFER COMPLETE")
        || !has_event(devices, 1, "M Download")
        || version.as_deref() != Some("2.0.1")
    {
        return Err(format!(
            "CPE 1 after the Download: {:?}, version {version:?}",
            devices.get(&key(1)).map(|d| d.events)
        ));
    }
    // The restart shows in the next session.
    trigger(acs, devices, 2).await?;
    if !has_event(devices, 2, "M Reboot") || !has_event(devices, 2, "1 BOOT") {
        return Err(format!("CPE 2 after the Reboot: {:?}", devices.get(&key(2)).map(|d| d.events)));
    }
    // A Download that cannot work ends with TransferComplete 9010.
    let bad = devices.queue(&key(1), download("http://127.0.0.1:1/none.bin".into(), 0));
    trigger(acs, devices, 1).await?;
    wait_job(
        devices,
        1,
        bad,
        |s| matches!(s, JobState::Failed(Failure::Transfer { code: 9010, .. })),
        "the failed Download",
    )
    .await?;
    // FactoryReset: the data model starts over.
    let reset = devices.queue(&key(2), Request::FactoryReset);
    trigger(acs, devices, 2).await?;
    wait_job(devices, 2, reset, |s| *s == JobState::Done(Answer::Accepted), "the FactoryReset").await?;
    trigger(acs, devices, 2).await?;
    if !has_event(devices, 2, "0 BOOTSTRAP") {
        return Err(format!("CPE 2 after the FactoryReset: {:?}", devices.get(&key(2)).map(|d| d.events)));
    }
    let instances =
        with(sh, 2, |m| (1..=3).map(|n| m.entries.contains_key(&format!("{SSID_TABLE}{n}."))).collect::<Vec<_>>());
    if instances != [true, true, false] {
        return Err(format!("CPE 2 SSID instances 1..3 after the FactoryReset: {instances:?}"));
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("fake_cpe: {e}");
            std::process::exit(2);
        }
    };
    if args.self_test {
        match self_test(args).await {
            Ok(()) => println!("OK"),
            Err(e) => {
                eprintln!("self-test failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let sh = shared(args);
    if let Err(e) = start_listeners(&sh) {
        eprintln!("fake_cpe: {e}");
        std::process::exit(2);
    }
    if sh.args.xmpp.is_some() || sh.args.xmpp_auto {
        for i in 1..=sh.args.count {
            spawn_xmpp(&sh, i);
        }
    }
    let ok = round(&sh, &sh.args.events).await;
    if sh.args.every > 0 {
        let periodic = vec!["2 PERIODIC".to_owned()];
        loop {
            tokio::time::sleep(Duration::from_secs(sh.args.every)).await;
            round(&sh, &periodic).await;
        }
    }
    if sh.args.serve {
        std::future::pending::<()>().await;
    }
    if !ok {
        std::process::exit(1);
    }
}
