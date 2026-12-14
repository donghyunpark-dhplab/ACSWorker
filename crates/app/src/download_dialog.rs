//! The Download window: a file of the file server's folder and its file type (TR-069 A.3.2.8
//! names, in English as the standard writes them, G-150). [Download file] then asks once more
//! (the caller's confirmation window) before the request is queued.

use std::path::Path;

use eframe::egui::{Context, RichText};
use worker_ui::dialog::{Answer, Dialog, DialogButtons};
use worker_ui::widgets::{self, FormGrid};

use crate::i18n::{t, tf};

const WIDTH: f32 = 460.0;

/// The file types the app offers (TR-069 A.3.2.8).
pub const FILE_TYPES: [&str; 2] = ["1 Firmware Upgrade Image", "3 Vendor Configuration File"];

/// The window's fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// The servable files of the folder, with sizes, when the window opened.
    pub files: Vec<(String, u64)>,
    pub chosen: Option<usize>,
    pub file_type: usize,
    /// The folder could not be read (e.g. it was removed while the ACS ran): the OS message.
    pub error: Option<String>,
}

impl Form {
    pub fn new(dir: &Path) -> Self {
        let (files, error) = match acs_core::files(dir) {
            Ok(files) => (files, None),
            Err(e) => (Vec::new(), Some(format!("{}: {e}", dir.display()))),
        };
        Form { chosen: (files.len() == 1).then_some(0), files, file_type: 0, error }
    }

    /// The chosen file, when there is one.
    pub fn file(&self) -> Option<&(String, u64)> {
        self.chosen.and_then(|i| self.files.get(i))
    }
}

/// Shows the window while `open`. Returns true in the frame [Download file] was pressed with a file.
pub fn show(ctx: &Context, open: &mut bool, form: &mut Form) -> bool {
    let blocked = form.file().is_none().then(|| t("download.choose_tip"));
    let buttons = DialogButtons::new(t("download.btn_next"), t("common.btn_cancel")).blocked(blocked);
    let Some(resp) = Dialog::new("download", t("download.title"), WIDTH).show(ctx, open, &buttons, |ui| {
        let labels = [t("download.file"), t("download.file_type")];
        let label_w = FormGrid::label_width_for(ui, &labels);
        let grid = FormGrid::new(label_w, (WIDTH - label_w - ui.spacing().item_spacing.x).floor());
        grid.row(ui, t("download.file"), None, None, |ui| {
            ui.vertical(|ui| {
                if let Some(e) = &form.error {
                    let color = ui.visuals().error_fg_color;
                    ui.add(
                        eframe::egui::Label::new(
                            RichText::new(tf("download.folder_unreadable", &[("detail", e)])).color(color),
                        )
                        .wrap(),
                    );
                } else if form.files.is_empty() {
                    ui.label(RichText::new(t("download.no_files")).weak());
                }
                for (i, (name, size)) in form.files.iter().enumerate() {
                    let label = tf("download.file_line", &[("name", name), ("size", &size.to_string())]);
                    if ui.selectable_label(form.chosen == Some(i), label).clicked() {
                        form.chosen = Some(i);
                    }
                }
            });
        });
        grid.row(ui, t("download.file_type"), None, None, |ui| {
            ui.vertical(|ui| {
                for (i, ft) in FILE_TYPES.iter().enumerate() {
                    widgets::radio_value(ui, &mut form.file_type, i, *ft);
                }
            });
        });
        grid.hint(ui, t("download.hint"));
    }) else {
        return false;
    };
    resp.answer == Some(Answer::Primary) && form.file().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_only_file_is_chosen_at_once() {
        let dir = std::env::temp_dir().join(format!("acsworker-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fw.bin"), b"12345").unwrap();
        let f = Form::new(&dir);
        assert_eq!(f.file(), Some(&("fw.bin".to_owned(), 5)));
        std::fs::write(dir.join("cfg.xml"), b"x").unwrap();
        assert_eq!(Form::new(&dir).file(), None, "two files: the user chooses");
        let _ = std::fs::remove_dir_all(&dir);
        // Removed while the ACS ran: told, not "no files".
        let gone = Form::new(&dir);
        assert!(gone.files.is_empty() && gone.error.is_some());
    }
}
