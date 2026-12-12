//! The SOAP message log (A4): every body exchanged with a CPE, as it went over the wire, every
//! refused request, and the result of every Connection Request the ACS made (LOG-5). Filled by the Dhonomos `wire` and `rejected` taps on the listener's request
//! path, so adding an entry only copies the bytes under a short lock.
//!
//! A body holds whatever the device and the ACS sent, passwords included (SetParameterValues of a
//! password, Download's Password): it is kept as it is, and [`mask_passwords`] hides those values
//! wherever it is shown, copied or written to a file (no passwords on screen or disk).

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::time::SystemTime;

use crate::devices::{CrState, DeviceKey, XmppEvent};
use crate::jobs::JobState;

/// Entries kept (the oldest go first).
const KEPT: usize = 2000;
/// Body bytes kept in all; past it the oldest entries go first.
const KEPT_BYTES: usize = 32 << 20;

/// What an entry is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireKind {
    /// A request body from the CPE (after its Content-Encoding is undone).
    FromCpe,
    /// A response body to the CPE (HTTP 200); empty = the 204 that ends the session.
    ToCpe,
    /// A refused request: HTTP status, and the username the CPE presented (unverified).
    Refused { status: u16, username: Option<String> },
    /// A Connection Request from the ACS to the device, and how it ended (never `Sending`). `url` is
    /// the device's ConnectionRequestURL without any user info; the account is never logged.
    ConnectionRequest { url: Option<String>, state: CrState },
    /// The built-in XMPP server: a device account connected, went away, or was refused; the
    /// XMPP set-up of a device. A failed set-up has the method and state of the failed job.
    Xmpp { account: String, event: XmppEvent, failed: Option<(&'static str, JobState)> },
}

/// One logged message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireEntry {
    /// Goes up by one per entry, never reused (the UI keeps its selection by it).
    pub seq: u64,
    pub at: SystemTime,
    pub remote: SocketAddr,
    /// The device, once its Inform on this connection is known.
    pub device: Option<DeviceKey>,
    pub kind: WireKind,
    /// The body as text (invalid UTF-8 replaced); empty for a refusal and the session end.
    pub body: String,
}

impl WireEntry {
    /// The first element in the SOAP Body: the RPC name (`Inform`, `GetParameterValuesResponse`,
    /// `Fault`), or `None` for an empty body or one that is not SOAP.
    pub fn method(&self) -> Option<&str> {
        let body_at = find_element(&self.body, "Body")?;
        let rest = &self.body[body_at..];
        let open = rest.find('>')?;
        let mut tail = &rest[open + 1..];
        loop {
            let lt = tail.find('<')?;
            tail = &tail[lt + 1..];
            if tail.starts_with('?') || tail.starts_with('!') {
                continue;
            }
            if tail.starts_with('/') {
                return None;
            }
            let end = tail.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
            let name = &tail[..end];
            return Some(name.rsplit(':').next().unwrap_or(name));
        }
    }

    /// A failed Connection Request.
    pub fn is_failed_cr(&self) -> bool {
        matches!(self.kind, WireKind::ConnectionRequest { state: CrState::Failed(_), .. })
    }

    /// Why an XMPP connection ended before any login, when the server said it.
    pub fn close_reason(&self) -> Option<crate::refusals::CloseReason> {
        match self.kind {
            WireKind::Xmpp { event: XmppEvent::ClosedBeforeLogin, .. } => {
                crate::refusals::CloseReason::decode(&self.body)
            }
            _ => None,
        }
    }

    /// The normal Digest challenge every session starts with: 401 without a username.
    pub fn is_challenge(&self) -> bool {
        matches!(self.kind, WireKind::Refused { status: 401, username: None })
    }
}

/// Where `<prefix:name` or `<name` starts as an element (not a closing tag).
fn find_element(text: &str, name: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = text[from..].find('<') {
        let at = from + i;
        let tag = &text[at + 1..];
        let end = tag.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(tag.len());
        let local = tag[..end].rsplit(':').next().unwrap_or("");
        if !tag.starts_with('/') && local == name {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// The log. Lives inside [`crate::Devices`].
#[derive(Default)]
pub(crate) struct WireLog {
    entries: VecDeque<WireEntry>,
    bytes: usize,
    next: u64,
    /// The device each connection (remote address and port) belongs to, from its Inform.
    by_remote: HashMap<SocketAddr, DeviceKey>,
}

impl WireLog {
    pub fn push(&mut self, remote: SocketAddr, kind: WireKind, body: &[u8]) {
        let device = self.by_remote.get(&remote).cloned();
        self.push_for(remote, device, kind, body);
    }

    /// An entry whose device is known already (a Connection Request).
    pub fn push_for(&mut self, remote: SocketAddr, device: Option<DeviceKey>, kind: WireKind, body: &[u8]) {
        self.next += 1;
        let body = String::from_utf8_lossy(body).into_owned();
        self.bytes += body.len();
        self.entries.push_back(WireEntry { seq: self.next, at: SystemTime::now(), remote, device, kind, body });
        while self.entries.len() > KEPT || (self.bytes > KEPT_BYTES && self.entries.len() > 1) {
            if let Some(old) = self.entries.pop_front() {
                self.bytes -= old.body.len();
            }
        }
    }

    /// The Inform on `remote` named `key`: so are the entries of that connection so far (the
    /// Inform's own body arrives before the listener knows the device).
    pub fn tag(&mut self, remote: SocketAddr, key: &DeviceKey) {
        self.by_remote.insert(remote, key.clone());
        for e in self.entries.iter_mut().rev().filter(|e| e.remote == remote) {
            if e.device.is_some() {
                break;
            }
            e.device = Some(key.clone());
        }
    }

    pub fn entries(&self) -> Vec<WireEntry> {
        self.entries.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

/// `url` without user info (`http://user:pass@host/` becomes `http://host/`).
pub(crate) fn without_user_info(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if scheme.is_empty() { format!("{host}{path}") } else { format!("{scheme}://{host}{path}") }
}

/// The address a URL names when its host is an IP address (port 80 when it has none), else the
/// unspecified address: the log keeps a socket address for every entry.
pub(crate) fn url_addr(url: &str) -> SocketAddr {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host.parse()
        .or_else(|_| format!("{host}:80").parse())
        .or_else(|_| format!("[{host}]:80").parse())
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)))
}

/// Parameter name endings whose values are passwords (TR-181 and TR-098 names).
const SECRET_SUFFIXES: [&str; 4] = ["Password", "Passphrase", "PreSharedKey", "KeyPassphrase"];

/// Whether the parameter `name` holds a secret (a password, a key): its value is shown as [`MASK`]
/// in the request list and in an export.
pub fn is_secret(name: &str) -> bool {
    SECRET_SUFFIXES.iter().any(|s| name.trim().ends_with(s))
}
/// What a hidden value becomes.
pub const MASK: &str = "********";

/// `body` with password values hidden: the `Value` of every `ParameterValueStruct` whose `Name`
/// ends in Password, Passphrase, PreSharedKey or KeyPassphrase, and the text of every element
/// whose own name ends so (Download's `Password`). Everything else stays byte for byte.
pub fn mask_passwords(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    // Whether the last <Name> seen held a secret parameter: its next <Value> is hidden.
    let mut secret_name = false;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let tag = &rest[lt..];
        let Some(gt) = tag.find('>') else {
            out.push_str(tag);
            return out;
        };
        let open = &tag[..=gt];
        out.push_str(open);
        rest = &tag[gt + 1..];
        let inner = &open[1..open.len() - 1];
        if inner.starts_with('/') || inner.starts_with('?') || inner.starts_with('!') || inner.ends_with('/') {
            continue;
        }
        let name_end = inner.find(char::is_whitespace).unwrap_or(inner.len());
        let local = inner[..name_end].rsplit(':').next().unwrap_or("");
        let text_end = rest.find('<').unwrap_or(rest.len());
        let text = &rest[..text_end];
        let hide = if local == "Name" {
            secret_name = SECRET_SUFFIXES.iter().any(|s| text.trim().ends_with(s));
            false
        } else if local == "Value" {
            std::mem::take(&mut secret_name)
        } else {
            SECRET_SUFFIXES.iter().any(|s| local.ends_with(s))
        };
        if hide && !text.is_empty() {
            out.push_str(MASK);
            rest = &rest[text_end..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The XMPP account of a device, set with SetParameterValues (Annex K): its password is hidden
    /// in an export like every other password.
    #[test]
    fn an_xmpp_password_set_on_a_device_is_hidden() {
        let spv = "<ParameterValueStruct><Name>Device.XMPP.Connection.1.Username</Name><Value xsi:type=\"xsd:string\">dev1</Value></ParameterValueStruct>\
                   <ParameterValueStruct><Name>Device.XMPP.Connection.1.Password</Name><Value xsi:type=\"xsd:string\">xmpp-s3cret</Value></ParameterValueStruct>";
        let masked = mask_passwords(spv);
        assert!(!masked.contains("xmpp-s3cret"), "{masked}");
        assert!(
            masked.contains("Connection.1.Password</Name><Value xsi:type=\"xsd:string\">********</Value>"),
            "{masked}"
        );
        assert!(masked.contains(">dev1</Value>"), "{masked}");
    }

    fn entry(body: &str) -> WireEntry {
        WireEntry {
            seq: 1,
            at: SystemTime::UNIX_EPOCH,
            remote: "127.0.0.1:1".parse().unwrap(),
            device: None,
            kind: WireKind::FromCpe,
            body: body.into(),
        }
    }

    #[test]
    fn the_method_is_the_first_element_of_the_body() {
        let inform = r#"<?xml version="1.0"?><soap:Envelope xmlns:soap="s"><soap:Header/><soap:Body><cwmp:Inform><DeviceId/></cwmp:Inform></soap:Body></soap:Envelope>"#;
        assert_eq!(entry(inform).method(), Some("Inform"));
        let spaced = "<Envelope><Body>\n  <!-- c -->\n  <cwmp:GetParameterValuesResponse x=\"1\">";
        assert_eq!(entry(spaced).method(), Some("GetParameterValuesResponse"));
        assert_eq!(entry("").method(), None);
        assert_eq!(entry("<Envelope><Body></Body></Envelope>").method(), None);
    }

    #[test]
    fn passwords_are_hidden_and_nothing_else_changes() {
        let spv = "<ParameterValueStruct><Name>Device.WiFi.AccessPoint.1.Security.KeyPassphrase</Name>\
                   <Value xsi:type=\"xsd:string\">s3cret</Value></ParameterValueStruct>\
                   <ParameterValueStruct><Name>Device.WiFi.SSID.1.SSID</Name><Value>lab</Value></ParameterValueStruct>\
                   <ParameterValueStruct><Name>Device.ManagementServer.ConnectionRequestPassword</Name><Value></Value></ParameterValueStruct>";
        let masked = mask_passwords(spv);
        assert!(!masked.contains("s3cret"), "{masked}");
        assert!(masked.contains("<Value xsi:type=\"xsd:string\">********</Value>"), "{masked}");
        assert!(masked.contains("<Value>lab</Value>"), "{masked}");
        assert!(masked.contains("ConnectionRequestPassword</Name><Value></Value>"), "empty stays empty");
        let download =
            "<cwmp:Download><URL>http://x/fw.bin</URL><Username>u</Username><Password>pw</Password></cwmp:Download>";
        assert_eq!(
            mask_passwords(download),
            "<cwmp:Download><URL>http://x/fw.bin</URL><Username>u</Username><Password>********</Password></cwmp:Download>"
        );
        assert_eq!(mask_passwords("no tags"), "no tags");
    }

    #[test]
    fn entries_get_their_device_from_the_inform_on_the_same_connection() {
        let mut log = WireLog::default();
        let a: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let b: SocketAddr = "127.0.0.1:5001".parse().unwrap();
        log.push(a, WireKind::FromCpe, b"inform");
        log.push(b, WireKind::Refused { status: 401, username: None }, b"");
        let key = DeviceKey { oui: "02ACE5".into(), product_class: "P".into(), serial: "S".into() };
        log.tag(a, &key);
        log.push(a, WireKind::ToCpe, b"informresponse");
        let e = log.entries();
        assert_eq!((e[0].device.as_ref(), e[1].device.as_ref(), e[2].device.as_ref()), (Some(&key), None, Some(&key)));
        assert!(e[1].is_challenge());
        assert_eq!(e.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn connection_request_urls_lose_their_user_info() {
        assert_eq!(without_user_info("http://u:p@127.0.0.1:7600/cr"), "http://127.0.0.1:7600/cr");
        assert_eq!(without_user_info("http://127.0.0.1:7600/cr?a=b@c"), "http://127.0.0.1:7600/cr?a=b@c");
        assert_eq!(url_addr("http://u:p@127.0.0.1:7600/cr"), "127.0.0.1:7600".parse().unwrap());
        assert_eq!(url_addr("http://127.0.0.1/cr"), "127.0.0.1:80".parse().unwrap());
        assert_eq!(url_addr("http://[::1]:7600/"), "[::1]:7600".parse().unwrap());
        assert_eq!(url_addr("http://cpe.example/"), "0.0.0.0:0".parse().unwrap());
    }
}
