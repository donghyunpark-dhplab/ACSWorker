//! The set-value window: one writable parameter, its type as the device gave it, the new value.
//! A boolean is a choice of `true` / `false`; a number type must parse. [Set] queues a
//! SetParameterValues for the device's next session.

use acs_core::Request;
use eframe::egui::{self, Context, RichText};
use worker_ui::dialog::{Answer, Dialog, DialogButtons};
use worker_ui::widgets::{Choice, FormGrid, segmented, text_input};

use crate::i18n::t;

const WIDTH: f32 = 460.0;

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
    let resp = Dialog::new("set_value", t("value.title"), WIDTH).show(ctx, open, &buttons, |ui| {
        let labels = [t("value.name"), t("value.type"), t("value.value")];
        let label_w = FormGrid::label_width_for(ui, &labels);
        let grid = FormGrid::new(label_w, (WIDTH - label_w - ui.spacing().item_spacing.x).floor());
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
        grid.hint(ui, t(if form.callable { "value.hint_call" } else { "value.hint" }));
    })?;
    (resp.answer == Some(Answer::Primary) && form.problem().is_none()).then(|| form.request())
}

#[cfg(test)]
mod tests {
    use super::*;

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
