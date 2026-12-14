//! The set-value window: one writable parameter, its type as the device gave it, the new value.
//! A boolean is a choice of `true` / `false`; a number type must parse. [Set] queues a
//! SetParameterValues for the device's next session.

use acs_core::Request;
use eframe::egui::{self, Context, RichText};
use worker_ui::dialog::{Answer, Dialog, DialogButtons};
use worker_ui::widgets::{Choice, FormGrid, segmented, text_input};

use crate::i18n::t;

/// The card's least content width: 420 wide outside (SRF-2).
const WIDTH: f32 = worker_ui::card::MIN_CONTENT_WIDTH;

/// The window's fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    /// The xsd type; `string` when the device gave none.
    pub xsd_type: String,
    pub value: String,
    /// The ACS can call the device: the request goes at once (G-179).
    pub callable: bool,
}

impl Form {
    pub fn new(name: &str, value: Option<&str>, xsd_type: Option<&str>) -> Self {
        Form {
            name: name.to_owned(),
            xsd_type: xsd_type.filter(|t| !t.is_empty()).unwrap_or("string").to_owned(),
            value: value.unwrap_or_default().to_owned(),
            callable: false,
        }
    }

    /// The problem of the value as typed, as a dictionary key.
    pub fn problem(&self) -> Option<&'static str> {
        let v = self.value.trim();
        let ok = match self.xsd_type.as_str() {
            "boolean" => matches!(v, "true" | "false" | "1" | "0"),
            "unsignedInt" | "unsignedLong" => v.parse::<u64>().is_ok(),
            "int" | "long" => v.parse::<i64>().is_ok(),
            _ => true,
        };
        (!ok).then_some("value.err_value")
    }

    pub fn request(&self) -> Request {
        let value = if self.xsd_type == "boolean" { self.value.trim() } else { self.value.as_str() };
        Request::SetValues { values: vec![(self.name.clone(), value.to_owned(), self.xsd_type.clone())] }
    }
}

/// Shows the window while `open`; returns the request in the frame [Set] was pressed.
pub fn show(ctx: &Context, open: &mut bool, form: &mut Form) -> Option<Request> {
    let problem = form.problem();
    let buttons = DialogButtons::new(t("value.btn_set"), t("common.btn_cancel")).blocked(problem.map(t));
    let width = WIDTH;
    let resp = Dialog::new("set_value", t("value.title"), width).show(ctx, open, &buttons, |ui| {
        let labels = [t("value.name"), t("value.type"), t("value.value")];
        let label_w = FormGrid::label_width_for(ui, &labels);
        let grid = FormGrid::new(label_w, (width - label_w - ui.spacing().item_spacing.x).floor());
        grid.row(ui, t("value.name"), None, None, |ui| {
            ui.add(egui::Label::new(RichText::new(&form.name).strong()).wrap())
        });
        grid.row(ui, t("value.type"), None, None, |ui| ui.label(&form.xsd_type));
        grid.row(ui, t("value.value"), None, None, |ui| {
            if form.xsd_type == "boolean" {
                let mut b = matches!(form.value.trim(), "true" | "1");
                let choices = [Choice::new(true, "true"), Choice::new(false, "false")];
                segmented(ui, "set_value_bool", &mut b, &choices);
                form.value = b.to_string();
            } else {
                text_input(ui, &mut form.value, "", problem.is_some());
            }
        });
        if let Some(p) = problem {
            grid.error(ui, t(p));
        }
        let hint = t(if form.callable { "value.hint_call" } else { "value.hint" });
        grid.below(ui, |ui| balanced_hint(ui, hint));
    })?;
    (resp.answer == Some(Answer::Primary) && form.problem().is_none()).then(|| form.request())
}

/// A hint under the value as `FormGrid::hint` draws it (small, weak), but wrapped in rows of
/// even length: the same number of rows as wrapping at the column width, at the narrowest width
/// that keeps that number. Wrapping at the column width left one word on the last row with some
/// fonts ("connects." with Noto Sans on Linux).
fn balanced_hint(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let width = balanced_width(ui.ctx(), text, &font, ui.available_width());
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(egui::Label::new(RichText::new(text).small().weak()).wrap())
    })
    .inner
}

/// The narrowest width, up to `full`, at which `text` wraps into as few rows as at `full`.
fn balanced_width(ctx: &Context, text: &str, font: &egui::FontId, full: f32) -> f32 {
    let rows =
        |w: f32| ctx.fonts_mut(|f| f.layout(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER, w).rows.len());
    let n = rows(full);
    if n <= 1 {
        return full;
    }
    // Narrower than full / n cannot hold the text in n rows.
    let (mut lo, mut hi) = (full / n as f32, full);
    while hi - lo > 0.5 {
        let mid = (lo + hi) / 2.0;
        if rows(mid) <= n { hi = mid } else { lo = mid }
    }
    hi.ceil().min(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of the hint under the value as the window lays it out, in `lang`.
    fn hint_rows(lang: crate::i18n::Lang, callable: bool) -> Vec<String> {
        let _lang = crate::i18n::test_lang(lang);
        let ctx = Context::default();
        worker_ui::fonts::install(&ctx, None);
        crate::theme::apply(&ctx);
        ctx.set_theme(egui::Theme::Light);
        let key = if callable { "value.hint_call" } else { "value.hint" };
        let hint = t(key);
        let mut form = Form::new("Device.ManagementServer.PeriodicInformInterval", Some("300"), Some("unsignedInt"));
        form.callable = callable;
        let mut rows = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(crate::WINDOW_SIZE[0], crate::WINDOW_SIZE[1]),
                )),
                ..Default::default()
            };
            let mut open = true;
            let mut out = ctx.run_ui(input, |ui| {
                show(ui.ctx(), &mut open, &mut form);
            });
            out.textures_delta.clear();
            rows.clear();
            for c in &out.shapes {
                find(&c.shape, hint, &mut rows);
            }
        }
        rows
    }

    fn find(s: &egui::Shape, hint: &str, rows: &mut Vec<String>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, hint, rows)),
            egui::Shape::Text(t) if t.galley.job.text == hint => {
                rows.extend(t.galley.rows.iter().map(|r| r.glyphs.iter().map(|g| g.chr).collect::<String>()));
            }
            _ => {}
        }
    }

    /// The hint's last row never holds a single word alone (in 0.1.0 the Korean verb was left on
    /// a row of its own): with the fonts of the PC the test runs on.
    /// Whether `rows` leave one word alone on the last row.
    fn lone_last_word(rows: &[String]) -> bool {
        rows.len() > 1 && !rows.last().is_some_and(|r| r.trim().contains(' '))
    }

    #[test]
    fn the_hint_does_not_leave_one_word_on_its_last_row() {
        // Every case runs, and the failures are told together.
        let mut failures = Vec::new();
        for lang in [crate::i18n::Lang::Ko, crate::i18n::Lang::En] {
            for callable in [false, true] {
                let rows = hint_rows(lang, callable);
                println!("{lang:?} callable={callable}: {rows:?}");
                if rows.is_empty() {
                    failures.push(format!("{lang:?} callable={callable}: the hint was not drawn"));
                } else if lone_last_word(&rows) {
                    failures.push(format!("{lang:?} callable={callable}: {rows:?}"));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The balanced width keeps the number of rows of wrapping at the full width, and does not
    /// leave one word alone where the text has enough words, at any column width (so with any
    /// font's widths, not only this PC's).
    #[test]
    fn balancing_keeps_the_rows_and_evens_them() {
        let ctx = Context::default();
        worker_ui::fonts::install(&ctx, None);
        crate::theme::apply(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let font = egui::TextStyle::Small.resolve(&ctx.global_style());
        let mut failures = Vec::new();
        for lang in [crate::i18n::Lang::Ko, crate::i18n::Lang::En] {
            let _lang = crate::i18n::test_lang(lang);
            for key in ["value.hint", "value.hint_call"] {
                let text = t(key);
                for full in (160..=400).step_by(10).map(|w| w as f32) {
                    let layout = |w: f32| {
                        ctx.fonts_mut(|f| f.layout(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER, w))
                    };
                    let w = balanced_width(&ctx, text, &font, full);
                    let (greedy, balanced) = (layout(full), layout(w));
                    let rows: Vec<String> =
                        balanced.rows.iter().map(|r| r.glyphs.iter().map(|g| g.chr).collect()).collect();
                    if w > full || balanced.rows.len() != greedy.rows.len() {
                        failures.push(format!("{lang:?} {key} {full}: {} rows -> {rows:?}", greedy.rows.len()));
                    } else if lone_last_word(&rows) && text.split(' ').count() > 2 * rows.len() {
                        failures.push(format!("{lang:?} {key} {full}: {rows:?}"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn values_are_checked_by_type() {
        let mut f = Form::new("Device.ManagementServer.PeriodicInformInterval", Some("300"), Some("unsignedInt"));
        assert_eq!(f.problem(), None);
        f.value = "-1".into();
        assert_eq!(f.problem(), Some("value.err_value"));
        let b = Form::new("Device.X.Enable", Some("yes"), Some("boolean"));
        assert_eq!(b.problem(), Some("value.err_value"));
        let s = Form::new("Device.X.Name", None, None);
        assert_eq!((s.xsd_type.as_str(), s.problem()), ("string", None));
        assert_eq!(
            s.request(),
            Request::SetValues { values: vec![("Device.X.Name".into(), String::new(), "string".into())] }
        );
    }
}
