//! The devices that have sent an Inform since the list was last cleared, shared between the
//! listener (writes) and the UI (reads a snapshot).

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use dhonomos_cwmp_codec::{Inform, Rpc};
use dhonomos_cwmp_session::Completed;

use crate::jobs::{self, Answer, Failure, Job, JobState, Params, Request};
use crate::wirelog::{WireEntry, WireKind, WireLog};
use crate::xmpp_setup::{self, SetupConfig, Step};

/// Finished jobs kept per device (the oldest go first).
const KEPT_JOBS: usize = 100;
/// File server downloads kept in its log.
const KEPT_SERVED: usize = 20;

/// The last Connection Request to a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrState {
    Sending,
    /// The device answered 200 or 204: it opens a session (Inform `6 CONNECTION REQUEST`).
    Accepted,
    Failed(CrFailure),
}

/// Why a Connection Request failed. The UI words each kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrFailure {
    /// The device's Inform named no ConnectionRequestURL.
    NoUrl,
    /// The URL is not `http://host[:port]/path`.
    InvalidUrl(String),
    /// The address could not be reached (the OS's message).
    Connect(String),
    Timeout,
    /// The device refused the Connection Request username and password, or none were set.
    Unauthorized,
    /// Another HTTP status than 200, 204 or 401.
    Status(u16),
    /// Over XMPP: the device's XMPP session ended before the answer.
    XmppGone,
    /// The ACS stopped (or restarted) before the answer.
    Stopped,
    /// Anything else, as the Dhonomos client words it.
    Other(String),
}

/// What happened on the built-in XMPP server (a line of the SOAP log).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmppEvent {
    /// A device account logged in and bound its session: Connection Requests can go over it.
    Connected,
    /// Its session ended.
    Disconnected,
    /// A login was refused (wrong password).
    LoginRefused,
    /// A device opened a connection to the XMPP port (the row's address is the device's).
    Attempt,
    /// That connection ended before any login: the TLS handshake failed (the device does not
    /// trust the certificate) or the device gave up. Only when it cannot be another device's.
    ClosedBeforeLogin,
    /// The ACS set the device's XMPP account up (the account is the row's).
    SetupDone,
    /// The device refused a step of the set-up, or has no `Device.XMPP.`.
    SetupFailed,
    /// A TR-098 device (no `Device.XMPP.` model): no set-up.
    SetupSkipped,
    /// The device already had every value (set by the ACS before, with the same CA key): nothing
    /// written.
    SetupAlready,
}

/// One file the file server sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Served {
    pub name: String,
    pub from: IpAddr,
    pub bytes: u64,
    /// Whether the whole file went out.
    pub complete: bool,
    pub at: SystemTime,
}

/// What tells two CPEs apart (TR-069 A.3.3.1: OUI, ProductClass and SerialNumber of the DeviceId).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceKey {
    pub oui: String,
    pub product_class: String,
    pub serial: String,
}

/// One device as its last Inform described it.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub key: DeviceKey,
    pub manufacturer: String,
    /// Where the last Inform came from.
    pub remote: SocketAddr,
    /// When the last Inform arrived (this PC's clock).
    pub last_inform: SystemTime,
    /// The event codes of the last Inform, as sent (e.g. `1 BOOT`, `M Reboot`).
    pub events: Vec<String>,
    /// Informs since the device was first seen.
    pub informs: u32,
    /// The CWMP version both sides agreed on (CWMP 1.4 and later), if any.
    pub cwmp_version: Option<String>,
    /// `…DeviceInfo.SoftwareVersion` from the Inform's parameters, if sent.
    pub software_version: Option<String>,
    /// `…ManagementServer.ConnectionRequestURL` from the Inform's parameters, if sent.
    pub connection_request_url: Option<String>,
    /// `…ManagementServer.ConnReqJabberID` from the Inform's parameters, if sent: the device's
    /// XMPP address for Connection Requests (Annex K).
    pub jabber_id: Option<String>,
    /// The data model's root object, from the Inform's parameters: `Device.` (TR-181) or
    /// `InternetGatewayDevice.` (TR-098). `Device.` when the Inform named none.
    pub root: String,
}

/// Called after every change of the list (from the listener's threads).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// The device list. Cloning shares it.
#[derive(Clone)]
pub struct Devices {
    inner: Arc<Mutex<Inner>>,
    notify: Notify,
}

#[derive(Default)]
struct Inner {
    map: BTreeMap<DeviceKey, Device>,
    /// What the app asked each device and what it learnt.
    data: BTreeMap<DeviceKey, DeviceData>,
    next_job: u64,
    /// The file server's log, newest last.
    served: Vec<Served>,
    /// The SOAP message log.
    wire: WireLog,
    /// The XMPP accounts with a live session on the built-in XMPP server.
    xmpp_online: BTreeSet<String>,
    /// While the ACS runs with XMPP: how it sets a device's XMPP account up.
    xmpp_setup: Option<SetupConfig>,
    revision: u64,
}

#[derive(Default)]
struct DeviceData {
    params: Params,
    /// In the order asked: queued and sent ones, then (up to [`KEPT_JOBS`]) finished ones.
    jobs: Vec<Job>,
    cr: Option<(SystemTime, CrState)>,
    /// The XMPP user name the ACS gave the device, and where its set-up is.
    xmpp_user: Option<String>,
    setup: Option<Step>,
    /// The CA key the device's XMPP password was last written with (in this run of the app): the
    /// password, which a device does not read back, is right only with that key.
    written_key: Option<u64>,
}

impl std::fmt::Debug for Devices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Devices").field("revision", &self.revision()).finish_non_exhaustive()
    }
}

impl Devices {
    pub fn new(notify: Notify) -> Self {
        Devices { inner: Arc::default(), notify }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves a whole map behind: keep using it.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Goes up by one with every change; the UI compares it to skip unchanged frames.
    pub fn revision(&self) -> u64 {
        self.lock().revision
    }

    /// The devices in key order, with the revision they belong to.
    pub fn snapshot(&self) -> (u64, Vec<Device>) {
        let inner = self.lock();
        (inner.revision, inner.map.values().cloned().collect())
    }

    pub fn get(&self, key: &DeviceKey) -> Option<Device> {
        self.lock().map.get(key).cloned()
    }

    pub fn clear(&self) {
        {
            let mut inner = self.lock();
            inner.map.clear();
            inner.data.clear();
            inner.revision += 1;
        }
        (self.notify)();
    }

    /// Adds or refreshes the device of `inform`.
    pub(crate) fn record_inform(
        &self,
        inform: &Inform,
        remote: SocketAddr,
        cwmp_version: Option<&str>,
        now: SystemTime,
    ) -> DeviceKey {
        let id = &inform.device_id;
        let key = DeviceKey {
            oui: id.oui.clone(),
            product_class: id.product_class.clone(),
            serial: id.serial_number.clone(),
        };
        let param =
            |suffix: &str| inform.parameter_list.iter().find(|p| p.name.ends_with(suffix)).map(|p| p.value.clone());
        {
            let mut inner = self.lock();
            let informs = inner.map.get(&key).map_or(0, |d| d.informs) + 1;
            let device = Device {
                key: key.clone(),
                manufacturer: id.manufacturer.clone(),
                remote,
                last_inform: now,
                events: inform.events.iter().map(|e| e.event_code.clone()).collect(),
                informs,
                cwmp_version: cwmp_version.map(str::to_owned),
                software_version: param(".DeviceInfo.SoftwareVersion"),
                connection_request_url: param(".ManagementServer.ConnectionRequestURL"),
                jabber_id: param(".ManagementServer.ConnReqJabberID").filter(|j| !j.is_empty()),
                root: inform
                    .parameter_list
                    .first()
                    .and_then(|p| p.name.split_once('.'))
                    .map_or_else(|| "Device.".to_owned(), |(root, _)| format!("{root}.")),
            };
            inner.map.insert(key.clone(), device);
            inner.wire.tag(remote, &key);
            start_setup(&mut inner, &key);
            inner.revision += 1;
        }
        (self.notify)();
        key
    }

    /// Sets how the ACS sets up XMPP accounts (`None`: not at all), when the XMPP server starts or
    /// stops; every device is looked at again from its next Inform.
    pub(crate) fn set_xmpp_setup(&self, config: Option<SetupConfig>) {
        self.change(|inner| {
            inner.xmpp_setup = config;
            // A stopped XMPP server tells no one its sessions ended: none are live now.
            inner.xmpp_online.clear();
            for d in inner.data.values_mut() {
                d.setup = None;
            }
        });
    }

    /// Changes the shared state and tells the UI.
    fn change<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let r = {
            let mut inner = self.lock();
            let r = f(&mut inner);
            inner.revision += 1;
            r
        };
        (self.notify)();
        r
    }

    /// Queues `request` for the device's next session; returns the job's id.
    pub fn queue(&self, key: &DeviceKey, request: Request) -> u64 {
        self.change(|inner| push_job(inner, key, request))
    }

    /// What the app knows of the device's parameters and objects.
    pub fn params(&self, key: &DeviceKey) -> Params {
        self.lock().data.get(key).map(|d| d.params.clone()).unwrap_or_default()
    }

    /// The device's jobs in the order asked.
    pub fn jobs(&self, key: &DeviceKey) -> Vec<Job> {
        self.lock().data.get(key).map(|d| d.jobs.clone()).unwrap_or_default()
    }

    /// The next queued job of the device as an RPC to send now; the job is then sent.
    pub(crate) fn take_next(&self, key: &DeviceKey) -> Option<(u64, Rpc)> {
        let found = {
            let mut inner = self.lock();
            let job = inner.data.get_mut(key)?.jobs.iter_mut().find(|j| j.state == JobState::Queued)?;
            job.state = JobState::Sent;
            Some((job.id, job.request.to_rpc(job.id)))
        };
        self.change(|_| ());
        found
    }

    /// The device's answer to job `id`.
    pub(crate) fn complete(&self, key: &DeviceKey, id: u64, completed: &Completed) {
        self.change(|inner| {
            let Some(data) = inner.data.get_mut(key) else { return };
            let Some(job) = data.jobs.iter_mut().find(|j| j.id == id) else { return };
            job.state = match jobs::apply(&mut data.params, &job.request, completed) {
                // A Download the device does later: it ends with TransferComplete.
                Ok(Answer::Accepted) if matches!(job.request, Request::Download { .. }) => JobState::Transferring,
                Ok(answer) => JobState::Done(answer),
                Err(failure) => JobState::Failed(failure),
            };
            if job.state != JobState::Transferring {
                job.ended = Some(SystemTime::now());
            }
            let (state, method) = (job.state.clone(), job.request.method());
            if data.setup.and_then(Step::job) == Some(id) {
                next_setup_step(inner, key, method, &state);
            }
            let Some(data) = inner.data.get_mut(key) else { return };
            let finished = data.jobs.iter().filter(|j| j.ended.is_some()).count();
            if finished > KEPT_JOBS
                && let Some(oldest) = data.jobs.iter().position(|j| j.ended.is_some())
            {
                data.jobs.remove(oldest);
            }
        });
    }

    /// Job `id` was sent but its session ended before the answer: it waits for the next one.
    pub(crate) fn requeue(&self, key: &DeviceKey, id: u64) {
        self.change(|inner| {
            if let Some(job) = inner.data.get_mut(key).and_then(|d| d.jobs.iter_mut().find(|j| j.id == id))
                && job.state == JobState::Sent
            {
                job.state = JobState::Queued;
            }
        });
    }

    /// The device's TransferComplete: `command_key` names the job ([`jobs::command_key`]);
    /// `fault_code` 0 is success.
    pub(crate) fn transfer_complete(&self, key: &DeviceKey, command_key: &str, fault_code: u32, fault_text: &str) {
        let Some(id) = jobs::job_of_command_key(command_key) else { return };
        self.change(|inner| {
            if let Some(job) = inner.data.get_mut(key).and_then(|d| d.jobs.iter_mut().find(|j| j.id == id)) {
                job.state = if fault_code == 0 {
                    JobState::Done(Answer::Transferred)
                } else {
                    JobState::Failed(Failure::Transfer { code: fault_code, text: fault_text.to_owned() })
                };
                job.ended = Some(SystemTime::now());
            }
        });
    }

    /// The last Connection Request to the device and when it was sent.
    pub fn cr_state(&self, key: &DeviceKey) -> Option<(SystemTime, CrState)> {
        self.lock().data.get(key).and_then(|d| d.cr.clone())
    }

    /// The Connection Request's state; once it has ended, it is also a line of the SOAP log (LOG-5),
    /// with the URL but never the account.
    /// Over XMPP `url` is `xmpp:<the device's address>`, and the row has the device's address.
    pub(crate) fn set_cr(&self, key: &DeviceKey, url: Option<&str>, state: CrState) {
        self.change(|inner| {
            if state != CrState::Sending {
                // An XMPP address keeps its account (no secret); a URL loses any user info.
                let url = url
                    .map(|u| if u.starts_with("xmpp:") { u.to_owned() } else { crate::wirelog::without_user_info(u) });
                let remote = match url.as_deref() {
                    Some(u) if u.starts_with("xmpp:") => {
                        inner.map.get(key).map_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)), |d| d.remote)
                    }
                    Some(u) => crate::wirelog::url_addr(u),
                    None => SocketAddr::from(([0, 0, 0, 0], 0)),
                };
                let kind = WireKind::ConnectionRequest { url, state: state.clone() };
                inner.wire.push_for(remote, Some(key.clone()), kind, b"");
            }
            inner.data.entry(key.clone()).or_default().cr = Some((SystemTime::now(), state));
        });
    }

    /// Every Connection Request still sending ends as `state` (its runtime is gone), so that a
    /// new one can go. No log row: its URL is not kept.
    pub(crate) fn end_sending_crs(&self, state: CrState) {
        self.change(|inner| {
            for data in inner.data.values_mut() {
                if let Some((at, s)) = data.cr.as_mut()
                    && *s == CrState::Sending
                {
                    *at = SystemTime::now();
                    *s = state.clone();
                }
            }
        });
    }

    /// The XMPP account of the device (the local part of its ConnReqJabberID, from its Inform or
    /// a value read), when it has a live session on the built-in XMPP server. With one device in
    /// the list and one account online, that account, even when the device never named it.
    pub fn xmpp_account(&self, key: &DeviceKey) -> Option<String> {
        let inner = self.lock();
        let device = inner.map.get(key)?;
        let named = device.jabber_id.clone().or_else(|| {
            let name = format!("{}ManagementServer.ConnReqJabberID", device.root);
            inner.data.get(key)?.params.get(&name)?.value.clone()
        });
        let account = named.as_deref().and_then(account_of).or_else(|| inner.data.get(key)?.xmpp_user.clone());
        match account {
            Some(a) => inner.xmpp_online.iter().find(|o| o.eq_ignore_ascii_case(&a)).cloned(),
            None if inner.map.len() == 1 && inner.xmpp_online.len() == 1 => inner.xmpp_online.first().cloned(),
            None => None,
        }
    }

    /// The XMPP accounts with a live session.
    pub fn xmpp_online(&self) -> Vec<String> {
        self.lock().xmpp_online.iter().cloned().collect()
    }

    /// Something happened to XMPP `account`: noted, and a line of the SOAP log (for the device
    /// whose ConnReqJabberID names the account, when one does).
    pub(crate) fn xmpp_event(&self, account: &str, event: XmppEvent) {
        self.change(|inner| {
            match event {
                XmppEvent::Connected => {
                    inner.xmpp_online.insert(account.to_owned());
                }
                XmppEvent::Disconnected => {
                    inner.xmpp_online.remove(account);
                }
                _ => {}
            }
            let device = inner.map.values().find(|d| {
                let name = format!("{}ManagementServer.ConnReqJabberID", d.root);
                let named = d.jabber_id.clone().or_else(|| inner.data.get(&d.key)?.params.get(&name)?.value.clone());
                let given = inner.data.get(&d.key).and_then(|x| x.xmpp_user.clone());
                named.as_deref().and_then(account_of).or(given).is_some_and(|a| a.eq_ignore_ascii_case(account))
            });
            let (remote, key) =
                device.map_or((SocketAddr::from(([0, 0, 0, 0], 0)), None), |d| (d.remote, Some(d.key.clone())));
            inner.wire.push_for(remote, key, WireKind::Xmpp { account: account.to_owned(), event, failed: None }, b"");
        });
    }

    /// A connection to the XMPP port from `peer`, before any account is known: a line of the
    /// SOAP log for the device at that address, when one is.
    /// `body`: the reason, if any (see [`crate::refusals::CloseReason`]).
    pub(crate) fn xmpp_peer_event(&self, peer: SocketAddr, event: XmppEvent, body: &str) {
        self.change(|inner| {
            let key = inner.map.values().find(|d| d.remote.ip() == peer.ip()).map(|d| d.key.clone());
            let kind = WireKind::Xmpp { account: String::new(), event, failed: None };
            inner.wire.push_for(peer, key, kind, body.as_bytes());
        });
    }

    /// The SOAP message log, oldest first.
    pub fn wire_log(&self) -> Vec<WireEntry> {
        self.lock().wire.entries()
    }

    pub fn clear_wire_log(&self) {
        self.change(|inner| inner.wire.clear());
    }

    /// From the listener's taps: a short lock, a copy of the bytes, then the UI is told.
    pub(crate) fn record_wire(&self, remote: SocketAddr, kind: WireKind, body: &[u8]) {
        self.change(|inner| inner.wire.push(remote, kind, body));
    }

    /// What the file server sent, newest last.
    pub fn served(&self) -> Vec<Served> {
        self.lock().served.clone()
    }

    pub(crate) fn record_served(&self, served: Served) {
        self.change(|inner| {
            inner.served.push(served);
            if inner.served.len() > KEPT_SERVED {
                inner.served.remove(0);
            }
        });
    }
}

/// Adds a queued job for `key`; returns its id.
fn push_job(inner: &mut Inner, key: &DeviceKey, request: Request) -> u64 {
    inner.next_job += 1;
    let id = inner.next_job;
    let job = Job { id, request, state: JobState::Queued, asked: SystemTime::now(), ended: None };
    inner.data.entry(key.clone()).or_default().jobs.push(job);
    id
}

/// A line of the SOAP log about the XMPP set-up of `key`; a failure names the job that failed.
fn setup_line(
    inner: &mut Inner,
    key: &DeviceKey,
    account: &str,
    event: XmppEvent,
    failed: Option<(&'static str, JobState)>,
) {
    let remote = inner.map.get(key).map_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)), |d| d.remote);
    inner.wire.push_for(remote, Some(key.clone()), WireKind::Xmpp { account: account.to_owned(), event, failed }, b"");
}

/// After an Inform: starts the XMPP set-up of the device when the ACS does them, the device has
/// none under way or done in this run, and it has no XMPP session. A TR-098 device is noted once.
fn start_setup(inner: &mut Inner, key: &DeviceKey) {
    if inner.xmpp_setup.is_none() || inner.data.get(key).is_some_and(|d| d.setup.is_some()) {
        return;
    }
    let Some(device) = inner.map.get(key) else { return };
    let (oui, serial) = (device.key.oui.clone(), device.key.serial.clone());
    if device.root != "Device." {
        inner.data.entry(key.clone()).or_default().setup = Some(Step::Failed);
        setup_line(inner, key, &xmpp_setup::account_for(&oui, &serial, |_| false), XmppEvent::SetupSkipped, None);
        return;
    }
    let given = inner.data.get(key).and_then(|d| d.xmpp_user.clone());
    let account = given.unwrap_or_else(|| {
        let others: Vec<String> =
            inner.data.iter().filter(|(k, _)| *k != key).filter_map(|(_, d)| d.xmpp_user.clone()).collect();
        xmpp_setup::account_for(&oui, &serial, |name| others.iter().any(|o| o == name))
    });
    let online = inner.xmpp_online.iter().any(|o| o.eq_ignore_ascii_case(&account));
    let data = inner.data.entry(key.clone()).or_default();
    data.xmpp_user = Some(account);
    if online {
        data.setup = Some(Step::Done);
        return;
    }
    let read = Request::GetValues {
        names: vec![
            "Device.XMPP.Connection.".into(),
            "Device.ManagementServer.ConnReqXMPPConnection".into(),
            "Device.ManagementServer.ConnReqAllowedJabberIDs".into(),
        ],
    };
    let id = push_job(inner, key, read);
    if let Some(d) = inner.data.get_mut(key) {
        d.setup = Some(Step::Reading(id));
    }
}

/// The job the set-up of `key` waited for ended in `state`: the next step, or the end.
fn next_setup_step(inner: &mut Inner, key: &DeviceKey, method: &'static str, state: &JobState) {
    let Some(config) = inner.xmpp_setup.clone() else { return };
    let Some(data) = inner.data.get(key) else { return };
    let (Some(step), Some(account)) = (data.setup, data.xmpp_user.clone()) else { return };
    let fail = |inner: &mut Inner| {
        if let Some(d) = inner.data.get_mut(key) {
            d.setup = Some(Step::Failed);
        }
        setup_line(inner, key, &account, XmppEvent::SetupFailed, Some((method, state.clone())));
    };
    let JobState::Done(answer) = state else {
        fail(inner);
        return;
    };
    let params = data.params.clone();
    let host = inner.map.get(key).map(|d| xmpp_setup::server_host(config.bind, d.remote.ip()));
    let Some(host) = host else { return };
    // The connection and server to use, or the AddObject that makes the missing one.
    let next = match (step, answer) {
        (Step::Reading(_), _) => match xmpp_setup::pick_connection(&params, &account) {
            Some(c) => Ok(c),
            None => Err(Request::AddObject { path: "Device.XMPP.Connection.".into() }),
        },
        (Step::AddingConnection(_), Answer::Added { instance, .. }) => Ok(*instance),
        (Step::AddingServer { connection, .. }, Answer::Added { instance, .. }) => {
            let set = xmpp_setup::set_values(&params, &config, &account, host, connection, *instance);
            let id = push_job(inner, key, set);
            if let Some(d) = inner.data.get_mut(key) {
                d.setup = Some(Step::Setting(id));
            }
            return;
        }
        (Step::Setting(_), _) => {
            if let Some(d) = inner.data.get_mut(key) {
                d.setup = Some(Step::Done);
                d.written_key = Some(config.key_id);
            }
            setup_line(inner, key, &account, XmppEvent::SetupDone, None);
            return;
        }
        _ => {
            fail(inner);
            return;
        }
    };
    let step = match next {
        Err(add) => Step::AddingConnection(push_job(inner, key, add)),
        Ok(connection) => match xmpp_setup::pick_server(&params, connection) {
            Some(server) => {
                let set = xmpp_setup::set_values(&params, &config, &account, host, connection, server);
                let same_key = inner.data.get(key).and_then(|d| d.written_key) == Some(config.key_id);
                if same_key && xmpp_setup::already_set(&params, &set) {
                    setup_line(inner, key, &account, XmppEvent::SetupAlready, None);
                    Step::Done
                } else {
                    Step::Setting(push_job(inner, key, set))
                }
            }
            None => {
                let add = Request::AddObject { path: format!("Device.XMPP.Connection.{connection}.Server.") };
                Step::AddingServer { connection, job: push_job(inner, key, add) }
            }
        },
    };
    if let Some(d) = inner.data.get_mut(key) {
        d.setup = Some(step);
    }
}

/// The account of a Jabber ID: the local part of `account@domain/resource`.
fn account_of(jid: &str) -> Option<String> {
    let (local, _) = jid.split_once('@')?;
    (!local.is_empty()).then(|| local.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use dhonomos_cwmp_codec::{DeviceId, EventStruct, ParameterValue};

    use super::*;

    fn inform(serial: &str, event: &str) -> Inform {
        Inform {
            device_id: DeviceId {
                manufacturer: "Maker".into(),
                oui: "00AABB".into(),
                product_class: "Box".into(),
                serial_number: serial.into(),
            },
            events: vec![EventStruct { event_code: event.into(), command_key: String::new() }],
            parameter_list: vec![
                ParameterValue::new("Device.DeviceInfo.SoftwareVersion", "1.2.3", "string"),
                ParameterValue::new(
                    "Device.ManagementServer.ConnectionRequestURL",
                    "http://192.0.2.1:7547/cr",
                    "string",
                ),
            ],
            ..Inform::default()
        }
    }

    #[test]
    fn an_inform_adds_then_refreshes_one_device() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let devices = Devices::new(Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        }));
        let from: SocketAddr = "192.0.2.1:50000".parse().unwrap();
        let key = devices.record_inform(&inform("S1", "1 BOOT"), from, None, SystemTime::UNIX_EPOCH);
        devices.record_inform(&inform("S1", "2 PERIODIC"), from, Some("1.4"), SystemTime::UNIX_EPOCH);
        let (rev, list) = devices.snapshot();
        assert_eq!((rev, list.len(), calls.load(Ordering::SeqCst)), (2, 1, 2));
        let d = devices.get(&key).unwrap();
        assert_eq!(d.events, ["2 PERIODIC"]);
        assert_eq!(d.informs, 2);
        assert_eq!(d.cwmp_version.as_deref(), Some("1.4"));
        assert_eq!(d.software_version.as_deref(), Some("1.2.3"));
        assert_eq!(d.connection_request_url.as_deref(), Some("http://192.0.2.1:7547/cr"));
        devices.record_inform(&inform("S0", "0 BOOTSTRAP"), from, None, SystemTime::UNIX_EPOCH);
        let serials: Vec<String> = devices.snapshot().1.into_iter().map(|d| d.key.serial).collect();
        assert_eq!(serials, ["S0", "S1"], "key order");
        devices.clear();
        assert_eq!(devices.snapshot().1.len(), 0);
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    /// §5: a Connection Request still sending when the ACS stops ends, so the next can go.
    #[test]
    fn a_sending_connection_request_ends_when_the_acs_stops() {
        let devices = Devices::new(Arc::new(|| {}));
        let from: SocketAddr = "192.0.2.1:50000".parse().unwrap();
        let key = devices.record_inform(&inform("S1", "1 BOOT"), from, None, SystemTime::UNIX_EPOCH);
        devices.set_cr(&key, Some("http://192.0.2.1:7547/cr"), CrState::Sending);
        devices.end_sending_crs(CrState::Failed(CrFailure::Stopped));
        assert_eq!(devices.cr_state(&key).map(|(_, s)| s), Some(CrState::Failed(CrFailure::Stopped)));
        // An ended one stays as it was.
        devices.set_cr(&key, None, CrState::Accepted);
        devices.end_sending_crs(CrState::Failed(CrFailure::Stopped));
        assert_eq!(devices.cr_state(&key).map(|(_, s)| s), Some(CrState::Accepted));
    }
}
