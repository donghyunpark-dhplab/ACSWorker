//! The main window: the toolbar (ACS start or stop, ACS settings, clear the device list;
//! language and About at the right), the device list, the parameter tree of the selected device,
//! and the status line.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use acs_core::{Acs, AcsConfig, Auth, DeviceKey, Devices, Request, StartError};
use eframe::egui::{self, Context, Ui};
use worker_ui::dialog::{Answer, ConfirmFocus, ConfirmTexts, confirm_with_focus};
use worker_ui::status_bar::{status_bar, status_line};
use worker_ui::toggle_button::{ToggleButton, toggle_button};
use worker_ui::toolbar::{Block, toolbar};
use worker_ui::widgets::{Choice, StateColor, primary_button, segmented};

use crate::commands::{self, Command};
use crate::download_dialog::{self, FILE_TYPES};
use crate::i18n::{self, Lang, count, t, tf};
use crate::log_panel;
use crate::params_panel::{self, Action, View};
use crate::settings::{AcsSettings, Settings};
use crate::settings_dialog::{self, Form};
use crate::{about, device_table, text, value_dialog};

/// The folder of the test CA in the config folder (HTTPS).
const TLS_DIR: &str = "tls";
/// The SOAP log panel's least and first height.
const LOG_MIN_H: f32 = 140.0;
const LOG_DEFAULT_H: f32 = 300.0;

/// The folder of exported SOAP logs in the config folder.
const LOGS_DIR: &str = "logs";

/// The requests asked about first: they cannot be undone on the device ([Cancel] has the focus).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Delete(String),
    FactoryReset,
    Download(Request),
}

/// A failure shown in the status line in place of the state, until the next action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Start(StartError),
    /// A restart after new settings failed: the settings are saved and the ACS is off (N-F5).
    RestartFailed(StartError),
    /// The settings file could not be read at start: the defaults are in use, the file is kept
    /// beside as `settings.json.bad` (N-V3).
    SettingsUnreadable(String),
    Save(String),
    RegenerateCa(String),
    ExportFailed(String),
    /// Not a failure: the path of the exported SOAP log (green dot).
    Exported(PathBuf),
}

pub struct App {
    config_dir: PathBuf,
    settings: Settings,
    /// The last write of the settings failed: the same settings are written again on [Save].
    unsaved: bool,
    /// The ACS settings in use, with the password typed in this run.
    config: AcsConfig,
    devices: Devices,
    acs: Option<Acs>,
    notice: Option<Notice>,
    /// The settings window's fields while it is open.
    form: Option<Form>,
    /// The device whose parameters show.
    selected: Option<DeviceKey>,
    /// The tree's open objects and selection, per device.
    views: HashMap<DeviceKey, View>,
    /// The set-value window while it is open.
    value_form: Option<(DeviceKey, value_dialog::Form)>,
    /// The Download window while it is open.
    download_form: Option<(DeviceKey, download_dialog::Form)>,
    /// The question before a request that changes the device a lot, while it is open.
    ask: Option<(DeviceKey, Ask)>,
    /// The question before regenerating the test CA, while it is open.
    regen_ask: bool,
    /// The SOAP log panel is open, and its filter and choice.
    log_open: bool,
    log_view: log_panel::View,
    #[cfg(test)]
    pub(crate) last: FrameInfo,
}

/// What the last frame drew, for the tests.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct FrameInfo {
    pub lang_cells: Vec<egui::Rect>,
    pub about_button: Option<egui::Rect>,
    pub start_button: Option<egui::Rect>,
    pub settings_button: Option<egui::Rect>,
    pub status: String,
    pub table: Option<device_table::Drawn>,
    pub params: Option<params_panel::Drawn>,
    pub commands: Option<commands::Drawn>,
    pub confirm_primary: Option<egui::Rect>,
    pub log_toggle: Option<egui::Rect>,
    pub log: Option<log_panel::Drawn>,
}

impl App {
    /// The app with the settings of `config_dir`. `ctx` is repainted when a device sends an Inform.
    pub fn new(ctx: &Context, config_dir: PathBuf) -> Self {
        let (settings, unreadable) = Settings::load_checked(&config_dir);
        // ACSWORKER_LANG (a demo or capture run) wins over the saved choice.
        if let Some(lang) = settings.lang.filter(|_| std::env::var_os(i18n::LANG_ENV).is_none()) {
            i18n::set_lang(lang.into());
        }
        let config = AcsConfig { tls_dir: Some(config_dir.join(TLS_DIR)), ..settings.acs.to_config() };
        let repaint = ctx.clone();
        let devices = Devices::new(std::sync::Arc::new(move || repaint.request_repaint()));
        App {
            config_dir,
            settings,
            unsaved: false,
            config,
            devices,
            acs: None,
            notice: unreadable.map(Notice::SettingsUnreadable),
            form: None,
            selected: None,
            views: HashMap::new(),
            value_form: None,
            download_form: None,
            ask: None,
            regen_ask: false,
            log_open: false,
            log_view: log_panel::View::default(),
            #[cfg(test)]
            last: FrameInfo::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn devices(&self) -> &Devices {
        &self.devices
    }

    #[cfg(test)]
    pub(crate) fn listening(&self) -> Option<std::net::SocketAddr> {
        self.acs.as_ref().map(Acs::local_addr)
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.config_dir) {
            self.notice = Some(Notice::Save(e.to_string()));
        }
    }

    fn start(&mut self) {
        self.notice = match Acs::start(&self.config, self.devices.clone()) {
            Ok(acs) => {
                self.acs = Some(acs);
                None
            }
            Err(e) => Some(Notice::Start(e)),
        };
    }

    fn stop(&mut self) {
        if let Some(acs) = self.acs.take() {
            acs.stop();
        }
        self.notice = None;
    }

    /// New settings from the settings window: kept, written (without the password) and, when the
    /// ACS is on, applied by a restart.
    fn apply_settings(&mut self, config: AcsConfig) {
        let running = self.acs.is_some();
        let config = AcsConfig { tls_dir: Some(self.config_dir.join(TLS_DIR)), ..config };
        // Nothing changed: no write, no restart (open sessions go on). After a failed write the
        // same settings are written again.
        let changed = config != self.config;
        if !changed && !self.unsaved {
            return;
        }
        self.config = config;
        self.settings.acs = AcsSettings::from_config(&self.config);
        self.notice = None;
        if running && changed {
            self.stop();
            self.start();
            if let Some(Notice::Start(e)) = self.notice.take() {
                self.notice = Some(Notice::RestartFailed(e));
            }
        }
        // After the restart, so that a failed write is not hidden by the restart's own notice (C5).
        let saved = self.settings.save(&self.config_dir);
        self.unsaved = saved.is_err();
        if let Err(e) = saved {
            self.notice = match self.notice.take() {
                None => Some(Notice::Save(e.to_string())),
                // Not "settings saved": the start failure alone, the write failure in the log.
                Some(Notice::RestartFailed(start)) => {
                    log::warn!("settings not saved: {e}");
                    Some(Notice::Start(start))
                }
                other => {
                    log::warn!("settings not saved: {e}");
                    other
                }
            };
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // While a card (dialog, question, about) is open, the whole window behind it is disabled,
        // toolbar and status bar included (SRF-2): its primary button fades. Each panel disables
        // its own content: a root Ui disabled would draw the panel fills half transparent, and the
        // window behind the scrim far darker than SRF-2 (the scrim is the only shade).
        let card_open = about::is_open(&ctx)
            || self.form.is_some()
            || self.value_form.is_some()
            || self.download_form.is_some()
            || self.ask.is_some();
        // (The app knows its cards in this frame; worker_ui::card::block_back would follow a frame
        // late and swallow the first click after one closes.)
        let block = |ui: &mut Ui| {
            if card_open {
                ui.disable();
            }
        };
        // The toolbar and the status bar are bands (SRF-1, TBR-1, STS-1).
        egui::Panel::top("toolbar").frame(worker_ui::theme::bar_frame(&ctx)).show(ui, |ui| {
            block(ui);
            self.toolbar(ui);
        });
        egui::Panel::bottom("status_bar").frame(worker_ui::theme::bar_frame(&ctx)).show(ui, |ui| {
            block(ui);
            self.status(ui);
        });
        if self.log_open {
            // At most half the window: the device list and the tree keep room even in a small
            // window (720 x 420).
            let half = (ctx.content_rect().height() * 0.5).floor().max(LOG_MIN_H);
            egui::Panel::bottom("soap_log")
                .resizable(true)
                .default_size(LOG_DEFAULT_H.min(half))
                .size_range(LOG_MIN_H..=half)
                .show(ui, |ui| {
                    block(ui);
                    self.log(ui);
                });
        }
        let (_, devices) = self.devices.snapshot();
        // A cleared list forgets the selection.
        if self.selected.as_ref().is_some_and(|k| !devices.iter().any(|d| &d.key == k)) {
            self.selected = None;
        }
        if self.selected.is_none() && devices.len() == 1 {
            self.selected = Some(devices[0].key.clone());
        }
        let login = match self.config.auth {
            Auth::None => None,
            Auth::Basic => Some(text::BASIC),
            Auth::Digest => Some(text::DIGEST),
        }
        .map(|m| tf("window.empty_login", &[("method", m), ("user", &self.config.username)]));
        let url = self.acs.as_ref().map(|a| EmptyHint {
            urls: a.device_urls(),
            xmpp: a.xmpp_servers(),
            loopback: a.loopback_only(),
            login: login.clone(),
        });
        let failed = matches!(self.notice, Some(Notice::Start(_) | Notice::RestartFailed(_)));
        let mut open_settings = false;
        egui::CentralPanel::default().show(ui, |ui| {
            block(ui);
            if devices.is_empty() {
                if empty_list(ui, url.as_ref(), failed) {
                    open_settings = true;
                }
                return;
            }
            // At least the heading, two rows and the horizontal scroll bar (a narrow window).
            let least = worker_ui::table::HEADER_HEIGHT
                + 2.0 * worker_ui::table::ROW_HEIGHT
                + ui.spacing().scroll.allocated_width();
            let max = (ui.available_height() * 0.3).max(least);
            let xmpp: Option<Vec<bool>> = self
                .acs
                .as_ref()
                .filter(|a| a.xmpp_addr().is_some())
                .map(|_| devices.iter().map(|d| self.devices.xmpp_account(&d.key).is_some()).collect());
            let drawn =
                device_table::show(ui, &devices, xmpp.as_deref(), SystemTime::now(), self.selected.as_ref(), max);
            if let Some(i) = drawn.clicked {
                self.selected = Some(devices[i].key.clone());
            }
            #[cfg(test)]
            {
                self.last.table = Some(drawn);
            }
            // "… ago" goes on counting.
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            ui.separator();
            self.params(ui, &devices);
        });
        if open_settings {
            self.open_settings();
        }
        about::show(&ctx);
        self.settings_window(&ctx);
        self.value_window(&ctx);
        self.download_window(&ctx);
        self.question(&ctx);
        self.regen_question(&ctx);
    }

    /// The parameter tree of the selected device, and what the user asks there.
    fn params(&mut self, ui: &mut Ui, devices: &[acs_core::Device]) {
        let Some(device) = self.selected.as_ref().and_then(|k| devices.iter().find(|d| &d.key == k)) else {
            ui.label(egui::RichText::new(t("params.no_device")).weak());
            return;
        };
        let key = device.key.clone();
        let files_on = self.acs.as_ref().is_some_and(|a| a.file_addr().is_some());
        let cr = self.devices.cr_state(&key);
        let (pressed, _drawn) = commands::show(ui, self.acs.is_some(), files_on, cr.as_ref());
        #[cfg(test)]
        {
            self.last.commands = Some(_drawn);
        }
        match pressed {
            Some(Command::ConnectionRequest) => {
                if let Some(acs) = &self.acs {
                    acs.connection_request(&key);
                }
            }
            Some(Command::Restart) => {
                self.queue(&key, Request::Reboot);
            }
            Some(Command::FactoryReset) => self.ask = Some((key.clone(), Ask::FactoryReset)),
            Some(Command::Download) => {
                if let Some(dir) = &self.config.files_dir {
                    self.download_form = Some((key.clone(), download_dialog::Form::new(dir)));
                }
            }
            None => {}
        }
        ui.add_space(2.0);
        let params = self.devices.params(&key);
        let jobs = self.devices.jobs(&key);
        let view = self.views.entry(key.clone()).or_default();
        let callable = self.acs.as_ref().is_some_and(|a| a.callable(&key));
        let (actions, _drawn) = params_panel::show(ui, device, &params, &jobs, view, callable);
        #[cfg(test)]
        {
            self.last.params = Some(_drawn);
        }
        for action in actions {
            match action {
                Action::Queue(request) => {
                    self.queue(&key, request);
                }
                Action::EditValue(name) => {
                    let p = params.get(&name).cloned().unwrap_or_default();
                    let form = value_dialog::Form {
                        callable,
                        // A password is not filled in (it would show).
                        ..value_dialog::Form::new(
                            &name,
                            p.value.as_deref().filter(|_| !acs_core::is_secret(&name)),
                            p.xsd_type.as_deref(),
                        )
                    };
                    self.value_form = Some((key.clone(), form));
                }
                Action::ConfirmDelete(name) => self.ask = Some((key.clone(), Ask::Delete(name))),
            }
        }
    }

    /// Queues `request` for the device's next session. A device with a live XMPP session is woken
    /// at once (a Connection Request over XMPP reaches it wherever it is), so the request goes now
    /// instead of at its next periodic Inform; over HTTP the user presses Connection Request.
    fn queue(&self, key: &DeviceKey, request: Request) {
        match &self.acs {
            Some(acs) => acs.queue(key, request),
            None => self.devices.queue(key, request),
        };
    }

    fn value_window(&mut self, ctx: &Context) {
        let Some((key, form)) = self.value_form.as_mut() else { return };
        let mut open = true;
        let request = value_dialog::show(ctx, &mut open, form);
        if let Some(request) = request {
            let key = key.clone();
            self.queue(&key, request);
        }
        if !open {
            self.value_form = None;
        }
    }

    fn settings_window(&mut self, ctx: &Context) {
        let Some(form) = self.form.as_mut() else { return };
        let mut open = true;
        let saved = settings_dialog::show(ctx, &mut open, form, &self.config, self.acs.is_some());
        if std::mem::take(&mut form.regenerate_ca) {
            self.regen_ask = true;
        }
        if !open {
            self.form = None;
        }
        if let Some(config) = saved {
            self.apply_settings(config);
        }
    }

    /// The SOAP log panel; export goes to the `logs` folder of the config folder.
    fn log(&mut self, ui: &mut Ui) {
        let entries = self.devices.wire_log();
        let (action, _drawn) = log_panel::show(ui, &entries, self.selected.as_ref(), &mut self.log_view);
        #[cfg(test)]
        {
            self.last.log = Some(_drawn);
        }
        match action {
            Some(log_panel::Action::Clear) => self.devices.clear_wire_log(),
            Some(log_panel::Action::Export) => {
                let dir = self.config_dir.join(LOGS_DIR);
                self.notice = Some(match log_panel::export(&dir, &entries, SystemTime::now()) {
                    Ok(path) => Notice::Exported(path),
                    Err(e) => Notice::ExportFailed(e.to_string()),
                });
            }
            None => {}
        }
    }

    /// The Download window: [Next] turns the chosen file into a request and asks before queueing it.
    fn download_window(&mut self, ctx: &Context) {
        let Some((key, form)) = self.download_form.as_mut() else { return };
        let mut open = true;
        let next = download_dialog::show(ctx, &mut open, form);
        if next
            && let (Some(acs), Some((name, size)), Some(device)) =
                (self.acs.as_ref(), form.file(), self.devices.get(key))
            && let Some(url) = acs.file_url(device.remote.ip(), name)
        {
            let request = Request::Download {
                file_type: FILE_TYPES[form.file_type].to_owned(),
                file_name: name.clone(),
                url,
                size: u32::try_from(*size).unwrap_or(u32::MAX),
            };
            self.ask = Some((key.clone(), Ask::Download(request)));
        }
        if !open {
            self.download_form = None;
        }
    }

    /// Regenerating the test CA cannot be undone: ask first, [Cancel] focused. A running HTTPS ACS
    /// restarts with a certificate from the new CA.
    fn regen_question(&mut self, ctx: &Context) {
        if !self.regen_ask {
            return;
        }
        let texts = ConfirmTexts {
            title: t("acsset.regen_title"),
            text: t("acsset.regen_text"),
            primary: t("acsset.btn_regen"),
            cancel: t("common.btn_cancel"),
        };
        match confirm_with_focus(ctx, "regenerate_ca", &texts, ConfirmFocus::Cancel).answer {
            Some(Answer::Primary) => {
                self.regen_ask = false;
                let Some(dir) = self.config.tls_dir.clone() else { return };
                match acs_core::regenerate_ca(&dir) {
                    Ok(()) if self.acs.is_some() && uses_the_ca(&self.config) => {
                        self.stop();
                        self.start();
                    }
                    Ok(()) => {}
                    Err(e) => self.notice = Some(Notice::RegenerateCa(e)),
                }
            }
            Some(Answer::Cancel) => self.regen_ask = false,
            None => {}
        }
    }

    /// The question before deleting an instance, a factory reset or a Download: they change the
    /// device and cannot be undone from here, so [Cancel] has the focus.
    fn question(&mut self, ctx: &Context) {
        let Some((key, ask)) = self.ask.clone() else { return };
        let (title, text, primary, request) = match ask {
            Ask::Delete(path) => (
                t("delete.title"),
                tf("delete.text", &[("path", &path)]),
                t("delete.btn_delete"),
                Request::DeleteObject { path },
            ),
            Ask::FactoryReset => {
                (t("reset.title"), t("reset.text").to_owned(), t("reset.btn_reset"), Request::FactoryReset)
            }
            Ask::Download(request) => {
                let Request::Download { file_name, file_type, url, .. } = &request else { return };
                let text = tf("download.confirm_text", &[("file", file_name), ("type", file_type), ("url", url)]);
                (t("download.title"), text, t("download.btn_send"), request)
            }
        };
        let texts = ConfirmTexts { title, text: &text, primary, cancel: t("common.btn_cancel") };
        let shown = confirm_with_focus(ctx, "device_change", &texts, ConfirmFocus::Cancel);
        #[cfg(test)]
        {
            self.last.confirm_primary = Some(shown.primary);
        }
        match shown.answer {
            Some(Answer::Primary) => {
                self.queue(&key, request);
                self.ask = None;
            }
            Some(Answer::Cancel) => self.ask = None,
            None => {}
        }
    }

    /// Opens the settings window with this PC's addresses read now (G-80).
    fn open_settings(&mut self) {
        self.form = Some(Form { interfaces: acs_core::ipv4_interfaces(), ..Form::from_config(&self.config) });
    }

    /// Left: [Start ACS] or [Stop ACS], [ACS settings], [Clear device list]. Right: the language
    /// switch (G-32), then [About] (G-12).
    fn toolbar(&mut self, ui: &mut Ui) {
        toolbar(ui, "main", &[false, false, true, true], &[false, true], |ui, block, i| match (block, i) {
            (Block::Left, 0) => self.start_stop(ui),
            (Block::Left, 1) => {
                let resp = worker_ui::widgets::button(ui, t("acs.btn_settings")).on_hover_text(t("acs.settings_tip"));
                #[cfg(test)]
                {
                    self.last.settings_button = Some(resp.rect);
                }
                if resp.clicked() {
                    self.open_settings();
                }
            }
            (Block::Left, 2) => {
                let empty = self.devices.snapshot().1.is_empty();
                let resp = ui
                    .add_enabled(!empty, egui::Button::new(worker_ui::widgets::button_text(ui, t("acs.btn_clear"))))
                    .on_hover_text(t("acs.clear_tip"))
                    .on_disabled_hover_text(t("acs.clear_empty_tip"));
                if resp.clicked() {
                    self.devices.clear();
                }
            }
            (Block::Left, 3) => {
                let button = ToggleButton::new(self.log_open, t("log.btn_toggle"), t("log.toggle_tip"));
                let resp = toggle_button(ui, button);
                #[cfg(test)]
                {
                    self.last.log_toggle = Some(resp.rect);
                }
                if resp.clicked() {
                    self.log_open = !self.log_open;
                }
            }
            (Block::Right, 0) => self.language(ui),
            (Block::Right, 1) => {
                let resp = worker_ui::widgets::button(ui, t("window.btn_about")).on_hover_text(t("window.about_tip"));
                #[cfg(test)]
                {
                    self.last.about_button = Some(resp.rect);
                }
                if resp.clicked() {
                    about::open(ui.ctx());
                }
            }
            _ => {}
        });
    }

    /// [Start ACS] while off (blocked with the first settings problem as its tooltip, e.g. the
    /// password not typed yet in this run), [Stop ACS] while on.
    fn start_stop(&mut self, ui: &mut Ui) {
        let resp = if self.acs.is_some() {
            let r = worker_ui::widgets::button(ui, t("acs.btn_stop")).on_hover_text(t("acs.stop_tip"));
            if r.clicked() {
                self.stop();
            }
            r
        } else {
            let blocked =
                Form::from_config(&self.config).problems().first().map(|k| tf("acs.start_blocked", &[("why", t(k))]));
            let r = primary_button(ui, blocked.as_deref(), t("acs.btn_start"));
            let r = if blocked.is_none() { r.on_hover_text(t("acs.start_tip")) } else { r };
            if r.clicked() {
                self.start();
            }
            r
        };
        #[cfg(test)]
        {
            self.last.start_button = Some(resp.rect);
        }
        let _ = resp;
    }

    fn language(&mut self, ui: &mut Ui) {
        ui.label(t("window.lang")).on_hover_text(t("window.lang_tip"));
        let mut lang = i18n::current();
        let choices = [Choice::new(Lang::Ko, t("window.lang_ko")), Choice::new(Lang::En, text::LANG_EN_NAME)];
        let seg = segmented(ui, "lang", &mut lang, &choices);
        #[cfg(test)]
        {
            self.last.lang_cells = seg.cells.clone();
        }
        if seg.response.changed() {
            i18n::set_lang(lang);
            self.settings.lang = Some(lang.into());
            self.save_settings();
            ui.ctx().request_repaint();
        }
    }

    /// The state with the dot (STS-1): on, the address, the login, the device count; off, the
    /// device count; a failed start or save in place of the state, in red.
    fn status(&mut self, ui: &mut Ui) {
        let n = self.devices.snapshot().1.len();
        let (dot, parts): (StateColor, Vec<String>) = match (&self.notice, &self.acs) {
            (Some(Notice::Exported(path)), _) => {
                (StateColor::Green, vec![tf("log.exported", &[("path", &path.display().to_string())])])
            }
            // A failure while the ACS runs keeps the URL in view after it (N-F6).
            (Some(notice), acs) => {
                let mut parts = vec![notice_text(notice)];
                if let Some(acs) = acs {
                    parts.extend(self.listening_parts(acs, n));
                }
                (StateColor::Red, parts)
            }
            (None, Some(acs)) => (StateColor::Green, self.listening_parts(acs, n)),
            (None, None) => (StateColor::Gray, vec![t("status.off").to_owned(), count("status.devices", n)]),
        };
        status_bar(ui, None, |ui| status_line(ui, Some(dot), &parts));
        #[cfg(test)]
        {
            self.last.status = worker_ui::status_bar::join_status(&parts);
        }
    }

    /// The running ACS in the status line: listening, the URL, the login, the servers, the count.
    fn listening_parts(&self, acs: &Acs, n: usize) -> Vec<String> {
        {
            let login = match self.config.auth {
                Auth::None => t("status.no_login"),
                Auth::Basic => text::BASIC,
                Auth::Digest => text::DIGEST,
            };
            // The URL to set on a device (it says http or https too).
            let urls = acs.device_urls();
            let first = urls.first().map(url_line).unwrap_or_default();
            let url = match urls.len() {
                0 | 1 => first,
                n => tf("status.more_urls", &[("url", &first), ("count", &(n - 1).to_string())]),
            };
            let mut parts = vec![t("status.listening").to_owned(), url, login.to_owned()];
            if let Some(files) = acs.file_addr() {
                parts.push(tf("status.files", &[("addr", &files.to_string())]));
            }
            if let Some(xmpp) = acs.xmpp_addr() {
                let online = self.devices.xmpp_online().len().to_string();
                let key = if self.config.xmpp_tls { "status.xmpp" } else { "status.xmpp_tls_off" };
                parts.push(tf(key, &[("port", &xmpp.port().to_string()), ("count", &online)]));
            }
            parts.push(count("status.devices", n));
            parts
        }
    }
}

/// Whether a running ACS uses the test CA, so that a new CA needs a restart (C3): HTTPS, and the
/// XMPP server (its certificate, and the CA key behind the XMPP passwords, with or without TLS).
fn uses_the_ca(config: &AcsConfig) -> bool {
    config.https || config.xmpp
}

/// The name of the server a start error is about (C1: which port to change).
fn server_name(server: acs_core::Server) -> &'static str {
    match server {
        acs_core::Server::Acs => crate::text::ACS,
        acs_core::Server::Files => t("error.server_files"),
        acs_core::Server::Xmpp => t("error.server_xmpp"),
    }
}

fn notice_text(notice: &Notice) -> String {
    match notice {
        Notice::Start(e) => start_text(e),
        Notice::RestartFailed(e) => format!("{} \u{b7} {}", start_text(e), t("error.restart_saved_off")),
        Notice::SettingsUnreadable(detail) => tf("error.settings_unreadable", &[("detail", detail)]),
        Notice::Save(detail) => tf("error.save_settings", &[("detail", detail)]),
        Notice::RegenerateCa(detail) => tf("error.regenerate_ca", &[("detail", detail)]),
        Notice::ExportFailed(detail) => tf("log.export_failed", &[("detail", detail)]),
        Notice::Exported(path) => tf("log.exported", &[("path", &path.display().to_string())]),
    }
}

/// Why the ACS did not start, with what to do where there is something.
fn start_text(e: &StartError) -> String {
    match e {
        StartError::Config(_) => t("error.config").to_owned(),
        StartError::AddrInUse(s, a) => tf("error.in_use", &[("addr", &a.to_string()), ("server", server_name(*s))]),
        StartError::PermissionDenied(s, a) => {
            tf("error.permission", &[("addr", &a.to_string()), ("server", server_name(*s))])
        }
        StartError::AddrNotAvailable(_, a) => tf("error.not_available", &[("addr", &a.to_string())]),
        StartError::Other(_, a, detail) => tf("error.other", &[("addr", &a.to_string()), ("detail", detail)]),
        StartError::Tls(detail) => tf("error.tls", &[("detail", detail)]),
    }
}

/// The device list while no device has connected: what to do next depends on whether the ACS is on.
/// `acs`: while it runs, the URL to set on a device and whether it listens on loopback only.
/// A URL to set on a device, with its interface's name when known.
type DeviceUrl = (String, Option<String>);

/// A device URL with its interface's name (G-80) when known: `http://192.0.2.1:7547/  (Ethernet)`.
fn url_line((url, name): &DeviceUrl) -> String {
    match name {
        Some(name) => format!("{url}  ({name})"),
        None => url.clone(),
    }
}

/// The empty list: what to do. With the ACS on, the URL(s) to set on a device, one selectable line
/// each (on 0.0.0.0 one per interface: a desk PC often has the device on one network and the
/// outside on another).
/// What the empty list tells while the ACS runs.
struct EmptyHint {
    urls: Vec<DeviceUrl>,
    /// The XMPP server addresses (`host:port`), when it runs.
    xmpp: Vec<DeviceUrl>,
    /// It listens on loopback only.
    loopback: bool,
    /// The device login to set on a device (method and username), when there is one (N-F7).
    login: Option<String>,
}

/// The empty list. `failed`: the last start failed (the status line says why). Returns true when
/// [ACS settings] was pressed (N-F4).
fn empty_list(ui: &mut Ui, acs: Option<&EmptyHint>, failed: bool) -> bool {
    let mut open_settings = false;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.3).floor());
        // The empty list's large line is strong; the small lines under it are hints (COL-3).
        ui.label(egui::RichText::new(t("window.empty")).heading().strong());
        ui.add_space(6.0);
        match acs {
            None if failed => {
                ui.label(egui::RichText::new(t("window.empty_failed")).weak());
                ui.add_space(6.0);
                if worker_ui::widgets::button(ui, t("acs.btn_settings")).clicked() {
                    open_settings = true;
                }
            }
            None => {
                ui.label(egui::RichText::new(t("devices.empty_hint_off")).weak());
            }
            Some(EmptyHint { urls, xmpp, loopback, login }) => {
                let hint = if urls.len() > 1 { "window.empty_hint_urls" } else { "window.empty_hint_url" };
                ui.label(egui::RichText::new(t(hint)).weak());
                ui.add_space(4.0);
                for url in urls {
                    ui.add(egui::Label::new(egui::RichText::new(url_line(url)).monospace().strong()).selectable(true));
                }
                if !xmpp.is_empty() {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(t("window.empty_hint_xmpp")).weak());
                    ui.add_space(4.0);
                    for server in xmpp {
                        let line = url_line(server);
                        ui.add(egui::Label::new(egui::RichText::new(line).monospace().strong()).selectable(true));
                    }
                }
                if let Some(login) = login {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(login).weak());
                }
                // A first listen on this PC's network makes Windows ask about the firewall; a
                // device then reaches the ACS only if it was allowed for that network's profile.
                if cfg!(windows) && !*loopback {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(t("window.empty_firewall")).weak());
                }
                if *loopback {
                    ui.add_space(6.0);
                    let warn = worker_ui::theme::ThemeColor::new(
                        worker_ui::theme::WARN_TEXT_LIGHT,
                        worker_ui::theme::WARN_TEXT_DARK,
                    )
                    .get(ui.visuals().dark_mode);
                    ui.label(egui::RichText::new(t("window.loopback_warning")).color(warn));
                }
            }
        }
    });
    open_settings
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
        // The keyboard focus ring, over everything (FRM-2).
        worker_ui::focus::paint_ring(ui.ctx());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop();
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
