//! The parameter tree of the selected device (A5): read every name and value, set a value, add or
//! delete an object instance. What is asked waits for the device's next session; the list of
//! requests under the tree says where each one is.
//!
//! Tree words: an object's name ends in `.`; a table is a writable object whose instances are
//! numbered (`Device.WiFi.SSID.` holds `Device.WiFi.SSID.1.`).

use std::collections::BTreeSet;

use acs_core::{Answer, Device, Failure, Job, JobState, Param, Params, Request};
use eframe::egui::{self, Align, FontFamily, FontId, Rect, RichText, TextStyle, Ui, pos2};
use worker_ui::fold::fold_icon;
use worker_ui::fonts::ICON_FAMILY;
use worker_ui::icons::IconGlyph;
use worker_ui::table::{Column, ColumnHeadings, Columns, paint_selected_row, shown_value_width};
use worker_ui::value::fit_value;

use crate::i18n::{count, t, tf};

/// Room at the left of the first column and the right of the last.
const PAD: f32 = 8.0;
/// Indent of one tree level.
const INDENT: f32 = 16.0;
/// The widest the value column gets before a value is cut ("…", whole on hover).
const VALUE_MAX: f32 = 360.0;
/// Requests shown under the tree, newest last.
const JOBS_SHOWN: usize = 6;

/// What the panel keeps between frames for one device.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// Objects whose children show. The root is open unless closed.
    pub closed_root: bool,
    pub open: BTreeSet<String>,
    pub selected: Option<String>,
}

/// What the user asked in this frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Queue(Request),
    /// Open the value window for this parameter.
    EditValue(String),
    /// Ask before deleting this instance.
    ConfirmDelete(String),
}

/// What the panel drew, in screen coordinates (for the tests).
#[derive(Default)]
pub struct Drawn {
    pub read_all: Option<Rect>,
    pub set_value: Option<Rect>,
    pub add_object: Option<Rect>,
    pub delete_object: Option<Rect>,
    /// The visible rows: full name and rect.
    pub rows: Vec<(String, Rect)>,
    pub jobs: Vec<String>,
}

fn is_object(name: &str) -> bool {
    name.ends_with('.')
}

/// The last segment of a name, for the tree (`Device.WiFi.SSID.1.` -> `1`).
fn label(name: &str) -> &str {
    let trimmed = name.trim_end_matches('.');
    trimmed.rsplit('.').next().unwrap_or(trimmed)
}

/// The object a name sits in (`Device.A.b` -> `Device.A.`, `Device.A.` -> `Device.`).
fn parent(name: &str) -> Option<&str> {
    let trimmed = name.trim_end_matches('.');
    trimmed.rfind('.').map(|i| &name[..=i])
}

fn depth(name: &str) -> usize {
    name.trim_end_matches('.').matches('.').count()
}

/// An instance of a table: an object whose last segment is a number.
fn is_instance(name: &str) -> bool {
    is_object(name) && label(name).chars().all(|c| c.is_ascii_digit())
}

/// What the selected name allows.
fn can_set(name: &str, p: &Param) -> bool {
    !is_object(name) && p.writable == Some(true)
}
fn can_add(name: &str, p: &Param) -> bool {
    is_object(name) && !is_instance(name) && p.writable == Some(true)
}
fn can_delete(name: &str, p: &Param) -> bool {
    is_instance(name) && p.writable == Some(true)
}

impl View {
    fn is_open(&self, object: &str, root: &str) -> bool {
        if object == root { !self.closed_root } else { self.open.contains(object) }
    }

    fn toggle(&mut self, object: &str, root: &str) {
        if object == root {
            self.closed_root = !self.closed_root;
        } else if !self.open.remove(object) {
            self.open.insert(object.to_owned());
        }
    }

    /// Whether every object above `name` is open.
    fn shows(&self, name: &str, root: &str) -> bool {
        let mut at = name;
        while let Some(up) = parent(at) {
            if !self.is_open(up, root) {
                return false;
            }
            at = up;
        }
        true
    }
}

/// Where a job is, in words (G-156); a failure as the device worded it.
pub fn state_text(state: &JobState) -> String {
    match state {
        JobState::Queued => t("params.job_queued").to_owned(),
        JobState::Sent => t("params.job_sent").to_owned(),
        JobState::Transferring => t("params.job_transferring").to_owned(),
        JobState::Done(Answer::Accepted) => t("params.job_accepted").to_owned(),
        JobState::Done(Answer::Transferred) => t("params.job_transferred").to_owned(),
        JobState::Failed(Failure::Transfer { code, text }) => format!("TransferComplete Fault {code} {text}"),
        JobState::Done(Answer::Names(n)) => count("params.job_names", *n),
        JobState::Done(Answer::Values(n)) => count("params.job_values", *n),
        JobState::Done(Answer::Set { status }) | JobState::Done(Answer::Deleted { status }) => {
            if *status == 0 {
                t("params.job_done").to_owned()
            } else {
                t("params.job_done_later").to_owned()
            }
        }
        JobState::Done(Answer::Added { instance, .. }) => tf("params.job_added", &[("n", &instance.to_string())]),
        JobState::Failed(Failure::Fault { code, text, params }) => {
            let mut s = format!("Fault {code} {text}");
            for (name, code, text) in params {
                s.push_str(&format!(" \u{b7} {name} {code} {text}"));
            }
            s
        }
        JobState::Failed(Failure::Mismatch(method)) => tf("params.job_mismatch", &[("method", method)]),
        JobState::Failed(Failure::NoResponse) => t("params.job_no_response").to_owned(),
    }
}

/// A parameter's value as the tree shows it: a password (a device may read one back) as
/// [`acs_core::MASK`].
pub fn shown_value(name: &str, p: &Param) -> String {
    match p.value.as_deref() {
        Some(v) if !v.is_empty() && acs_core::is_secret(name) => acs_core::MASK.to_owned(),
        v => v.unwrap_or_default().to_owned(),
    }
}

/// One line about a job: method, what it was about, where it is.
pub fn job_line(job: &Job) -> String {
    let target = match &job.request {
        Request::GetNames { path, .. } => path.clone(),
        Request::GetValues { names } => names.join(", "),
        Request::SetValues { values } => values
            .iter()
            .map(|(n, v, _)| {
                if acs_core::is_secret(n) && !v.is_empty() {
                    format!("{n} = {}", acs_core::MASK)
                } else {
                    format!("{n} = {v}")
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        Request::AddObject { path } | Request::DeleteObject { path } => path.clone(),
        Request::Reboot | Request::FactoryReset => String::new(),
        Request::Download { file_name, file_type, .. } => format!("{file_name} ({file_type})"),
    };
    let state = state_text(&job.state);
    if target.is_empty() {
        return format!("{} \u{b7} {state}", job.request.method());
    }
    format!("{} \u{b7} {target} \u{b7} {state}", job.request.method())
}

/// `callable`: the ACS can call the device, so a request goes at once (G-179).
pub fn show(
    ui: &mut Ui,
    device: &Device,
    params: &Params,
    jobs: &[Job],
    view: &mut View,
    callable: bool,
) -> (Vec<Action>, Drawn) {
    let root = device.root.as_str();
    let mut actions = Vec::new();
    let mut drawn = Drawn::default();
    let selected = view.selected.as_ref().and_then(|n| params.get(n).map(|p| (n.clone(), p.clone())));

    // The buttons. A disabled one says why (BTN-5).
    ui.horizontal(|ui| {
        let r = worker_ui::widgets::button(ui, t("params.btn_read_all"))
            .on_hover_text(tf("params.read_all_tip", &[("root", root)]));
        if r.clicked() {
            actions.push(Action::Queue(Request::GetNames { path: root.to_owned(), next_level: false }));
            actions.push(Action::Queue(Request::GetValues { names: vec![root.to_owned()] }));
        }
        drawn.read_all = Some(r.rect);
        ui.separator();
        let sel = selected.as_ref();
        let set_ok = sel.is_some_and(|(n, p)| can_set(n, p));
        let r = ui
            .add_enabled(set_ok, egui::Button::new(worker_ui::widgets::button_text(ui, t("params.btn_set_value"))))
            .on_hover_text(t("params.set_value_tip"))
            .on_disabled_hover_text(t("params.set_value_off_tip"));
        if r.clicked()
            && let Some((n, _)) = sel
        {
            actions.push(Action::EditValue(n.clone()));
        }
        drawn.set_value = Some(r.rect);
        let add_ok = sel.is_some_and(|(n, p)| can_add(n, p));
        let r = ui
            .add_enabled(add_ok, egui::Button::new(worker_ui::widgets::button_text(ui, t("params.btn_add_object"))))
            .on_hover_text(t("params.add_object_tip"))
            .on_disabled_hover_text(t("params.add_object_off_tip"));
        if r.clicked()
            && let Some((n, _)) = sel
        {
            actions.push(Action::Queue(Request::AddObject { path: n.clone() }));
        }
        drawn.add_object = Some(r.rect);
        let del_ok = sel.is_some_and(|(n, p)| can_delete(n, p));
        let r = ui
            .add_enabled(del_ok, egui::Button::new(worker_ui::widgets::button_text(ui, t("params.btn_delete_object"))))
            .on_hover_text(t("params.delete_object_tip"))
            .on_disabled_hover_text(t("params.delete_object_off_tip"));
        if r.clicked()
            && let Some((n, _)) = sel
        {
            actions.push(Action::ConfirmDelete(n.clone()));
        }
        drawn.delete_object = Some(r.rect);
    });
    let waiting = jobs.iter().filter(|j| matches!(j.state, JobState::Queued | JobState::Sent)).count();
    if waiting > 0 {
        let key = if callable { "params.waiting_call" } else { "params.waiting" };
        // A count, in the normal colour (COL-3).
        ui.label(count(key, waiting));
    }

    // The requests, newest last, at the bottom of the panel.
    let shown: Vec<&Job> = jobs.iter().rev().take(JOBS_SHOWN).collect::<Vec<_>>().into_iter().rev().collect();
    let line_h = ui.text_style_height(&TextStyle::Small) + 2.0;
    let jobs_h = if shown.is_empty() { 0.0 } else { line_h * shown.len() as f32 + 12.0 };

    // The tree.
    let rows: Vec<(&String, &Param)> = params.iter().filter(|(n, _)| view.shows(n, root)).collect();
    if params.is_empty() {
        ui.add_space(12.0);
        ui.label(RichText::new(tf("params.empty", &[("root", root)])).weak());
    } else {
        let headings = [t("params.col_name"), t("params.col_value"), t("params.col_type"), t("params.col_writable")];
        let heads = ColumnHeadings::new(ui, &headings);
        let row_h = worker_ui::table::ROW_HEIGHT;
        // Widths over every known name, not only the rows in view: opening an object does not move
        // the columns.
        let name_w = params
            .keys()
            .map(|n| worker_ui::widgets::text_width(ui, label(n), TextStyle::Body) + INDENT * (depth(n) as f32 + 1.0))
            .fold(0.0, f32::max);
        let writable = |p: &Param| match p.writable {
            Some(true) => t("params.writable_yes"),
            Some(false) => "\u{2013}",
            None => "",
        };
        let values: [Vec<String>; 3] = [
            rows.iter().map(|(n, p)| shown_value(n, p)).collect(),
            rows.iter().map(|(_, p)| p.xsd_type.clone().unwrap_or_default()).collect(),
            rows.iter().map(|(_, p)| writable(p).to_owned()).collect(),
        ];
        let all: [Vec<String>; 3] = [
            params.iter().map(|(n, p)| shown_value(n, p)).collect(),
            params.values().map(|p| p.xsd_type.clone().unwrap_or_default()).collect(),
            params.values().map(|p| writable(p).to_owned()).collect(),
        ];
        let widths = heads.widths();
        let mut columns = vec![Column { value_width: name_w, heading_width: widths[0], align: Align::Min }];
        for (i, v) in all.iter().enumerate() {
            let max = (i == 0).then_some(VALUE_MAX);
            columns.push(Column {
                value_width: shown_value_width(ui, v.iter(), TextStyle::Body, max),
                heading_width: widths[i + 1],
                align: Align::Min,
            });
        }
        let cols = Columns::with_default_gap(PAD, &columns);
        let width = cols.right(columns.len() - 1) + PAD;
        let room = (ui.available_height() - jobs_h).max(row_h * 3.0);
        // The series' row heights, rows touching (LOG-6); values in the strong colour (COL-3).
        egui::ScrollArea::both().id_salt("params").max_height(room).auto_shrink([false, false]).show(ui, |ui| {
            worker_ui::table::rows(ui, |ui| {
                worker_ui::table::heading_row(ui, &heads, &cols, width);
                for (i, (name, p)) in rows.iter().enumerate() {
                    let (rect, resp) = worker_ui::table::data_row(ui, width);
                    if view.selected.as_deref() == Some(name.as_str()) {
                        paint_selected_row(ui, rect);
                    }
                    let color = ui.visuals().strong_text_color();
                    let x0 = rect.left() + cols.left(0) + INDENT * depth(name) as f32;
                    if is_object(name) {
                        let glyph = fold_icon(view.is_open(name, root)).glyph().to_string();
                        let font = FontId::new(12.0, FontFamily::Name(ICON_FAMILY.into()));
                        ui.painter().text(pos2(x0, rect.center().y), egui::Align2::LEFT_CENTER, glyph, font, color);
                    }
                    let g = fit_value(ui, label(name), cols.width(0));
                    ui.painter().galley(pos2(x0 + INDENT, rect.center().y - g.size().y / 2.0), g, color);
                    for (c, v) in values.iter().enumerate() {
                        let g = fit_value(ui, v[i].as_str(), cols.width(c + 1));
                        ui.painter().galley(
                            pos2(rect.left() + cols.left(c + 1), rect.center().y - g.size().y / 2.0),
                            g,
                            color,
                        );
                    }
                    let resp = resp.on_hover_text(name.as_str());
                    if resp.clicked() {
                        view.selected = Some((*name).clone());
                        // The chevron, or a click on an object's row twice, opens or closes it.
                        let on_chevron = resp.interact_pointer_pos().is_some_and(|at| at.x < x0 + INDENT);
                        if is_object(name) && on_chevron {
                            view.toggle(name, root);
                        }
                    }
                    if resp.double_clicked() {
                        if is_object(name) {
                            view.toggle(name, root);
                        } else if can_set(name, p) {
                            actions.push(Action::EditValue((*name).clone()));
                        }
                    }
                    drawn.rows.push(((*name).clone(), rect));
                }
            });
        });
    }

    if !shown.is_empty() {
        ui.add_space(6.0);
        ui.separator();
        for job in shown {
            let line = job_line(job);
            let failed = matches!(job.state, JobState::Failed(_));
            let mut text = RichText::new(&line).small();
            if failed {
                text = text.color(ui.visuals().error_fg_color);
            }
            ui.add(egui::Label::new(text).truncate());
            drawn.jobs.push(line);
        }
    }
    (actions, drawn)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A password a device reads back shows as a mask in the tree; an empty one stays empty.
    #[test]
    fn a_password_value_is_masked_in_the_tree() {
        let p = |v: &str| Param { value: Some(v.into()), ..Param::default() };
        assert_eq!(shown_value("Device.X.Password", &p("s3cret")), acs_core::MASK);
        assert_eq!(shown_value("Device.X.Password", &p("")), "");
        assert_eq!(shown_value("Device.X.Username", &p("dev")), "dev");
    }

    /// A password set on a device (the XMPP set-up, a value written by hand) is not shown.
    #[test]
    fn a_password_in_a_request_line_is_hidden() {
        let job = Job {
            id: 1,
            request: Request::SetValues {
                values: vec![
                    ("Device.XMPP.Connection.1.Username".into(), "dev".into(), "string".into()),
                    ("Device.XMPP.Connection.1.Password".into(), "s3cret".into(), "string".into()),
                ],
            },
            state: JobState::Queued,
            asked: std::time::SystemTime::UNIX_EPOCH,
            ended: None,
        };
        let line = job_line(&job);
        assert!(!line.contains("s3cret"), "{line}");
        assert!(line.contains("Username = dev") && line.contains("Password = ********"), "{line}");
    }

    #[test]
    fn names_of_the_tree() {
        assert_eq!(label("Device.WiFi.SSID.1."), "1");
        assert_eq!(label("Device.WiFi.SSID.1.SSID"), "SSID");
        assert_eq!(parent("Device.WiFi.SSID.1."), Some("Device.WiFi.SSID."));
        assert_eq!(parent("Device."), None);
        assert_eq!(depth("Device."), 0);
        assert_eq!(depth("Device.WiFi.SSID.1.SSID"), 4);
        assert!(is_instance("Device.WiFi.SSID.12."));
        assert!(!is_instance("Device.WiFi.SSID."));
    }

    #[test]
    fn what_a_selection_allows() {
        let w = Param { writable: Some(true), ..Param::default() };
        let r = Param { writable: Some(false), ..Param::default() };
        assert!(can_set("Device.X.Enable", &w) && !can_set("Device.X.Enable", &r) && !can_set("Device.X.", &w));
        assert!(can_add("Device.WiFi.SSID.", &w) && !can_add("Device.WiFi.SSID.1.", &w));
        assert!(can_delete("Device.WiFi.SSID.1.", &w) && !can_delete("Device.WiFi.SSID.", &w));
    }

    #[test]
    fn closed_objects_hide_what_is_under_them() {
        let mut v = View::default();
        assert!(v.shows("Device.WiFi.", "Device."));
        assert!(!v.shows("Device.WiFi.SSID.", "Device."));
        v.toggle("Device.WiFi.", "Device.");
        assert!(v.shows("Device.WiFi.SSID.", "Device."));
        v.toggle("Device.", "Device.");
        assert!(!v.shows("Device.WiFi.", "Device."));
    }
}
