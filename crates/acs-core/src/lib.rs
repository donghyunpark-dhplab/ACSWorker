//! The built-in ACS of ACSWorker, without UI: the CWMP listener (Dhonomos `cwmp-server`) with the
//! app's own [`Backend`](dhonomos_cwmp_server::Backend), and the list of devices that have sent an
//! Inform.
//!
//! The UI starts an [`Acs`] with an [`AcsConfig`] and reads [`Devices`]; the listener calls the
//! `notify` callback of [`Devices`] after every change so that the UI can repaint.

mod backend;
mod config;
mod devices;
mod fileserver;
mod ifaces;
mod jobs;
mod refusals;
mod runtime;
mod tls;
mod wirelog;
mod xmpp;
mod xmpp_setup;

pub use config::{
    AcsConfig, Auth, ConfigError, DEFAULT_FILE_PORT, DEFAULT_PORT, DEFAULT_XMPP_DOMAIN, DEFAULT_XMPP_PORT, is_domain,
};
pub use devices::{CrFailure, CrState, Device, DeviceKey, Devices, Notify, Served, XmppEvent};
pub use fileserver::{files, servable_name};
pub use ifaces::{Interface, ipv4_interfaces};
pub use jobs::{Answer, Failure, Job, JobState, PARAMETER_KEY, Param, Params, Request, command_key};
pub use refusals::CloseReason;
pub use runtime::{Acs, Server, StartError};
pub use tls::{CA_FILE, ensure_ca, regenerate_ca};
pub use wirelog::{MASK, WireEntry, WireKind, is_secret, mask_passwords};
