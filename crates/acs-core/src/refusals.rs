//! Why a device's XMPP connection ended before any login, from what the Dhonomos XMPP server
//! tells about it: its refusal events (`info`, targets `dhonomos_xmpp` and `dhonomos_common`),
//! `reason` `tls_handshake` (with the rustls `error`), `tls_handshake_timeout` and `stream_error`
//! (with the XMPP `condition`). Dhonomos sends these to `tracing` only, so this is a small
//! `tracing` subscriber of its own that keeps the last such reason; the relay takes the reasons
//! that came while one of its connections was open.
//!
//! Dhonomos writes one line per listener, reason and source address in ten minutes; behind the
//! relay every source is 127.0.0.1, so a second failure soon after the first has no reason (its row
//! then says only that the connection ended before a login).

use std::fmt::Debug;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// Why a connection ended before a login, as Dhonomos said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// The TLS handshake failed; the rustls error as it is (e.g. `AlertReceived(UnknownCA)`).
    Tls(String),
    TlsTimeout,
    /// The server closed the stream with this XMPP condition (e.g. `host-unknown`).
    Stream(String),
}

impl CloseReason {
    /// As kept in a log entry's body.
    pub(crate) fn encode(&self) -> String {
        match self {
            CloseReason::Tls(e) => format!("tls:{e}"),
            CloseReason::TlsTimeout => "tls-timeout".into(),
            CloseReason::Stream(c) => format!("stream:{c}"),
        }
    }

    pub(crate) fn decode(body: &str) -> Option<CloseReason> {
        if body == "tls-timeout" {
            return Some(CloseReason::TlsTimeout);
        }
        if let Some(e) = body.strip_prefix("tls:") {
            return Some(CloseReason::Tls(e.to_owned()));
        }
        body.strip_prefix("stream:").map(|c| CloseReason::Stream(c.to_owned()))
    }
}

/// The reasons seen, each with a number that goes up.
static SEEN: AtomicU64 = AtomicU64::new(0);
static LAST: Mutex<Option<(u64, CloseReason)>> = Mutex::new(None);

/// The number of the last reason seen (a relay connection notes it when it opens).
pub(crate) fn mark() -> u64 {
    SEEN.load(Ordering::SeqCst)
}

/// The last reason, if it came after `mark`.
pub(crate) fn since(mark: u64) -> Option<CloseReason> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    last.as_ref().filter(|(n, _)| *n > mark).map(|(_, r)| r.clone())
}

fn note(reason: CloseReason) {
    let n = SEEN.fetch_add(1, Ordering::SeqCst) + 1;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((n, reason));
}

/// Installs the subscriber for the whole process, once (a later call, or another subscriber
/// already set, changes nothing).
pub(crate) fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing::subscriber::set_global_default(Refusals);
    });
}

struct Refusals;

#[derive(Default)]
struct Fields {
    listener: String,
    reason: String,
    error: String,
    condition: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.set(field, value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.set(field, format!("{value:?}"));
    }
}

impl Fields {
    fn set(&mut self, field: &Field, value: String) {
        match field.name() {
            "listener" => self.listener = value,
            "reason" => self.reason = value,
            "error" => self.error = value,
            "condition" => self.condition = value,
            _ => {}
        }
    }
}

impl Subscriber for Refusals {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event()
            && *metadata.level() <= Level::INFO
            && (metadata.target().starts_with("dhonomos_xmpp") || metadata.target().starts_with("dhonomos_common"))
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut f = Fields::default();
        event.record(&mut f);
        if f.listener != "xmpp" {
            return;
        }
        match f.reason.as_str() {
            "tls_handshake" => note(CloseReason::Tls(f.error)),
            "tls_handshake_timeout" => note(CloseReason::TlsTimeout),
            "stream_error" => note(CloseReason::Stream(f.condition)),
            _ => {}
        }
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_goes_through_a_log_body() {
        for r in [
            CloseReason::Tls("AlertReceived(UnknownCA)".into()),
            CloseReason::TlsTimeout,
            CloseReason::Stream("host-unknown".into()),
        ] {
            assert_eq!(CloseReason::decode(&r.encode()), Some(r));
        }
        assert_eq!(CloseReason::decode(""), None);
    }
}
