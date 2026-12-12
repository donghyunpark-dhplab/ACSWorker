//! The app's [`Backend`]: one login for every CPE, the device list, and the queue of requests the
//! user asked each device ([`crate::jobs`]).

use std::time::SystemTime;

use dhonomos_cwmp_codec::{Fault, Rpc};
use std::net::SocketAddr;

use dhonomos_cwmp_server::{Backend, InformContext, WireDirection};
use dhonomos_cwmp_session::Completed;

use crate::devices::{DeviceKey, Devices};
use crate::wirelog::WireKind;

pub(crate) struct AppBackend {
    pub devices: Devices,
    /// The login every CPE uses; `None` when login is off.
    pub login: Option<(String, String)>,
}

impl Backend for AppBackend {
    type Device = DeviceKey;
    /// The job's id.
    type Task = u64;

    async fn password(&self, username: &str) -> Option<String> {
        let (user, password) = self.login.as_ref()?;
        (user == username).then(|| password.clone())
    }

    async fn inform(&self, ctx: InformContext<'_>) -> Result<DeviceKey, Fault> {
        Ok(self.devices.record_inform(ctx.inform, ctx.remote, ctx.cwmp_version, SystemTime::now()))
    }

    /// TransferComplete ends a Download job (its CommandKey names the job). Other CPE requests
    /// (RequestDownload, AutonomousTransferComplete, ...) are answered and otherwise left alone.
    async fn cpe_request(&self, device: &DeviceKey, rpc: &Rpc) -> Result<(), Fault> {
        if let Rpc::TransferComplete(tc) = rpc {
            self.devices.transfer_complete(device, &tc.command_key, tc.fault.fault_code, &tc.fault.fault_string);
        }
        Ok(())
    }

    async fn next_request(&self, device: &DeviceKey) -> Option<(u64, Rpc)> {
        self.devices.take_next(device)
    }

    async fn completed(&self, device: &DeviceKey, task: u64, completed: Completed) {
        self.devices.complete(device, task, &completed);
    }

    /// The SOAP log: a copy under a short lock (the request path must not wait long).
    fn wire(&self, direction: WireDirection, remote: SocketAddr, body: &[u8]) {
        let kind = match direction {
            WireDirection::FromCpe => WireKind::FromCpe,
            WireDirection::ToCpe => WireKind::ToCpe,
        };
        self.devices.record_wire(remote, kind, body);
    }

    /// A refused request goes into the SOAP log too (the UI tells the normal Digest challenge
    /// apart from a failed login).
    fn rejected(&self, remote: SocketAddr, status: u16, username: Option<&str>) {
        let kind = WireKind::Refused { status, username: username.map(str::to_owned) };
        self.devices.record_wire(remote, kind, &[]);
    }

    async fn session_ended(&self, device: &DeviceKey, task: Option<u64>, aborted: bool) {
        // An answer that never came: the request waits for the next session (Dhonomos asks the
        // backend to put an unfinished task back).
        if let (Some(id), true) = (task, aborted) {
            self.devices.requeue(device, id);
        }
    }
}
