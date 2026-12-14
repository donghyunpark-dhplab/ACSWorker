//! The device commands above the parameter tree (A6): [Connection Request] calls the device now;
//! [Restart] (Reboot), [Factory reset] and [Download file] wait for the device's next session like
//! every other request. Factory reset and Download change the device a lot, so the app asks first
//! (the caller's confirmation window).

use std::time::SystemTime;

use acs_core::{CrFailure, CrState};
use eframe::egui::{self, Rect, RichText, Ui};

use crate::i18n::{duration, t, tf};
use crate::text;

/// What the user pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    ConnectionRequest,
    Restart,
    FactoryReset,
    Download,
}

/// Where the buttons are (for the tests).
#[derive(Default)]
pub struct Drawn {
    pub cr: Option<Rect>,
    pub restart: Option<Rect>,
    pub reset: Option<Rect>,
    pub download: Option<Rect>,
    pub cr_text: Option<String>,
}

/// The last Connection Request in words, with how long ago it was sent.
pub fn cr_text(state: &CrState, at: SystemTime, now: SystemTime) -> String {
    let ago = duration(now.duration_since(at).unwrap_or_default().as_secs());
    format!("{} \u{b7} {} \u{b7} {}", text::CONNECTION_REQUEST, cr_result(state), tf("devices.ago", &[("time", &ago)]))
}

/// How a Connection Request went, in words (G-161); also the SOAP log's line for it.
pub fn cr_result(state: &CrState) -> String {
    match state {
        CrState::Sending => t("cmd.cr_sending").to_owned(),
        CrState::Accepted => t("cmd.cr_accepted").to_owned(),
        CrState::Failed(f) => match f {
            CrFailure::NoUrl => t("cmd.cr_no_url").to_owned(),
            CrFailure::InvalidUrl(u) => tf("cmd.cr_invalid_url", &[("url", u)]),
            CrFailure::Connect(detail) => tf("cmd.cr_connect", &[("detail", detail)]),
            CrFailure::Timeout => t("cmd.cr_timeout").to_owned(),
            CrFailure::Unauthorized => t("cmd.cr_unauthorized").to_owned(),
            CrFailure::Status(code) => tf("cmd.cr_status", &[("code", &code.to_string())]),
            CrFailure::XmppGone => t("cmd.cr_xmpp_gone").to_owned(),
            CrFailure::Stopped => t("cmd.cr_stopped").to_owned(),
            CrFailure::Other(detail) => tf("cmd.cr_other", &[("detail", detail)]),
        },
    }
}

/// The row. `acs_on`: the ACS runs (Connection Request needs it); `files_on`: its file server
/// runs (Download needs it).
pub fn show(ui: &mut Ui, acs_on: bool, files_on: bool, cr: Option<&(SystemTime, CrState)>) -> (Option<Command>, Drawn) {
    let mut pressed = None;
    let mut drawn = Drawn::default();
    ui.horizontal(|ui| {
        let r = ui
            .add_enabled(acs_on, egui::Button::new(worker_ui::widgets::button_text(ui, text::CONNECTION_REQUEST)))
            .on_hover_text(t("cmd.cr_tip"))
            .on_disabled_hover_text(t("cmd.acs_off_tip"));
        if r.clicked() {
            pressed = Some(Command::ConnectionRequest);
        }
        drawn.cr = Some(r.rect);
        ui.separator();
        let r = worker_ui::widgets::button(ui, t("cmd.btn_restart")).on_hover_text(t("cmd.restart_tip"));
        if r.clicked() {
            pressed = Some(Command::Restart);
        }
        drawn.restart = Some(r.rect);
        let r = worker_ui::widgets::button(ui, t("cmd.btn_factory_reset")).on_hover_text(t("cmd.factory_reset_tip"));
        if r.clicked() {
            pressed = Some(Command::FactoryReset);
        }
        drawn.reset = Some(r.rect);
        let r = ui
            .add_enabled(files_on, egui::Button::new(worker_ui::widgets::button_text(ui, t("cmd.btn_download"))))
            .on_hover_text(t("cmd.download_tip"))
            .on_disabled_hover_text(t("cmd.files_off_tip"));
        if r.clicked() {
            pressed = Some(Command::Download);
        }
        drawn.download = Some(r.rect);
        if let Some((at, state)) = cr {
            let line = cr_text(state, *at, SystemTime::now());
            let mut text = RichText::new(&line).small();
            if matches!(state, CrState::Failed(_)) {
                text = text.color(ui.visuals().error_fg_color);
            }
            ui.add(egui::Label::new(text).truncate());
            drawn.cr_text = Some(line);
        }
    });
    (pressed, drawn)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::i18n::{Lang, test_lang};

    #[test]
    fn connection_request_results_in_words() {
        let _lang = test_lang(Lang::En);
        let at = SystemTime::UNIX_EPOCH;
        let now = at + Duration::from_secs(3);
        assert_eq!(
            cr_text(&CrState::Failed(CrFailure::Timeout), at, now),
            "Connection Request \u{b7} no answer within 5 s \u{b7} 3 s ago"
        );
        assert_eq!(
            cr_text(&CrState::Accepted, at, now),
            "Connection Request \u{b7} accepted, the device opens a session \u{b7} 3 s ago"
        );
    }
}
