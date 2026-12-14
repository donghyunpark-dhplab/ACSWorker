//! ACSWorker: a desktop ACS for testing the TR-069 (CWMP) client of one or two devices on a desk.
//! 0.1.0: a built-in ACS (start, stop, settings), the list of devices that sent an Inform, Korean
//! and English screens and the about window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app;
mod commands;
mod device_table;
mod download_dialog;
mod folder_pick;
mod i18n;
mod log_panel;
mod params_panel;
mod settings;
mod settings_dialog;
mod text;
mod theme;
mod value_dialog;

use eframe::egui;

/// The default and the least window size.
pub const WINDOW_SIZE: [f32; 2] = [1200.0, 850.0];
pub const WINDOW_MIN_SIZE: [f32; 2] = [720.0, 420.0];

fn main() -> eframe::Result {
    i18n::set_lang(i18n::chosen_lang());
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(text::PRODUCT)
        // The Wayland app id and X11 WM class (the .desktop file's StartupWMClass, later).
        .with_app_id(about::LINUX_APP_ID)
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size(WINDOW_MIN_SIZE);
    if let Some(icon) = about::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        text::PRODUCT,
        options,
        Box::new(|cc| {
            let report = worker_ui::fonts::install(&cc.egui_ctx, None);
            for w in &report.warnings {
                log::warn!("{w}");
            }
            log::info!("{}", report.summary);
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(&cc.egui_ctx, settings::config_dir())))
        }),
    )
}
