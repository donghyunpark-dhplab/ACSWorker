//! The SOAP log panel (A4): every message between the ACS and the devices as it went over the
//! wire, and every refused request, for the selected device or for all. A list on the left, the
//! raw text of the chosen message on the right (selectable, to copy).
//!
//! The normal login challenge at the start of every Digest session (401 without a username) is a
//! plain, faint line; a 401 with a username is a failed login and stands out (COL-1 error colour),
//! as does any other refusal. A Connection Request the ACS made is a line too (LOG-5), red when it
//! failed; its account is never shown nor written. Passwords are hidden on the screen, in a copy and
//! in [Export] alike ([`acs_core::mask_passwords`]).

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use acs_core::{CloseReason, DeviceKey, WireEntry, WireKind, XmppEvent, mask_passwords};
use eframe::egui::{self, RichText, Ui};
use worker_ui::widgets::{Choice, segmented};

use crate::commands::cr_result;
use crate::i18n::{t, tf};
use crate::text;

/// Width of the list beside the raw text.
const LIST_W: f32 = 520.0;

/// What the panel keeps between frames.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Every device's messages, or only the selected one's.
    pub all: bool,
    /// The chosen entry, by its sequence number.
    pub chosen: Option<u64>,
}

/// What the user asked in this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Clear,
    Export,
}

/// What the panel drew (for the tests).
#[derive(Default)]
pub struct Drawn {
    pub rows: Vec<String>,
    pub export: Option<egui::Rect>,
}

/// The local time of day with milliseconds.
pub fn clock(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(at).format("%H:%M:%S%.3f").to_string()
}

/// The local date and time with its UTC offset (in the exported file).
fn iso(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(at).format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string()
}

fn direction(e: &WireEntry) -> &'static str {
    match e.kind {
        WireKind::FromCpe | WireKind::Xmpp { .. } => t("log.from_device"),
        WireKind::ToCpe | WireKind::ConnectionRequest { .. } => t("log.to_device"),
        WireKind::Refused { .. } => t("log.refused"),
    }
}

/// What an entry is, in words: the RPC name (English, G-150), the session end, or the refusal.
pub fn summary(e: &WireEntry) -> String {
    match &e.kind {
        WireKind::Refused { status: 401, username: None } => t("log.login_asked").to_owned(),
        WireKind::Refused { status: 401, username: Some(user) } => tf("log.login_failed", &[("user", user)]),
        WireKind::Refused { status, .. } => tf("log.refused_status", &[("status", &status.to_string())]),
        WireKind::ConnectionRequest { state, .. } => {
            format!("{} \u{b7} {}", text::CONNECTION_REQUEST, cr_result(state))
        }
        WireKind::Xmpp { account, event, failed } => {
            if let (XmppEvent::SetupFailed, Some((method, state))) = (event, failed) {
                let why = crate::params_panel::state_text(state);
                return tf("log.xmpp_setup_failed", &[("user", account), ("method", method), ("why", &why)]);
            }
            let key = match event {
                XmppEvent::Connected => "log.xmpp_connected",
                XmppEvent::Disconnected => "log.xmpp_disconnected",
                XmppEvent::LoginRefused => "log.xmpp_refused",
                XmppEvent::SetupDone => "log.xmpp_setup_done",
                XmppEvent::SetupFailed => "log.xmpp_setup_failed",
                XmppEvent::SetupAlready => "log.xmpp_setup_already",
                XmppEvent::SetupSkipped => return t("log.xmpp_setup_skipped").to_owned(),
                XmppEvent::Attempt => return tf("log.xmpp_attempt", &[("addr", &e.remote.to_string())]),
                XmppEvent::ClosedBeforeLogin => {
                    let addr = e.remote.to_string();
                    return match e.close_reason() {
                        Some(CloseReason::Tls(error)) => {
                            tf("log.xmpp_closed_tls", &[("addr", &addr), ("error", &error)])
                        }
                        Some(CloseReason::TlsTimeout) => tf("log.xmpp_closed_tls_timeout", &[("addr", &addr)]),
                        Some(CloseReason::Stream(c)) => {
                            tf("log.xmpp_closed_stream", &[("addr", &addr), ("condition", &c)])
                        }
                        None => tf("log.xmpp_closed_early", &[("addr", &addr)]),
                    };
                }
            };
            tf(key, &[("user", account)])
        }
        WireKind::ToCpe if e.body.is_empty() => t("log.session_end").to_owned(),
        WireKind::FromCpe if e.body.is_empty() => t("log.empty_post").to_owned(),
        _ => e.method().map_or_else(|| t("log.not_soap").to_owned(), str::to_owned),
    }
}

/// The colour of a row: a refusal other than the normal challenge stands out; the challenge and
/// the session end are faint; the others are data, in the strong colour (COL-3).
fn row_color(ui: &Ui, e: &WireEntry) -> egui::Color32 {
    let error = ui.visuals().error_fg_color;
    let weak = ui.visuals().weak_text_color();
    match &e.kind {
        WireKind::Refused { .. } if e.is_challenge() => weak,
        WireKind::Refused { .. } => error,
        WireKind::ConnectionRequest { .. } if e.is_failed_cr() => error,
        WireKind::Xmpp {
            event: XmppEvent::LoginRefused | XmppEvent::ClosedBeforeLogin | XmppEvent::SetupFailed,
            ..
        } => error,
        WireKind::Xmpp {
            event: XmppEvent::Attempt | XmppEvent::SetupDone | XmppEvent::SetupSkipped | XmppEvent::SetupAlready,
            ..
        } => weak,
        WireKind::ToCpe if e.body.is_empty() => weak,
        _ => ui.visuals().strong_text_color(),
    }
}

/// The list rows in the body font, in four columns (time, direction, message, device) at their
/// column positions (TXT-1, U-53), the message cut with an ellipsis; the whole line is the
/// tooltip. Rows are the series' height and touch (LOG-6).
fn column_rows(ui: &mut Ui, shown: &[&WireEntry], view: &mut View, rows: &mut Vec<String>, width: f32) {
    use egui::text::{LayoutJob, TextWrapping};
    const PAD: f32 = 8.0;
    const GAP: f32 = 12.0;
    let row_h = worker_ui::table::ROW_HEIGHT;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let w = |ui: &Ui, s: &str| worker_ui::widgets::text_width(ui, s, egui::TextStyle::Body);
    let device = |e: &WireEntry| e.device.as_ref().map_or_else(|| e.remote.ip().to_string(), |k| k.serial.clone());
    let time_w = shown.iter().map(|e| w(ui, &clock(e.at))).fold(0.0, f32::max);
    let dir_w = shown.iter().map(|e| w(ui, direction(e))).fold(0.0, f32::max);
    let dev_w = shown.iter().map(|e| w(ui, &device(e))).fold(0.0, f32::max).min(160.0);
    let msg_w = (width - 2.0 * PAD - time_w - dir_w - dev_w - 3.0 * GAP).max(40.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for e in shown {
        let full = line(e);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, row_h), egui::Sense::click());
        if view.chosen == Some(e.seq) {
            worker_ui::table::paint_selected_row(ui, rect);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let color = row_color(ui, e);
        let mut x = rect.left() + PAD;
        for (text, cell_w) in
            [(clock(e.at), time_w), (direction(e).to_owned(), dir_w), (summary(e), msg_w), (device(e), dev_w)]
        {
            let mut job = LayoutJob::simple_singleline(text, font.clone(), color);
            job.wrap = TextWrapping::truncate_at_width(cell_w);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let y = rect.center().y - galley.size().y / 2.0;
            ui.painter().galley(egui::pos2(x, y), galley, color);
            x += cell_w + GAP;
        }
        if resp.on_hover_text(&full).clicked() {
            view.chosen = Some(e.seq);
        }
        rows.push(full);
    }
}

/// One list line.
pub fn line(e: &WireEntry) -> String {
    let device = e.device.as_ref().map_or_else(|| e.remote.ip().to_string(), |k| k.serial.clone());
    format!("{}  {}  {}  {}", clock(e.at), direction(e), summary(e), device)
}

pub fn show(
    ui: &mut Ui,
    entries: &[WireEntry],
    selected: Option<&DeviceKey>,
    view: &mut View,
) -> (Option<Action>, Drawn) {
    let mut action = None;
    let mut drawn = Drawn::default();
    let shown: Vec<&WireEntry> =
        entries.iter().filter(|e| view.all || (selected.is_some() && e.device.as_ref() == selected)).collect();
    ui.horizontal(|ui| {
        // The log's name and count beside its bar, in the normal colour (COL-3).
        ui.label(t("log.title"));
        let choices = [Choice::new(false, t("log.selected_device")), Choice::new(true, t("log.all"))];
        segmented(ui, "log_filter", &mut view.all, &choices);
        ui.separator();
        let r = ui
            .add_enabled(
                !entries.is_empty(),
                egui::Button::new(worker_ui::widgets::button_text(ui, t("log.btn_export"))),
            )
            .on_hover_text(t("log.export_tip"))
            .on_disabled_hover_text(t("log.empty_tip"));
        if r.clicked() {
            action = Some(Action::Export);
        }
        drawn.export = Some(r.rect);
        let r = ui
            .add_enabled(
                !entries.is_empty(),
                egui::Button::new(worker_ui::widgets::button_text(ui, t("log.btn_clear"))),
            )
            .on_hover_text(t("log.clear_tip"))
            .on_disabled_hover_text(t("log.empty_tip"));
        if r.clicked() {
            action = Some(Action::Clear);
            view.chosen = None;
        }
        ui.label(tf("log.count", &[("count", &shown.len().to_string())]));
    });
    ui.separator();
    // Beside the raw text at least half the width stays for it.
    let list_w = LIST_W.min((ui.available_width() * 0.5).floor());
    let chosen = view.chosen.and_then(|seq| shown.iter().find(|e| e.seq == seq).copied());
    ui.horizontal_top(|ui| {
        egui::ScrollArea::vertical()
            .id_salt("log_list")
            .max_width(list_w)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                // The scroll area takes the row layout of the panel: the list is a column.
                ui.set_width(list_w);
                ui.vertical(|ui| {
                    // One line per message: a long one (a failed Connection Request with the OS's
                    // words) is cut, and its whole text is the tooltip; the right side shows it too.
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    if shown.is_empty() {
                        ui.label(RichText::new(t("log.none")).weak());
                    }
                    column_rows(ui, &shown, view, &mut drawn.rows, list_w);
                });
            });
        ui.separator();
        egui::ScrollArea::both().id_salt("log_body").auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical(|ui| match chosen {
                None => {
                    ui.label(RichText::new(t("log.choose")).weak());
                }
                Some(WireEntry { kind: WireKind::ConnectionRequest { url, state }, at, .. }) => {
                    // When, where to, how it went; no account.
                    ui.label(RichText::new(iso(*at)).monospace());
                    if let Some(url) = url {
                        ui.label(RichText::new(url).monospace());
                    }
                    let result = format!("{} \u{b7} {}", text::CONNECTION_REQUEST, cr_result(state));
                    let rich = RichText::new(result);
                    ui.label(if failed(state) { rich.color(ui.visuals().error_fg_color) } else { rich });
                }
                Some(e @ WireEntry { kind: WireKind::Xmpp { event, .. }, .. }) => {
                    // When and what; the account name only (no password ever reaches the log).
                    ui.label(RichText::new(iso(e.at)).monospace());
                    let rich = RichText::new(summary(e));
                    let refused = matches!(
                        event,
                        XmppEvent::LoginRefused | XmppEvent::ClosedBeforeLogin | XmppEvent::SetupFailed
                    );
                    ui.label(if refused { rich.color(ui.visuals().error_fg_color) } else { rich });
                }
                Some(e) if matches!(e.kind, WireKind::Refused { .. }) => {
                    let key = if e.is_challenge() { "log.login_asked_text" } else { "log.refused_text" };
                    ui.label(tf(key, &[("addr", &e.remote.to_string())]));
                }
                Some(e) => {
                    // Read-only, but selectable and copyable; passwords hidden on the screen and in a
                    // copy too, as in an export.
                    let shown = shown_body(e);
                    let mut body = shown.as_str();
                    ui.add(
                        egui::TextEdit::multiline(&mut body)
                            .code_editor()
                            .desired_width(f32::INFINITY)
                            .text_color(ui.visuals().strong_text_color()),
                    );
                }
            });
        });
    });
    (action, drawn)
}

/// The body as the screen shows it (and a copy takes it): passwords hidden, as in an export.
pub fn shown_body(e: &WireEntry) -> String {
    mask_passwords(&e.body)
}

fn failed(state: &acs_core::CrState) -> bool {
    matches!(state, acs_core::CrState::Failed(_))
}

/// Where an entry went or came from: the remote address, or a Connection Request's URL.
fn peer(e: &WireEntry) -> String {
    match &e.kind {
        WireKind::ConnectionRequest { url: Some(url), .. } => url.clone(),
        WireKind::ConnectionRequest { url: None, .. } => "-".into(),
        _ => e.remote.to_string(),
    }
}

/// Writes `entries` to a new file in `dir`, password values hidden; returns its path.
pub fn export(dir: &Path, entries: &[WireEntry], now: SystemTime) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stamp = chrono::DateTime::<chrono::Local>::from(now).format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("soap-{stamp}.txt"));
    let mut text = String::new();
    text.push_str(&format!("# {}\n# {}\n\n", t("log.file_title"), t("log.file_masked")));
    for e in entries {
        let device = e
            .device
            .as_ref()
            .map_or_else(String::new, |k| format!(" \u{b7} {}-{}-{}", k.oui, k.product_class, k.serial));
        text.push_str(&format!(
            "=== {} \u{b7} {} \u{b7} {}{device} \u{b7} {}\n",
            iso(e.at),
            direction(e),
            peer(e),
            summary(e)
        ));
        if !e.body.is_empty() {
            text.push_str(&mask_passwords(&e.body));
            text.push('\n');
        }
        text.push('\n');
    }
    std::fs::write(&path, text)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The XMPP set-up writes a password the user never typed: the raw view and a copy hide it.
    #[test]
    fn the_raw_view_hides_a_password() {
        let spv = "<cwmp:SetParameterValues><ParameterList><ParameterValueStruct><Name>Device.XMPP.Connection.1.Password</Name><Value xsi:type=\"xsd:string\">8e7f178f174bdee918b18ddd</Value></ParameterValueStruct></ParameterList></cwmp:SetParameterValues>";
        let e = WireEntry {
            seq: 1,
            at: SystemTime::UNIX_EPOCH,
            remote: "127.0.0.1:1".parse().unwrap(),
            device: None,
            kind: WireKind::ToCpe,
            body: spv.into(),
        };
        let shown = shown_body(&e);
        assert!(!shown.contains("8e7f178f174bdee918b18ddd"), "{shown}");
        assert!(shown.contains(acs_core::MASK), "{shown}");
    }
    use crate::i18n::{Lang, test_lang};

    fn entry(seq: u64, kind: WireKind, body: &str) -> WireEntry {
        WireEntry {
            seq,
            at: SystemTime::now(),
            remote: "127.0.0.1:5000".parse().unwrap(),
            device: None,
            kind,
            body: body.into(),
        }
    }

    #[test]
    fn refusals_and_session_ends_in_words() {
        let _lang = test_lang(Lang::En);
        assert_eq!(summary(&entry(1, WireKind::Refused { status: 401, username: None }, "")), "Login requested");
        assert_eq!(
            summary(&entry(2, WireKind::Refused { status: 401, username: Some("cpe2".into()) }, "")),
            "Login failed (username cpe2)"
        );
        assert_eq!(summary(&entry(3, WireKind::Refused { status: 503, username: None }, "")), "Refused with HTTP 503");
        assert_eq!(summary(&entry(4, WireKind::ToCpe, "")), "Session end (204)");
        assert_eq!(summary(&entry(5, WireKind::FromCpe, "<Envelope><Body><cwmp:Inform/>")), "Inform");
    }

    #[test]
    fn the_exported_file_hides_passwords_and_says_so() {
        let _lang = test_lang(Lang::En);
        let dir = std::env::temp_dir().join(format!("acsworker-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let spv = "<Envelope><Body><cwmp:SetParameterValues><ParameterList><ParameterValueStruct>\
                   <Name>Device.WiFi.AccessPoint.1.Security.KeyPassphrase</Name><Value>s3cret</Value>\
                   </ParameterValueStruct></ParameterList></cwmp:SetParameterValues></Body></Envelope>";
        let entries = [entry(1, WireKind::ToCpe, spv), entry(2, WireKind::Refused { status: 401, username: None }, "")];
        let path = export(&dir, &entries, SystemTime::now()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("s3cret"), "{text}");
        assert!(text.contains("<Value>********</Value>"));
        assert!(text.starts_with("# ACSWorker SOAP log\n# Password values are hidden."), "{text}");
        assert!(text.contains("SetParameterValues") && text.contains("Login requested"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_connection_request_is_a_line_with_its_url_and_result() {
        use acs_core::{CrFailure, CrState};
        let _lang = test_lang(Lang::En);
        let url = "http://127.0.0.1:1/cr".to_owned();
        let failed = entry(
            1,
            WireKind::ConnectionRequest { url: Some(url.clone()), state: CrState::Failed(CrFailure::Timeout) },
            "",
        );
        let ok = entry(2, WireKind::ConnectionRequest { url: Some(url.clone()), state: CrState::Accepted }, "");
        assert_eq!(summary(&failed), "Connection Request \u{b7} no answer within 5 s");
        assert_eq!(summary(&ok), "Connection Request \u{b7} accepted, the device opens a session");
        assert!(failed.is_failed_cr() && !ok.is_failed_cr());
        assert!(line(&failed).contains("ACS \u{2192} Device"), "{}", line(&failed));
        let dir = std::env::temp_dir().join(format!("acsworker-crlog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = export(&dir, &[failed], SystemTime::now()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("{url} \u{b7} Connection Request \u{b7} no answer within 5 s")), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
