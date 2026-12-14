//! The ACS settings window (G-147). One window in groups, each under a subheading (no rules
//! between them, CK-26): Listening (protocol, bind address G-111, port), the test CA (only while
//! HTTPS or XMPP over TLS needs it), the device login (G-148), the Connection Request account (the
//! ACS calling the device, the other way round), the file server's folder (Download), XMPP, and
//! the Advanced fold (CK-2) with the ports and XMPP fields whose defaults are enough. Decided by
//! the team lead on 2026-12-12, on the owner's approved direction.
//!
//! The fields are text while they are edited; [Save] is blocked, with the first problem as its
//! tooltip, until every field is right. A field shows its error only once it was touched, so the
//! window opens without red. The passwords stay in memory only.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use acs_core::{AcsConfig, Auth};
use eframe::egui::{self, Context, RichText};
use worker_ui::dialog::{Answer, Dialog, DialogButtons};
use worker_ui::fold::Fold;
use worker_ui::icons::{ICON_SMALL, Icon, icon_text};
use worker_ui::path::{PathText, path_line};
use worker_ui::theme::ThemeColor;
use worker_ui::widgets::{Choice, FormGrid, segmented, text_input};

use crate::i18n::t;
use crate::text;

/// Width of the window's content (as SockWorker's new-session window): the group notes fit
/// on one line.
const WIDTH: f32 = 560.0;

/// The fields as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub bind: String,
    pub port: String,
    pub auth: Auth,
    pub username: String,
    pub password: String,
    pub cr_username: String,
    pub cr_password: String,
    pub file_port: String,
    /// Empty: no file server.
    pub files_dir: String,
    pub https: bool,
    pub xmpp: bool,
    pub xmpp_port: String,
    pub xmpp_domain: String,
    pub xmpp_password: String,
    pub xmpp_tls: bool,
    /// Where the test CA is (set by the app), for the hint.
    pub tls_dir: Option<PathBuf>,
    /// Set in the frame [Regenerate CA] was pressed; the app asks, then clears it.
    pub regenerate_ca: bool,
    /// This PC's IPv4 addresses, read when the window opened: the bind address can be picked
    /// from them (G-80).
    pub interfaces: Vec<acs_core::Interface>,
    /// The fields the user has changed or left: only these show their error.
    pub touched: BTreeSet<Field>,
    /// True until the window's first frame: the Advanced fold then opens if it holds a value
    /// other than the default or an error.
    pub first_frame: bool,
    /// The test CA was made (or found) for this window, so that it can go on a device before the
    /// ACS first starts; `Some(false)` when that failed.
    pub ca_ready: Option<bool>,
    /// The ports in use when the window opened: a field that is off and not a number keeps
    /// these when saved, instead of turning into the default (N-V4).
    pub kept_file_port: u16,
    pub kept_xmpp_port: u16,
}

/// The fields that can be wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Bind,
    Port,
    Username,
    Password,
    FilePort,
    FilesDir,
    XmppPort,
    XmppDomain,
}

/// The dictionary key of each field's problem, `None` when it is right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Problems {
    pub bind: Option<&'static str>,
    pub port: Option<&'static str>,
    pub username: Option<&'static str>,
    pub password: Option<&'static str>,
    pub file_port: Option<&'static str>,
    pub files_dir: Option<&'static str>,
    pub xmpp_port: Option<&'static str>,
    pub xmpp_domain: Option<&'static str>,
    pub xmpp_password: Option<&'static str>,
}

impl Problems {
    /// The first problem in the order of the fields.
    pub fn first(&self) -> Option<&'static str> {
        self.bind
            .or(self.port)
            .or(self.username)
            .or(self.password)
            .or(self.files_dir)
            .or(self.file_port)
            .or(self.xmpp_port)
            .or(self.xmpp_domain)
            .or(self.xmpp_password)
    }

    /// The problem of `field`.
    pub fn of(&self, field: Field) -> Option<&'static str> {
        match field {
            Field::Bind => self.bind,
            Field::Port => self.port,
            Field::Username => self.username,
            Field::Password => self.password,
            Field::FilePort => self.file_port,
            Field::FilesDir => self.files_dir,
            Field::XmppPort => self.xmpp_port,
            Field::XmppDomain => self.xmpp_domain,
        }
    }
}

impl Form {
    pub fn from_config(c: &AcsConfig) -> Self {
        Form {
            bind: c.bind.to_string(),
            port: c.port.to_string(),
            auth: c.auth,
            username: c.username.clone(),
            password: c.password.clone(),
            cr_username: c.cr_username.clone(),
            cr_password: c.cr_password.clone(),
            file_port: c.file_port.to_string(),
            files_dir: c.files_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
            https: c.https,
            xmpp: c.xmpp,
            xmpp_port: c.xmpp_port.to_string(),
            xmpp_domain: c.xmpp_domain.clone(),
            xmpp_password: c.xmpp_password.clone(),
            xmpp_tls: c.xmpp_tls,
            tls_dir: c.tls_dir.clone(),
            regenerate_ca: false,
            interfaces: Vec::new(),
            touched: BTreeSet::new(),
            first_frame: true,
            ca_ready: None,
            kept_file_port: c.file_port,
            kept_xmpp_port: c.xmpp_port,
        }
    }

    fn files_dir(&self) -> Option<PathBuf> {
        let d = self.files_dir.trim();
        (!d.is_empty()).then(|| PathBuf::from(d))
    }

    pub fn problems(&self) -> Problems {
        let login = self.auth != Auth::None;
        Problems {
            // IPv4 only: the device URLs and the interface list are IPv4 (N-V1).
            bind: self.bind.trim().parse::<Ipv4Addr>().is_err().then_some("acsset.err_bind"),
            port: match self.port.trim().parse::<u16>() {
                Ok(p) if p > 0 => None,
                _ => Some("acsset.err_port"),
            },
            username: if !login {
                None
            } else if self.username.is_empty() {
                Some("acsset.err_username")
            } else if self.username.contains(':') {
                Some("acsset.err_username_colon")
            } else {
                None
            },
            password: (login && self.password.is_empty()).then_some("acsset.err_password"),
            file_port: match (self.files_dir(), self.file_port.trim().parse::<u16>()) {
                (None, _) => None,
                (Some(_), Ok(p)) if p > 0 && self.port.trim().parse::<u16>().ok() != Some(p) => None,
                (Some(_), _) => Some("acsset.err_file_port"),
            },
            files_dir: self.files_dir().filter(|d| !d.is_dir()).map(|_| "acsset.err_files_dir"),
            xmpp_port: match self.xmpp_port.trim().parse::<u16>() {
                _ if !self.xmpp => None,
                Ok(p)
                    if p > 0
                        && self.port.trim().parse::<u16>().ok() != Some(p)
                        && (self.files_dir().is_none() || self.file_port.trim().parse::<u16>().ok() != Some(p)) =>
                {
                    None
                }
                _ => Some("acsset.err_xmpp_port"),
            },
            xmpp_domain: (self.xmpp && !acs_core::is_domain(self.xmpp_domain.trim()))
                .then_some("acsset.err_xmpp_domain"),
            // Optional: only for a device set up by hand.
            xmpp_password: None,
        }
    }

    /// The problems the window shows: those of the touched fields.
    pub fn shown_problems(&self) -> Problems {
        let all = self.problems();
        let keep = |f: Field| all.of(f).filter(|_| self.touched.contains(&f));
        // A port that clashes with the ACS port shows once either was touched.
        let port_clash =
            |f: Field| all.of(f).filter(|_| self.touched.contains(&f) || self.touched.contains(&Field::Port));
        Problems {
            bind: keep(Field::Bind),
            port: keep(Field::Port),
            username: keep(Field::Username),
            password: keep(Field::Password),
            file_port: port_clash(Field::FilePort),
            files_dir: keep(Field::FilesDir),
            xmpp_port: port_clash(Field::XmppPort),
            xmpp_domain: keep(Field::XmppDomain),
            xmpp_password: None,
        }
    }

    /// Whether the Advanced fold should open: a value other than the default, or a problem.
    pub fn advanced_needed(&self) -> bool {
        let p = self.problems();
        let d = AcsConfig::default();
        self.file_port.trim() != d.file_port.to_string()
            || self.xmpp_port.trim() != d.xmpp_port.to_string()
            || self.xmpp_domain.trim() != d.xmpp_domain
            || !self.xmpp_password.is_empty()
            || p.file_port.is_some()
            || p.xmpp_port.is_some()
            || p.xmpp_domain.is_some()
    }

    /// The test CA group shows while HTTPS or XMPP over TLS uses the CA.
    pub fn ca_needed(&self) -> bool {
        self.https || (self.xmpp && self.xmpp_tls)
    }

    /// The settings when every field is right.
    pub fn to_config(&self) -> Option<AcsConfig> {
        if self.problems().first().is_some() {
            return None;
        }
        Some(AcsConfig {
            bind: std::net::IpAddr::V4(self.bind.trim().parse().ok()?),
            port: self.port.trim().parse().ok()?,
            auth: self.auth,
            username: self.username.clone(),
            password: self.password.clone(),
            cr_username: self.cr_username.clone(),
            cr_password: self.cr_password.clone(),
            file_port: self.file_port.trim().parse().ok().filter(|p| *p > 0).unwrap_or(self.kept_file_port),
            files_dir: self.files_dir(),
            https: self.https,
            tls_dir: self.tls_dir.clone(),
            xmpp: self.xmpp,
            xmpp_port: self.xmpp_port.trim().parse().ok().filter(|p| *p > 0).unwrap_or(self.kept_xmpp_port),
            xmpp_domain: self.xmpp_domain.trim().to_owned(),
            xmpp_password: self.xmpp_password.clone(),
            xmpp_tls: self.xmpp_tls,
        })
    }
}

/// The bind addresses to pick from: every address, loopback, then each interface's address with
/// its name (G-80, as the device URLs show them). Value and label.
pub fn bind_choices(interfaces: &[acs_core::Interface]) -> Vec<(String, String)> {
    let mut out = vec![
        ("0.0.0.0".to_owned(), crate::i18n::tf("acsset.bind_all", &[("addr", "0.0.0.0")])),
        ("127.0.0.1".to_owned(), crate::i18n::tf("acsset.bind_loopback", &[("addr", "127.0.0.1")])),
    ];
    for i in interfaces {
        out.push((i.addr.to_string(), format!("{}  ({})", i.addr, i.name)));
    }
    out
}

/// The settings window on a wide app window (WIN-1, U-54): two columns, 880 wide outside the
/// card, 40 between the columns. Below [`TWO_COLUMNS_MIN_WINDOW`] it is one column of [`WIDTH`].
const TWO_COLUMNS_WIDTH: f32 = 840.0;
const COLUMN_GUTTER: f32 = 40.0;
/// The least app window width for two columns.
const TWO_COLUMNS_MIN_WINDOW: f32 = 1000.0;
/// The space between two sections of the form, whatever the row gap.
const SECTION_GAP: f32 = 18.0;

/// The groups of the settings window, in today's order: one column, or two columns broken once
/// (listening, CA, device login left; Connection Request, file server, XMPP and Advanced right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Listen,
    Ca,
    Login,
    Cr,
    Files,
    Xmpp,
    AdvancedFiles,
    AdvancedXmpp,
}

/// A one-line password field with the error border when `error` (as `text_input`).
fn password_input(ui: &mut egui::Ui, value: &mut String, error: bool) -> egui::Response {
    let edit = egui::TextEdit::singleline(value).password(true).desired_width(ui.available_width());
    ui.add(worker_ui::widgets::text_edit(ui, edit, error))
}

/// The room above a section's heading: [`SECTION_GAP`] with the row gap.
fn section_gap(ui: &egui::Ui) -> f32 {
    SECTION_GAP - ui.spacing().item_spacing.y
}

/// A group's subheading (TXT-3: Semibold, the strong colour, the body size), with the one gap
/// above it.
fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(section_gap(ui));
    heading_first(ui, text);
}

/// A group's subheading without the gap above it (the first group of a column).
fn heading_first(ui: &mut egui::Ui, text: &str) {
    let font = worker_ui::fonts::semibold(ui.ctx(), worker_ui::theme::TEXT_BODY);
    ui.add(egui::Label::new(RichText::new(text).font(font).strong()).wrap());
}

/// A hint under the input column (WorkerUI 0.3.3 weak text, 4.5:1 in both themes).
fn hint(grid: &FormGrid, ui: &mut egui::Ui, text: &str) {
    grid.hint(ui, text);
}

/// A group's line in the normal text colour, across the whole content (what the group is for).
/// Only a field's own error and hint start at the input column (FRM-1).
fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).small()).wrap());
}

/// A group's warning across the content (COL-1 warning colour): only for a risky choice (CK-9).
fn warning(ui: &mut egui::Ui, text: &str) {
    let warn = ThemeColor::new(worker_ui::theme::WARN_TEXT_LIGHT, worker_ui::theme::WARN_TEXT_DARK)
        .get(ui.visuals().dark_mode);
    ui.add(egui::Label::new(RichText::new(text).small().color(warn)).wrap());
}

/// What the bind address means for a device, when it needs saying: loopback reaches this PC only
/// (N-F2); an address that is not this PC's does not start (N-F3, not blocked: the list may be
/// stale). Every address, or an address of this PC, needs nothing.
pub fn bind_note(bind: &str, interfaces: &[acs_core::Interface]) -> Option<&'static str> {
    let addr: Ipv4Addr = bind.parse().ok()?;
    if addr.is_loopback() {
        Some("acsset.bind_loopback_note")
    } else if addr.is_unspecified() || interfaces.is_empty() || interfaces.iter().any(|i| i.addr == addr) {
        None
    } else {
        Some("acsset.bind_absent_note")
    }
}

/// A login value with a space at either end: kept as typed (a device may really have one), but
/// said, since a pasted space makes the login fail without a clue (N-V2).
fn has_outer_space(v: &str) -> bool {
    !v.is_empty() && v.trim() != v
}

/// The line that says which login value has a space at an end, when one has (N-V2).
fn spaces_key(user: &str, password: &str) -> Option<&'static str> {
    match (has_outer_space(user), has_outer_space(password)) {
        (true, true) => Some("acsset.spaces_both"),
        (true, false) => Some("acsset.spaces_user"),
        (false, true) => Some("acsset.spaces_password"),
        (false, false) => None,
    }
}

/// Marks `field` touched once the user changed it or left it.
fn touch(form_touched: &mut BTreeSet<Field>, field: Field, r: &egui::Response) {
    if r.changed() || r.lost_focus() {
        form_touched.insert(field);
    }
}

/// Shows the window while `open`. `current`: the settings in use; `running`: the ACS is on, so
/// that saving changed settings restarts it ([Save and restart]). Returns the new settings in the
/// frame the primary button was pressed.
pub fn show(ctx: &Context, open: &mut bool, form: &mut Form, current: &AcsConfig, running: bool) -> Option<AcsConfig> {
    let problems = form.problems();
    let shown = form.shown_problems();
    let blocked = problems.first().map(t);
    let xmpp_changed = running && (form.xmpp != current.xmpp || form.xmpp_tls != current.xmpp_tls);
    let restarts =
        running && form.to_config().is_some_and(|c| AcsConfig { tls_dir: current.tls_dir.clone(), ..c } != *current);
    let (primary, tip) = if restarts {
        // A changed XMPP setting reaches devices set up before at their next Inform (N-F9).
        let tip = if xmpp_changed { "acsset.save_restart_xmpp_tip" } else { "acsset.save_restart_tip" };
        (t("acsset.btn_save_restart"), Some(t(tip)))
    } else {
        (t("acsset.btn_save"), None)
    };
    let buttons = DialogButtons::new(primary, t("common.btn_cancel"))
        .blocked(blocked)
        .tooltip(tip)
        .note(Some(t("acsset.passwords_note")));
    let first_frame = std::mem::take(&mut form.first_frame);
    let advanced_open = first_frame.then(|| form.advanced_needed());
    // The CA, made the first time its group shows, so that it can go on a device first.
    if form.ca_needed() && form.ca_ready.is_none() {
        form.ca_ready = Some(form.tls_dir.as_ref().is_some_and(|d| acs_core::ensure_ca(d).is_ok()));
    }
    // Two columns on a wide app window (WIN-1), else one.
    let two_columns = ctx.content_rect().width() >= TWO_COLUMNS_MIN_WINDOW;
    let width = if two_columns { TWO_COLUMNS_WIDTH } else { WIDTH };
    let dialog = Dialog::new("acs_settings", t("acsset.title"), width);
    let resp = dialog.show(ctx, open, &buttons, |ui| {
        // The groups are drawn by one closure, in one column or (on a wide app window) in two.
        let grid_for = |ui: &egui::Ui, labels: &[&str], width: f32| {
            let label_w = FormGrid::label_width_for(ui, labels);
            FormGrid::new(label_w, (width - label_w - ui.spacing().item_spacing.x).floor())
        };
        let all_labels = [
            t("acsset.protocol"),
            t("acsset.bind"),
            t("acsset.port"),
            t("acsset.method"),
            t("acsset.username"),
            t("acsset.password"),
            t("acsset.folder"),
            t("acsset.file_port"),
            t("acsset.xmpp_port"),
            t("acsset.xmpp_domain"),
            t("acsset.xmpp_password"),
        ];
        let advanced_problem =
            problems.file_port.is_some() || problems.xmpp_port.is_some() || problems.xmpp_domain.is_some();
        let mut group = |ui: &mut egui::Ui, grid: &FormGrid, g: Group, first: bool| {
            let error = |ui: &mut egui::Ui, key: Option<&'static str>| {
                if let Some(k) = key {
                    grid.error(ui, t(k));
                }
            };
            let head = |ui: &mut egui::Ui, text: &str| {
                if first {
                    heading_first(ui, text);
                } else {
                    heading(ui, text);
                }
            };
            match g {
                Group::Listen => {
                    head(ui, t("acsset.group_listen"));
                    // A condition says itself in the group's line, so the window keeps its height
                    // (decided 2026-12-12): no address of this PC, then loopback.
                    let listen = match bind_note(form.bind.trim(), &form.interfaces) {
                        Some("acsset.bind_absent_note") => {
                            crate::i18n::tf("acsset.bind_absent_note", &[("addr", form.bind.trim())])
                        }
                        Some(key) => t(key).to_owned(),
                        None => t("acsset.listen_dir").to_owned(),
                    };
                    note(ui, &listen);
                    grid.row(ui, t("acsset.protocol"), Some(t("acsset.protocol_tip")), None, |ui| {
                        let choices = [Choice::new(false, text::HTTP), Choice::new(true, text::HTTPS)];
                        segmented(ui, "acs_protocol", &mut form.https, &choices);
                    });
                    let choices = bind_choices(&form.interfaces);
                    let list_w = grid.input_width;
                    let bind = grid.row(ui, t("acsset.bind"), Some(t("acsset.bind_tip")), None, |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // The list only: the field keeps the address as typed or picked. The
                            // button has no text, so its tooltip names it, for the screen reader too
                            // (BTN-5). The list opens under the input column, inside the window
                            // (FRM-5).
                            let tip = t("acsset.bind_pick");
                            let pick = ui.add(egui::Button::new(icon_text(Icon::ChevronDown, ICON_SMALL)));
                            pick.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tip));
                            let pick = pick.on_hover_text(tip);
                            egui::Popup::menu(&pick)
                                .align(egui::RectAlign::BOTTOM_END)
                                .align_alternatives(&[egui::RectAlign::TOP_END])
                                .width(list_w)
                                .show(|ui| {
                                    for (value, label) in &choices {
                                        let on = form.bind.trim() == value;
                                        if ui.selectable_label(on, label).clicked() {
                                            form.bind = value.clone();
                                            form.touched.insert(Field::Bind);
                                        }
                                    }
                                });
                            text_input(ui, &mut form.bind, "0.0.0.0", shown.bind.is_some())
                        })
                        .inner
                    });
                    touch(&mut form.touched, Field::Bind, &bind.inner);
                    error(ui, shown.bind);
                    let port = grid.row(ui, t("acsset.port"), None, None, |ui| {
                        text_input(ui, &mut form.port, "7547", shown.port.is_some())
                    });
                    touch(&mut form.touched, Field::Port, &port.inner);
                    error(ui, shown.port);
                }
                // The test CA, in one place for HTTPS and XMPP over TLS.
                Group::Ca => {
                    if !form.ca_needed() {
                        return;
                    }
                    head(ui, t("acsset.group_ca"));
                    note(ui, t("acsset.ca_hint"));
                    let ready = form.ca_ready == Some(true);
                    let ca = form.tls_dir.as_ref().map(|d| d.join(acs_core::CA_FILE));
                    grid.below(ui, |ui| match ca.as_ref().filter(|_| ready) {
                        // U-41 (TST-2): one line when it fits, else broken only after a folder
                        // separator; it can be copied.
                        Some(p) => {
                            path_line(ui, &p.display().to_string(), PathText::Secondary);
                        }
                        None => {
                            ui.add(egui::Label::new(RichText::new(t("acsset.ca_not_yet")).small()).wrap());
                        }
                    });
                    let dir = form.tls_dir.clone();
                    grid.below(ui, |ui| {
                        ui.horizontal(|ui| {
                            let open_dir = ui.add_enabled(
                                ready,
                                egui::Button::new(worker_ui::widgets::button_text(ui, t("acsset.btn_open_tls"))),
                            );
                            if open_dir.clicked()
                                && let Some(dir) = dir.as_ref()
                            {
                                let _ = worker_ui::about::open_file(dir);
                            }
                            let regen = ui
                                .add_enabled(
                                    ready,
                                    egui::Button::new(worker_ui::widgets::button_text(
                                        ui,
                                        t("acsset.btn_regenerate_ca"),
                                    )),
                                )
                                .on_hover_text(t("acsset.regenerate_ca_tip"));
                            if regen.clicked() {
                                form.regenerate_ca = true;
                            }
                        });
                    });
                }
                // The device login (device to ACS).
                Group::Login => {
                    head(ui, t("acsset.group_login"));
                    note(ui, spaces_key(&form.username, &form.password).map_or(t("acsset.login_dir"), t));
                    grid.row(ui, t("acsset.method"), None, None, |ui| {
                        let choices = [
                            Choice::new(Auth::None, t("acsset.login_none")),
                            Choice::new(Auth::Basic, text::BASIC),
                            Choice::new(Auth::Digest, text::DIGEST),
                        ];
                        segmented(ui, "acs_login", &mut form.auth, &choices);
                    });
                    let login = form.auth != Auth::None;
                    ui.add_enabled_ui(login, |ui| {
                        let r = grid.row(ui, t("acsset.username"), None, None, |ui| {
                            text_input(ui, &mut form.username, "", shown.username.is_some())
                        });
                        touch(&mut form.touched, Field::Username, &r.inner);
                        error(ui, shown.username);
                        let r = grid.row(ui, t("acsset.password"), None, None, |ui| {
                            password_input(ui, &mut form.password, shown.password.is_some())
                        });
                        touch(&mut form.touched, Field::Password, &r.inner);
                        error(ui, shown.password);
                    });
                }
                // The Connection Request account (ACS to device).
                Group::Cr => {
                    head(ui, text::CONNECTION_REQUEST);
                    note(ui, spaces_key(&form.cr_username, &form.cr_password).map_or(t("acsset.cr_dir"), t));
                    grid.row(ui, t("acsset.username"), None, None, |ui| {
                        text_input(ui, &mut form.cr_username, "", false)
                    });
                    grid.row(ui, t("acsset.password"), None, None, |ui| {
                        password_input(ui, &mut form.cr_password, false)
                    });
                }
                // The file server's folder (its port is under Advanced).
                Group::Files => {
                    head(ui, t("acsset.group_files"));
                    if let Some(dir) = crate::folder_pick::take() {
                        form.files_dir = dir.display().to_string();
                        form.touched.insert(Field::FilesDir);
                    }
                    let folder = grid.row(ui, t("acsset.folder"), Some(t("acsset.files_dir_tip")), None, |ui| {
                        if !crate::folder_pick::available() {
                            return text_input(ui, &mut form.files_dir, "", shown.files_dir.is_some());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let browse = ui.add_enabled(
                                !crate::folder_pick::is_open(),
                                egui::Button::new(worker_ui::widgets::button_text(ui, t("acsset.btn_browse"))),
                            );
                            if browse.clicked() {
                                crate::folder_pick::open(ui.ctx(), t("acsset.files_dir").to_string(), form.files_dir());
                            }
                            text_input(ui, &mut form.files_dir, "", shown.files_dir.is_some())
                        })
                        .inner
                    });
                    // The whole path under the mouse, as the field is narrow (N-D5).
                    let path = form.files_dir.trim();
                    let folder_field = if path.is_empty() { folder.inner } else { folder.inner.on_hover_text(path) };
                    touch(&mut form.touched, Field::FilesDir, &folder_field);
                    error(ui, shown.files_dir);
                }
                Group::Xmpp => {
                    head(ui, text::XMPP);
                    grid.below(ui, |ui| {
                        worker_ui::widgets::checkbox(ui, &mut form.xmpp, t("acsset.xmpp_on"))
                            .on_hover_text(t("acsset.xmpp_tip"));
                    });
                    // Under its check box, on the inputs' line (FRM-1, CK-29).
                    grid.below(ui, |ui| note(ui, t("acsset.xmpp_note")));
                    ui.add_enabled_ui(form.xmpp, |ui| {
                        grid.below(ui, |ui| {
                            worker_ui::widgets::checkbox(ui, &mut form.xmpp_tls, t("acsset.xmpp_tls"))
                                .on_hover_text(t("acsset.xmpp_tls_tip"));
                        });
                    });
                    if form.xmpp && !form.xmpp_tls {
                        grid.below(ui, |ui| warning(ui, t("acsset.xmpp_tls_off")));
                    }
                }
                // Advanced, the file server's part.
                Group::AdvancedFiles => {
                    ui.add_enabled_ui(form.files_dir().is_some(), |ui| {
                        let r = grid.row(ui, t("acsset.file_port"), None, None, |ui| {
                            text_input(ui, &mut form.file_port, "7548", shown.file_port.is_some())
                        });
                        touch(&mut form.touched, Field::FilePort, &r.inner);
                        error(ui, shown.file_port);
                    });
                }
                // Advanced, the XMPP part.
                Group::AdvancedXmpp => {
                    ui.add_enabled_ui(form.xmpp, |ui| {
                        let r = grid.row(ui, t("acsset.xmpp_port"), None, None, |ui| {
                            text_input(ui, &mut form.xmpp_port, "5222", shown.xmpp_port.is_some())
                        });
                        touch(&mut form.touched, Field::XmppPort, &r.inner);
                        error(ui, shown.xmpp_port);
                        let r = grid.row(ui, t("acsset.xmpp_domain"), Some(t("acsset.xmpp_domain_tip")), None, |ui| {
                            text_input(
                                ui,
                                &mut form.xmpp_domain,
                                acs_core::DEFAULT_XMPP_DOMAIN,
                                shown.xmpp_domain.is_some(),
                            )
                        });
                        touch(&mut form.touched, Field::XmppDomain, &r.inner);
                        error(ui, shown.xmpp_domain);
                        grid.row(ui, t("acsset.xmpp_password"), None, None, |ui| {
                            password_input(ui, &mut form.xmpp_password, false)
                        });
                        hint(grid, ui, t("acsset.xmpp_password_hint"));
                    });
                }
            }
        };
        // Advanced: what the defaults are enough for (CK-2). Dimmed as their options are (U-15).
        // Open while it holds a problem (e.g. the ACS port typed equal to the XMPP port): the red
        // line must be in view, not only in [Save]'s tooltip.
        let fold = Fold::new(t("acsset.advanced"))
            .id_salt("acs_advanced")
            .open(advanced_open.or(advanced_problem.then_some(true)));
        let mut fold = Some(fold);
        if two_columns {
            // Today's order broken once (WIN-1): listening, CA, device login left; Connection
            // Request, file server, XMPP and Advanced right. Each column is one grid; the right
            // column's own labels are short, so the folder field keeps 220 and more next to its
            // button, and Advanced has its own label column inside the fold.
            worker_ui::widgets::two_columns(ui, width, COLUMN_GUTTER, |ui, side, column| match side {
                worker_ui::widgets::Side::Left => {
                    let left = grid_for(
                        ui,
                        &[
                            t("acsset.protocol"),
                            t("acsset.bind"),
                            t("acsset.port"),
                            t("acsset.method"),
                            t("acsset.username"),
                            t("acsset.password"),
                        ],
                        column,
                    );
                    for (i, g) in [Group::Listen, Group::Ca, Group::Login].into_iter().enumerate() {
                        group(ui, &left, g, i == 0);
                    }
                }
                worker_ui::widgets::Side::Right => {
                    let right = grid_for(ui, &[t("acsset.username"), t("acsset.password"), t("acsset.folder")], column);
                    let advanced = grid_for(
                        ui,
                        &[
                            t("acsset.file_port"),
                            t("acsset.xmpp_port"),
                            t("acsset.xmpp_domain"),
                            t("acsset.xmpp_password"),
                        ],
                        column,
                    );
                    for (i, g) in [Group::Cr, Group::Files, Group::Xmpp].into_iter().enumerate() {
                        group(ui, &right, g, i == 0);
                    }
                    ui.add_space(section_gap(ui));
                    if let Some(fold) = fold.take() {
                        fold.show_unindented(ui, |ui| {
                            group(ui, &advanced, Group::AdvancedFiles, false);
                            group(ui, &advanced, Group::AdvancedXmpp, false);
                        });
                    }
                }
            });
        } else {
            let grid = grid_for(ui, &all_labels, width);
            for (i, g) in
                [Group::Listen, Group::Ca, Group::Login, Group::Cr, Group::Files, Group::Xmpp].into_iter().enumerate()
            {
                group(ui, &grid, g, i == 0);
            }
            ui.add_space(section_gap(ui));
            if let Some(fold) = fold.take() {
                fold.show_unindented(ui, |ui| {
                    group(ui, &grid, Group::AdvancedFiles, false);
                    group(ui, &grid, Group::AdvancedXmpp, false);
                });
            }
        }
    })?;
    if resp.answer == Some(Answer::Primary) { form.to_config() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(auth: Auth, user: &str, pass: &str) -> Form {
        Form { auth, username: user.into(), password: pass.into(), ..Form::from_config(&AcsConfig::default()) }
    }

    #[test]
    fn every_field_is_checked_and_login_fields_only_with_login() {
        assert_eq!(form(Auth::None, "", "").problems(), Problems::default());
        let p = form(Auth::Digest, "", "").problems();
        assert_eq!((p.username, p.password), (Some("acsset.err_username"), Some("acsset.err_password")));
        assert_eq!(form(Auth::Basic, "a:b", "x").problems().first(), Some("acsset.err_username_colon"));
        let bad = Form { bind: "1.2.3".into(), port: "0".into(), ..form(Auth::None, "", "") };
        assert_eq!((bad.problems().bind, bad.problems().port), (Some("acsset.err_bind"), Some("acsset.err_port")));
        assert_eq!(
            Form { port: "70000".into(), ..form(Auth::None, "", "") }.problems().first(),
            Some("acsset.err_port")
        );
    }

    /// N-V1: the bind address is IPv4 only.
    #[test]
    fn the_bind_address_is_ipv4_only() {
        for v6 in ["::", "::1", "fe80::1"] {
            assert_eq!(Form { bind: v6.into(), ..form(Auth::None, "", "") }.problems().bind, Some("acsset.err_bind"));
        }
        assert_eq!(Form { bind: " 192.0.2.1 ".into(), ..form(Auth::None, "", "") }.problems().bind, None);
    }

    /// K1: the window opens without red; a field shows its error once touched. [Save] is blocked
    /// all along.
    #[test]
    fn errors_show_only_on_touched_fields() {
        let mut f = form(Auth::Digest, "", "");
        assert_eq!(f.shown_problems(), Problems::default());
        assert_eq!(f.problems().first(), Some("acsset.err_username"));
        f.touched.insert(Field::Password);
        assert_eq!(f.shown_problems(), Problems { password: Some("acsset.err_password"), ..Problems::default() });
    }

    /// Mocked interfaces (documentation addresses), never the OS's.
    #[test]
    fn the_bind_address_can_be_picked_from_this_pcs_addresses() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let ifaces = [
            acs_core::Interface { name: "Ethernet".into(), addr: "192.0.2.10".parse().unwrap() },
            acs_core::Interface { name: "Wi-Fi".into(), addr: "198.51.100.7".parse().unwrap() },
        ];
        let choices = bind_choices(&ifaces);
        let labels: Vec<&str> = choices.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            labels,
            ["0.0.0.0 (all addresses)", "127.0.0.1 (this PC only)", "192.0.2.10  (Ethernet)", "198.51.100.7  (Wi-Fi)"]
        );
        // Every value is a bind address the form takes.
        for (value, _) in &choices {
            assert_eq!(Form { bind: value.clone(), ..form(Auth::None, "", "") }.problems().bind, None, "{value}");
        }
    }

    #[test]
    fn xmpp_fields_are_checked_only_when_xmpp_is_on() {
        let off = Form { xmpp_port: "0".into(), xmpp_domain: "a b".into(), ..form(Auth::None, "", "") };
        assert_eq!(off.problems(), Problems::default());
        let on = Form { xmpp: true, ..off };
        let p = on.problems();
        assert_eq!(
            (p.xmpp_port, p.xmpp_domain, p.xmpp_password),
            (Some("acsset.err_xmpp_port"), Some("acsset.err_xmpp_domain"), None)
        );
        let right =
            Form { xmpp_port: "5223".into(), xmpp_domain: " lab.test ".into(), xmpp_password: "x".into(), ..on };
        let c = right.to_config().unwrap();
        assert_eq!(
            (c.xmpp, c.xmpp_port, c.xmpp_domain.as_str(), c.xmpp_password.as_str()),
            (true, 5223, "lab.test", "x")
        );
        // Not the ACS port.
        assert_eq!(Form { xmpp_port: right.port.clone(), ..right }.problems().first(), Some("acsset.err_xmpp_port"));
    }

    /// N-F2, N-F3: what the bind address means, mocked interfaces.
    #[test]
    fn the_bind_address_is_explained_when_it_needs_it() {
        let ifaces = [acs_core::Interface { name: "Ethernet".into(), addr: "192.0.2.10".parse().unwrap() }];
        assert_eq!(bind_note("127.0.0.1", &ifaces), Some("acsset.bind_loopback_note"));
        assert_eq!(bind_note("0.0.0.0", &ifaces), None);
        assert_eq!(bind_note("192.0.2.10", &ifaces), None);
        assert_eq!(bind_note("192.0.2.99", &ifaces), Some("acsset.bind_absent_note"));
        assert_eq!(bind_note("192.0.2.99", &[]), None, "the list unknown: no claim");
        assert_eq!(bind_note("not an address", &ifaces), None, "its error says it");
    }

    /// N-V2: a space at either end of a login value is said, not removed.
    #[test]
    fn spaces_around_a_login_value_are_said() {
        assert!(has_outer_space(" cpe") && has_outer_space("pw "));
        assert!(!has_outer_space("c p e") && !has_outer_space(""));
    }

    /// N-V4: a field that is off and not a number keeps the port in use, not the default.
    #[test]
    fn an_off_field_keeps_its_port() {
        let c = AcsConfig { file_port: 8000, xmpp_port: 5300, auth: Auth::None, ..AcsConfig::default() };
        let f = Form { file_port: "abc".into(), xmpp_port: "x".into(), ..Form::from_config(&c) };
        let saved = f.to_config().unwrap();
        assert_eq!((saved.file_port, saved.xmpp_port), (8000, 5300));
    }

    /// N3 (ASD1): an Advanced port that clashes with a changed ACS port shows its error.
    #[test]
    fn a_port_clash_shows_when_the_acs_port_was_touched() {
        let mut f = Form { xmpp: true, port: "5222".into(), ..form(Auth::None, "", "") };
        assert_eq!(f.shown_problems().xmpp_port, None);
        f.touched.insert(Field::Port);
        assert_eq!(f.shown_problems().xmpp_port, Some("acsset.err_xmpp_port"));
    }

    /// N2 (ASD1): an off field with port 0 keeps the port in use too.
    #[test]
    fn an_off_field_with_port_0_keeps_its_port() {
        let c = AcsConfig { file_port: 8000, auth: Auth::None, ..AcsConfig::default() };
        let f = Form { file_port: "0".into(), ..Form::from_config(&c) };
        assert_eq!(f.to_config().unwrap().file_port, 8000);
    }

    /// CK-2: Advanced opens by itself only when it holds something to see.
    #[test]
    fn advanced_opens_for_a_changed_value_or_a_problem() {
        let f = form(Auth::None, "", "");
        assert!(!f.advanced_needed());
        assert!(Form { xmpp_port: "5223".into(), ..f.clone() }.advanced_needed());
        assert!(Form { xmpp_password: "x".into(), ..f.clone() }.advanced_needed());
        assert!(Form { xmpp: true, xmpp_domain: "a b".into(), ..f.clone() }.advanced_needed());
    }

    /// The CA group shows for HTTPS, or XMPP over TLS; not for XMPP without TLS.
    #[test]
    fn the_ca_group_shows_when_the_ca_is_used() {
        let f = form(Auth::None, "", "");
        assert!(!f.ca_needed());
        assert!(Form { https: true, ..f.clone() }.ca_needed());
        assert!(Form { xmpp: true, xmpp_tls: true, ..f.clone() }.ca_needed());
        assert!(!Form { xmpp: true, xmpp_tls: false, ..f }.ca_needed());
    }

    /// A11Y: the hints (WorkerUI 0.3.3 weak text) reach 4.5:1 on the window in both themes
    /// (WCAG 1.4.3).
    #[test]
    fn hints_reach_4_5_to_1() {
        fn lum(c: egui::Color32) -> f64 {
            let ch = |v: u8| {
                let s = f64::from(v) / 255.0;
                if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        }
        for dark in [false, true] {
            let ctx = Context::default();
            crate::theme::apply(&ctx);
            ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            let bg = ctx.global_style().visuals.window_fill();
            let (a, b) = (lum(ctx.global_style().visuals.weak_text_color()), lum(bg));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 4.5, "dark {dark}: {ratio:.2}");
        }
    }

    #[test]
    fn a_right_form_gives_the_settings_back() {
        let c = AcsConfig {
            port: 7600,
            auth: Auth::Basic,
            username: "cpe".into(),
            password: "pw".into(),
            ..AcsConfig::default()
        };
        let mut f = Form::from_config(&c);
        assert_eq!(f.to_config(), Some(c));
        f.port = " 7601 ".into();
        assert_eq!(f.to_config().map(|c| c.port), Some(7601));
        f.password.clear();
        assert_eq!(f.to_config(), None);
    }
}

#[cfg(test)]
mod measure {
    use super::*;

    /// The app window's default size (main.rs): two columns (WIN-1).
    const SCREEN: egui::Vec2 = egui::vec2(crate::WINDOW_SIZE[0], crate::WINDOW_SIZE[1]);

    /// The tallest the settings window may be: the room a dialog has in the default window
    /// (850 - 2 x DIALOG_SCREEN_MARGIN = 818) less 16 for fonts that set taller lines.
    const LIMIT: f32 = SCREEN.y - 2.0 * worker_ui::dialog::DIALOG_SCREEN_MARGIN - 16.0;

    /// The settings window in `screen_h`: opened as `first`, then (if given) changed to `then`
    /// as a user does with the window open. Its height and whether its body scrolled at the end.
    fn run(screen_h: f32, first: &Form, then: Option<&Form>) -> (f32, bool) {
        let ctx = Context::default();
        worker_ui::fonts::install(&ctx, None);
        crate::theme::apply(&ctx);
        ctx.set_theme(egui::Theme::Light);
        let mut f = first.clone();
        let mut out = (0.0, false);
        let mut open = true;
        for i in 0..14 {
            if i == 6
                && let Some(t) = then
            {
                f = Form { first_frame: false, ..t.clone() };
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN.x, screen_h))),
                ..Default::default()
            };
            let mut o = ctx.run_ui(input, |ui| {
                let _ = show(ui.ctx(), &mut open, &mut f, &AcsConfig::default(), false);
            });
            o.textures_delta.clear();
            let id = Dialog::new("acs_settings", "", WIDTH).id();
            if let Some(r) = ctx.memory(|m| m.area_rect(id)) {
                out = (r.height(), ctx.data(|d| d.get_temp::<bool>(id.with("scrolled"))).unwrap_or(false));
            }
        }
        out
    }

    /// The height `target` wants (in an app window tall enough for anything, so never cut), and
    /// whether it scrolls in the default window when the window was opened in the first-run state
    /// and then changed to `target` (the window then stays where it opened while it fits).
    fn height(target: &mut Form) -> (f32, bool) {
        let (wanted, _) = run(2000.0, target, None);
        let first = Form { tls_dir: target.tls_dir.clone(), ..Form::from_config(&AcsConfig::default()) };
        let (_, scrolled) = run(SCREEN.y, &first, Some(target));
        (wanted, scrolled)
    }

    /// WIN-1 (decided 2026-12-12): with Advanced folded, every state fits the default app window
    /// without an inner scroll, in both languages; Advanced opened may scroll.
    #[test]
    fn fits_the_default_window_with_advanced_folded() {
        let _lang = crate::i18n::test_lang(crate::i18n::Lang::Ko);
        // Every state is measured first, so that a failure shows the whole table (for another
        // OS's fonts, run with --nocapture).
        let mut table = Vec::new();
        for lang in [crate::i18n::Lang::Ko, crate::i18n::Lang::En] {
            crate::i18n::set_lang(lang);
            let base = || Form {
                tls_dir: Some(std::env::temp_dir().join(format!("acs-measure-tls-{}", std::process::id()))),
                ..Form::from_config(&AcsConfig::default())
            };
            for (name, mut f) in [
                ("first", base()),
                ("https", Form { https: true, ..base() }),
                ("xmpp", Form { xmpp: true, ..base() }),
                ("both", Form { https: true, xmpp: true, ..base() }),
                ("both, TLS off", Form { https: true, xmpp: true, xmpp_tls: false, ..base() }),
                (
                    "TLS off, loopback, spaces",
                    Form {
                        https: true,
                        xmpp: true,
                        xmpp_tls: false,
                        bind: "127.0.0.1".into(),
                        username: " a".into(),
                        password: "b ".into(),
                        cr_password: " c".into(),
                        ..base()
                    },
                ),
                (
                    "TLS off, not this PC",
                    Form {
                        https: true,
                        xmpp: true,
                        xmpp_tls: false,
                        bind: "192.0.2.99".into(),
                        interfaces: vec![acs_core::Interface {
                            name: "Ethernet".into(),
                            addr: "192.0.2.1".parse().unwrap(),
                        }],
                        ..base()
                    },
                ),
            ] {
                let (h, scrolled) = height(&mut f);
                table.push(format!("{lang:?} {name}: {h}{}", if scrolled { " (scrolls)" } else { "" }));
                // No inner scroll at the default window on any OS, with room to spare for other
                // fonts (decided 2026-12-12): 16 below the dialog's real limit.
                let ok = !scrolled && h <= LIMIT;
                if !ok {
                    table.push("  ^ over the limit".to_owned());
                }
            }
        }
        let report = table.join("\n");
        println!("{report}");
        assert!(!report.contains("over the limit"), "{report}");
    }
}
