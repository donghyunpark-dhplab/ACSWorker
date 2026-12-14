//! Colours and styles. The colours common to the Worker series, the four text sizes and the widget
//! shape come from `worker_ui::theme`; ACSWorker gives it its accent, the series blue (U-23) of
//! SockWorker and TermWorker. The accent is for what is chosen, on or selected only; green is for
//! state only.

use eframe::egui::{Color32, Context, ThemePreference};
use worker_ui::theme::{Accent, ThemeColor};

/// The primary button's solid fill (COL-1, RULES 6): blue 700, dark a lighter blue.
const ACCENT_SOLID_LIGHT: Color32 = Color32::from_rgb(0x1D, 0x4E, 0xD8);
const ACCENT_SOLID_DARK: Color32 = Color32::from_rgb(0x2F, 0x6B, 0xEB);
const ACCENT_FILL_LIGHT: Color32 = Color32::from_rgb(0xDB, 0xEA, 0xFE);
const ACCENT_TEXT_LIGHT: Color32 = Color32::from_rgb(0x1D, 0x4E, 0xD8);
const ACCENT_HOVER_LIGHT: Color32 = Color32::from_rgb(0xBF, 0xDB, 0xFE);
const ACCENT_SOFT_LIGHT: Color32 = Color32::from_rgb(0xEF, 0xF6, 0xFF);
const ACCENT_FILL_DARK: Color32 = Color32::from_rgb(0x1E, 0x3A, 0x8A);
const ACCENT_TEXT_DARK: Color32 = Color32::from_rgb(0x93, 0xC5, 0xFD);
const ACCENT_HOVER_DARK: Color32 = Color32::from_rgb(0x1E, 0x40, 0xAF);
const ACCENT_SOFT_DARK: Color32 = Color32::from_rgb(0x17, 0x25, 0x54);

/// ACSWorker's accent (the same values as SockWorker's and TermWorker's), for
/// `worker_ui::theme::apply`.
pub const ACS_ACCENT: Accent = Accent {
    solid: ThemeColor::new(ACCENT_SOLID_LIGHT, ACCENT_SOLID_DARK),
    fill: ThemeColor::new(ACCENT_FILL_LIGHT, ACCENT_FILL_DARK),
    text: ThemeColor::new(ACCENT_TEXT_LIGHT, ACCENT_TEXT_DARK),
    hover: ThemeColor::new(ACCENT_HOVER_LIGHT, ACCENT_HOVER_DARK),
    soft: ThemeColor::new(ACCENT_SOFT_LIGHT, ACCENT_SOFT_DARK),
};

/// Sets the theme for a demo or capture run, as `ACSWORKER_LANG` sets the language.
pub const THEME_ENV: &str = "ACSWORKER_THEME";

/// Follows the OS theme (a settings screen comes later), unless `ACSWORKER_THEME` is `light`
/// or `dark`.
pub fn apply(ctx: &Context) {
    worker_ui::theme::apply(ctx, preference(std::env::var(THEME_ENV).ok().as_deref()), ACS_ACCENT);
}

fn preference(env: Option<&str>) -> ThemePreference {
    match env.map(str::to_ascii_lowercase).as_deref() {
        Some("light") => ThemePreference::Light,
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_can_be_set_for_a_capture_run() {
        assert_eq!(preference(Some("Dark")), ThemePreference::Dark);
        assert_eq!(preference(Some("light")), ThemePreference::Light);
        assert_eq!(preference(Some("blue")), ThemePreference::System);
        assert_eq!(preference(None), ThemePreference::System);
    }

    /// T20: the accent's hue stays apart from the state green (the same distance as TermWorker's).
    #[test]
    fn the_accent_is_apart_from_state_green() {
        let d = worker_ui::test_support::accent_hue_distance(&ACS_ACCENT).expect("not a grey");
        assert!((d - 72.2).abs() < 0.1, "{d}");
    }
}
