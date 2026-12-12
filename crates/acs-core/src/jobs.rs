//! What the user asks a device (a [`Request`]), its way through the device's next session (a
//! [`Job`]), and what the answers say about the device's parameters ([`Params`]).
//!
//! The ACS can only ask while the device has a session open: a request waits in the device's
//! queue until the device's next Inform (or, from step A6, a Connection Request), and is then sent
//! in that session, one at a time, in order.

use std::collections::BTreeMap;
use std::time::SystemTime;

use dhonomos_cwmp_codec::{
    AddObject, DeleteObject, Download, FactoryReset, GetParameterNames, GetParameterValues, ParameterValue, Reboot,
    Rpc, SetParameterValues,
};
use dhonomos_cwmp_session::{Completed, Outcome};

/// The CommandKey of a job's Reboot or Download: the device sends it back (in the `M Reboot` event,
/// in TransferComplete), which ties the answer to the job.
pub fn command_key(id: u64) -> String {
    format!("ACSWorker-{id}")
}

/// The job id of a CommandKey made by [`command_key`].
pub fn job_of_command_key(key: &str) -> Option<u64> {
    key.strip_prefix("ACSWorker-")?.parse().ok()
}

/// The ParameterKey the app sends with SetParameterValues, AddObject and DeleteObject (the device
/// reports it back in ManagementServer.ParameterKey).
pub const PARAMETER_KEY: &str = "ACSWorker";

/// One question to a device (CWMP RPCs of TR-069 A.3.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// GetParameterNames. `next_level`: only the direct children of `path`.
    GetNames {
        path: String,
        next_level: bool,
    },
    /// GetParameterValues; a name ending in `.` asks for the whole subtree.
    GetValues {
        names: Vec<String>,
    },
    /// SetParameterValues: (name, value, xsd type such as `string`, `boolean`, `unsignedInt`).
    SetValues {
        values: Vec<(String, String, String)>,
    },
    /// AddObject on a multi-instance object (`path` ends in `.`, e.g. `Device.WiFi.SSID.`).
    AddObject {
        path: String,
    },
    /// DeleteObject of one instance (`path` ends in `.`, e.g. `Device.WiFi.SSID.2.`).
    DeleteObject {
        path: String,
    },
    /// Reboot ("restart" on the screens).
    Reboot,
    FactoryReset,
    /// Download of a file the built-in file server serves: `file_type` as TR-069 A.3.2.8 names it
    /// (e.g. `1 Firmware Upgrade Image`), `url` on the file server, the file's size.
    Download {
        file_type: String,
        file_name: String,
        url: String,
        size: u32,
    },
}

impl Request {
    /// The CWMP method name (the same in both languages, shown as it is).
    pub fn method(&self) -> &'static str {
        match self {
            Request::GetNames { .. } => "GetParameterNames",
            Request::GetValues { .. } => "GetParameterValues",
            Request::SetValues { .. } => "SetParameterValues",
            Request::AddObject { .. } => "AddObject",
            Request::DeleteObject { .. } => "DeleteObject",
            Request::Reboot => "Reboot",
            Request::FactoryReset => "FactoryReset",
            Request::Download { .. } => "Download",
        }
    }

    /// The RPC of job `id`.
    pub(crate) fn to_rpc(&self, id: u64) -> Rpc {
        match self {
            Request::GetNames { path, next_level } => {
                GetParameterNames { parameter_path: path.clone(), next_level: *next_level }.into()
            }
            Request::GetValues { names } => GetParameterValues { parameter_names: names.clone() }.into(),
            Request::SetValues { values } => SetParameterValues {
                parameter_list: values.iter().map(|(n, v, t)| ParameterValue::new(n, v, t)).collect(),
                parameter_key: PARAMETER_KEY.into(),
            }
            .into(),
            Request::AddObject { path } => {
                AddObject { object_name: path.clone(), parameter_key: PARAMETER_KEY.into() }.into()
            }
            Request::DeleteObject { path } => {
                DeleteObject { object_name: path.clone(), parameter_key: PARAMETER_KEY.into() }.into()
            }
            Request::Reboot => Reboot { command_key: command_key(id) }.into(),
            Request::FactoryReset => FactoryReset {}.into(),
            Request::Download { file_type, file_name, url, size } => Download {
                command_key: command_key(id),
                file_type: file_type.clone(),
                url: url.clone(),
                file_size: *size,
                target_file_name: file_name.clone(),
                ..Download::default()
            }
            .into(),
        }
    }
}

/// Where a job is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    /// Waiting for the device's next session.
    Queued,
    /// Sent in the open session; waiting for the answer.
    Sent,
    /// A Download the device took on and does later: waiting for its TransferComplete.
    Transferring,
    Done(Answer),
    Failed(Failure),
}

/// A good answer, as far as the user needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// How many names or values came back.
    Names(usize),
    Values(usize),
    /// SetParameterValues, AddObject, DeleteObject: `status` 1 = applied once the device
    /// restarts or commits (TR-069 A.3.2.1).
    Set {
        status: i32,
    },
    Added {
        instance: u32,
        status: i32,
    },
    Deleted {
        status: i32,
    },
    /// Reboot and FactoryReset were taken on (the device restarts after the session).
    Accepted,
    /// The device reported the Download done (TransferComplete without a fault).
    Transferred,
}

/// Why a job failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The device answered with a CWMP fault; per-parameter faults of SetParameterValues too
    /// (name, code, text).
    Fault { code: u32, text: String, params: Vec<(String, u32, String)> },
    /// The device answered with another method's response (named).
    Mismatch(String),
    /// The device ended its turn without answering.
    NoResponse,
    /// TransferComplete with a fault (e.g. 9010 download failure).
    Transfer { code: u32, text: String },
}

/// One request and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: u64,
    pub request: Request,
    pub state: JobState,
    /// When it was asked, and when it ended (this PC's clock).
    pub asked: SystemTime,
    pub ended: Option<SystemTime>,
}

/// What the app knows of one parameter or object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Param {
    /// `None` until read (objects have none).
    pub value: Option<String>,
    /// The xsd type the device gave with the value (`string`, `boolean`, ...).
    pub xsd_type: Option<String>,
    /// From GetParameterNames; `None` until names were read. For an object: AddObject (a table)
    /// or DeleteObject (an instance) is allowed.
    pub writable: Option<bool>,
}

/// The parameters and objects of a device by full name; an object's name ends in `.`.
pub type Params = BTreeMap<String, Param>;

/// Whether `name` is `path` itself or under it (`path` ends in `.`).
fn under(name: &str, path: &str) -> bool {
    name.starts_with(path)
}

/// Whether `name` is a direct child of `path`: no further `.` after `path`, except the one ending
/// an object's name.
fn direct_child(name: &str, path: &str) -> bool {
    match name.strip_prefix(path) {
        Some(rest) if !rest.is_empty() => !rest.trim_end_matches('.').contains('.'),
        _ => false,
    }
}

/// Whether `name` is an instance of a table (`…Table.3.`).
fn is_instance(name: &str) -> bool {
    name.strip_suffix('.').and_then(|n| n.rsplit('.').next()).is_some_and(|last| last.parse::<u32>().is_ok())
}

/// Adds the objects above `name` (`Device.A.B.c` -> `Device.`, `Device.A.`, `Device.A.B.`), so that
/// a value read alone still sits in a tree.
fn add_parents(params: &mut Params, name: &str) {
    let mut end = 0;
    while let Some(dot) = name[end..].find('.') {
        end += dot + 1;
        if end < name.len() {
            params.entry(name[..end].to_owned()).or_default();
        }
    }
}

/// What a finished request means for `params`, and its answer.
pub(crate) fn apply(params: &mut Params, request: &Request, completed: &Completed) -> Result<Answer, Failure> {
    let rpc = match &completed.outcome {
        Outcome::Response(rpc) => rpc,
        Outcome::Fault(f) => {
            return Err(Failure::Fault {
                code: f.code,
                text: f.string.clone(),
                params: f
                    .set_parameter_values_faults
                    .iter()
                    .map(|p| (p.parameter_name.clone(), p.fault_code, p.fault_string.clone()))
                    .collect(),
            });
        }
        Outcome::Mismatch(rpc) => return Err(Failure::Mismatch(rpc.name().to_owned())),
        Outcome::NoResponse => return Err(Failure::NoResponse),
    };
    match (request, rpc) {
        (Request::GetNames { path, next_level }, Rpc::GetParameterNamesResponse(r)) => {
            // The answer is the whole truth about what it covers: what it no longer lists is gone.
            let listed: std::collections::BTreeSet<&str> = r.parameter_list.iter().map(|p| p.name.as_str()).collect();
            params.retain(|name, _| {
                let covered = if *next_level { direct_child(name, path) } else { under(name, path) && name != path };
                !covered || listed.contains(name.as_str())
            });
            for p in &r.parameter_list {
                add_parents(params, &p.name);
                params.entry(p.name.clone()).or_default().writable = Some(p.writable);
            }
            Ok(Answer::Names(r.parameter_list.len()))
        }
        (Request::GetValues { names }, Rpc::GetParameterValuesResponse(r)) => {
            // The answer is the whole truth about the subtrees asked for: a value it no longer
            // lists is gone, and so is an instance with no value left (a table emptied by a factory
            // reset). Objects otherwise stay (their writability came from GetParameterNames).
            let listed: std::collections::BTreeSet<&str> = r.parameter_list.iter().map(|p| p.name.as_str()).collect();
            for path in names.iter().filter(|n| n.ends_with('.')) {
                params.retain(|name, _| !under(name, path) || name.ends_with('.') || listed.contains(name.as_str()));
                let empty: Vec<String> = params
                    .keys()
                    .filter(|n| under(n, path) && *n != path && is_instance(n))
                    .filter(|inst| !params.keys().any(|k| !k.ends_with('.') && k.starts_with(inst.as_str())))
                    .filter(|inst| !r.parameter_list.iter().any(|p| p.name.starts_with(inst.as_str())))
                    .cloned()
                    .collect();
                params.retain(|name, _| !empty.iter().any(|inst| name.starts_with(inst.as_str())));
            }
            for p in &r.parameter_list {
                add_parents(params, &p.name);
                let e = params.entry(p.name.clone()).or_default();
                e.value = Some(p.value.clone());
                e.xsd_type = p.xsd_type.clone();
            }
            Ok(Answer::Values(r.parameter_list.len()))
        }
        (Request::SetValues { values }, Rpc::SetParameterValuesResponse(r)) => {
            for (name, value, xsd) in values {
                let e = params.entry(name.clone()).or_default();
                // A password written to the device is not kept: it would show in the tree.
                e.value = (!crate::wirelog::is_secret(name)).then(|| value.clone());
                e.xsd_type = Some(xsd.clone());
            }
            Ok(Answer::Set { status: r.status })
        }
        (Request::AddObject { path }, Rpc::AddObjectResponse(r)) => {
            params.entry(format!("{path}{}.", r.instance_number)).or_default().writable = Some(true);
            Ok(Answer::Added { instance: r.instance_number, status: r.status })
        }
        (Request::DeleteObject { path }, Rpc::DeleteObjectResponse(r)) => {
            params.retain(|name, _| !under(name, path));
            Ok(Answer::Deleted { status: r.status })
        }
        (Request::Reboot, Rpc::RebootResponse(_)) | (Request::FactoryReset, Rpc::FactoryResetResponse(_)) => {
            Ok(Answer::Accepted)
        }
        // Status 0: done already; 1: the device does it later and sends TransferComplete.
        (Request::Download { .. }, Rpc::DownloadResponse(r)) => {
            Ok(if r.status == 0 { Answer::Transferred } else { Answer::Accepted })
        }
        (_, other) => Err(Failure::Mismatch(other.name().to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use dhonomos_cwmp_codec::{
        AddObjectResponse, DeleteObjectResponse, Fault, GetParameterNamesResponse, GetParameterValuesResponse,
        ParameterInfo, SetParameterValuesFault,
    };

    use super::*;

    fn done(request: &Request, outcome: Outcome) -> Completed {
        Completed { request_id: "1".into(), method: request.method().into(), outcome, id_matched: true }
    }

    fn names(list: &[(&str, bool)]) -> Rpc {
        GetParameterNamesResponse {
            parameter_list: list.iter().map(|(n, w)| ParameterInfo { name: (*n).into(), writable: *w }).collect(),
        }
        .into()
    }

    #[test]
    fn names_then_values_build_the_tree_and_a_new_answer_drops_what_is_gone() {
        let mut p = Params::new();
        let all = Request::GetNames { path: "Device.".into(), next_level: false };
        let r = names(&[
            ("Device.WiFi.", false),
            ("Device.WiFi.SSID.", true),
            ("Device.WiFi.SSID.1.", true),
            ("Device.WiFi.SSID.1.SSID", true),
        ]);
        assert_eq!(apply(&mut p, &all, &done(&all, Outcome::Response(r))), Ok(Answer::Names(4)));
        assert!(p.contains_key("Device."), "parents are added");
        assert_eq!(p["Device.WiFi.SSID.1.SSID"].writable, Some(true));

        let get = Request::GetValues { names: vec!["Device.WiFi.".into()] };
        let r: Rpc = GetParameterValuesResponse {
            parameter_list: vec![ParameterValue::new("Device.WiFi.SSID.1.SSID", "lab", "string")],
        }
        .into();
        assert_eq!(apply(&mut p, &get, &done(&get, Outcome::Response(r))), Ok(Answer::Values(1)));
        assert_eq!(p["Device.WiFi.SSID.1.SSID"].value.as_deref(), Some("lab"));

        // The instance is gone from the next answer about the table.
        let level = Request::GetNames { path: "Device.WiFi.SSID.".into(), next_level: true };
        assert_eq!(apply(&mut p, &level, &done(&level, Outcome::Response(names(&[])))), Ok(Answer::Names(0)));
        assert!(!p.contains_key("Device.WiFi.SSID.1."));
        assert!(p.contains_key("Device.WiFi.SSID.1.SSID"), "next level only drops direct children");
    }

    /// A table emptied on the device (a factory reset): the next read of it drops the instance
    /// and its values, so nothing is written to an instance that is gone; the table stays.
    #[test]
    fn a_read_of_a_subtree_drops_what_the_device_no_longer_has() {
        let mut p = Params::new();
        let get = Request::GetValues { names: vec!["Device.XMPP.Connection.".into()] };
        let full: Rpc = GetParameterValuesResponse {
            parameter_list: vec![
                ParameterValue::new("Device.XMPP.Connection.1.Username", "dev", "string"),
                ParameterValue::new("Device.XMPP.Connection.1.Server.1.Port", "5222", "unsignedInt"),
            ],
        }
        .into();
        apply(&mut p, &get, &done(&get, Outcome::Response(full))).unwrap();
        p.entry("Device.XMPP.Connection.".into()).or_default().writable = Some(true);
        let other = Request::GetValues { names: vec!["Device.DeviceInfo.".into()] };
        let info: Rpc = GetParameterValuesResponse {
            parameter_list: vec![ParameterValue::new("Device.DeviceInfo.SoftwareVersion", "1", "string")],
        }
        .into();
        apply(&mut p, &other, &done(&other, Outcome::Response(info))).unwrap();
        let empty: Rpc = GetParameterValuesResponse { parameter_list: vec![] }.into();
        apply(&mut p, &get, &done(&get, Outcome::Response(empty))).unwrap();
        assert!(!p.keys().any(|k| k.starts_with("Device.XMPP.Connection.1")), "{:?}", p.keys().collect::<Vec<_>>());
        assert_eq!(p["Device.XMPP.Connection."].writable, Some(true), "the table stays");
        assert!(p.contains_key("Device.DeviceInfo.SoftwareVersion"), "other subtrees are not touched");
    }

    /// A password written to a device is not kept in the tree (it would show).
    #[test]
    fn a_written_password_is_not_kept() {
        let mut p = Params::new();
        let set = Request::SetValues {
            values: vec![
                ("Device.XMPP.Connection.1.Username".into(), "dev".into(), "string".into()),
                ("Device.XMPP.Connection.1.Password".into(), "s3cret".into(), "string".into()),
            ],
        };
        let r: Rpc = dhonomos_cwmp_codec::SetParameterValuesResponse { status: 0 }.into();
        apply(&mut p, &set, &done(&set, Outcome::Response(r))).unwrap();
        assert_eq!(p["Device.XMPP.Connection.1.Username"].value.as_deref(), Some("dev"));
        assert_eq!(p["Device.XMPP.Connection.1.Password"].value, None);
    }

    #[test]
    fn set_add_delete_and_faults() {
        let mut p = Params::new();
        let set = Request::SetValues { values: vec![("Device.X.Enable".into(), "true".into(), "boolean".into())] };
        let ok: Rpc = dhonomos_cwmp_codec::SetParameterValuesResponse { status: 1 }.into();
        assert_eq!(apply(&mut p, &set, &done(&set, Outcome::Response(ok))), Ok(Answer::Set { status: 1 }));
        assert_eq!(p["Device.X.Enable"].value.as_deref(), Some("true"));

        let add = Request::AddObject { path: "Device.T.".into() };
        let r: Rpc = AddObjectResponse { instance_number: 3, status: 0 }.into();
        assert_eq!(
            apply(&mut p, &add, &done(&add, Outcome::Response(r))),
            Ok(Answer::Added { instance: 3, status: 0 })
        );
        p.insert("Device.T.3.Name".into(), Param::default());
        let del = Request::DeleteObject { path: "Device.T.3.".into() };
        let r: Rpc = DeleteObjectResponse { status: 0 }.into();
        assert_eq!(apply(&mut p, &del, &done(&del, Outcome::Response(r))), Ok(Answer::Deleted { status: 0 }));
        assert!(!p.keys().any(|k| k.starts_with("Device.T.3.")));

        let mut fault = Fault::new(9003, "Invalid arguments");
        fault.set_parameter_values_faults.push(SetParameterValuesFault {
            parameter_name: "Device.X.Enable".into(),
            fault_code: 9008,
            fault_string: "Attempt to set a non-writable parameter".into(),
        });
        let failed = apply(&mut p, &set, &done(&set, Outcome::Fault(fault)));
        assert_eq!(
            failed,
            Err(Failure::Fault {
                code: 9003,
                text: "Invalid arguments".into(),
                params: vec![("Device.X.Enable".into(), 9008, "Attempt to set a non-writable parameter".into())],
            })
        );
        assert_eq!(apply(&mut p, &set, &done(&set, Outcome::NoResponse)), Err(Failure::NoResponse));
    }

    #[test]
    fn direct_children() {
        assert!(direct_child("Device.A.", "Device."));
        assert!(direct_child("Device.A", "Device."));
        assert!(!direct_child("Device.A.B", "Device."));
        assert!(!direct_child("Device.", "Device."));
    }
}
