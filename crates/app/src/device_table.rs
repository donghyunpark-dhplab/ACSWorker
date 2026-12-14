//! The device list (A-1, A-6): one row per device, columns as wide as their widest value
//! (LOG-2, `worker_ui::table`). The events column has no upper end, so a long value is cut with
//! "…" (U-31) and shows whole on hover.

use std::time::SystemTime;

use acs_core::{Device, DeviceKey};
use eframe::egui::{self, Align, Rect, TextStyle, Ui, pos2};
use worker_ui::table::{Column, ColumnHeadings, Columns, paint_selected_row, shown_value_width};
use worker_ui::value::fit_value;
use worker_ui::widgets::text_width;

use crate::i18n::{duration, t, tf};
use crate::text;

/// Room at the left of the first column and the right of the last.
const PAD: f32 = 8.0;
/// The widest the events column gets before its values are cut.
const EVENTS_MAX: f32 = 260.0;

/// What the table drew, in screen coordinates (for the tests).
#[derive(Default)]
pub struct Drawn {
    pub headings: Vec<Rect>,
    pub rows: Vec<Rect>,
    /// The row clicked in this frame.
    pub clicked: Option<usize>,
}

/// The cells of one device, in column order; with `xmpp` (the XMPP server runs) a last cell says
/// whether the device has an XMPP session for Connection Requests (G-4).
fn cells(d: &Device, now: SystemTime, xmpp: Option<bool>) -> Vec<String> {
    let secs = now.duration_since(d.last_inform).unwrap_or_default().as_secs();
    let mut out = vec![
        d.manufacturer.clone(),
        d.key.oui.clone(),
        d.key.product_class.clone(),
        d.key.serial.clone(),
        tf("devices.ago", &[("time", &duration(secs))]),
        d.events.join(", "),
        d.remote.ip().to_string(),
    ];
    if let Some(on) = xmpp {
        out.push(if on { t("devices.xmpp_connected").to_owned() } else { "-".to_owned() });
    }
    out
}

const EVENTS: usize = 5;

/// The table, at most `max_height` tall (it scrolls beyond); a click selects a row (COL-2).
/// `xmpp`: while the XMPP server runs, whether each device (in order) has an XMPP session.
pub fn show(
    ui: &mut Ui,
    devices: &[Device],
    xmpp: Option<&[bool]>,
    now: SystemTime,
    selected: Option<&DeviceKey>,
    max_height: f32,
) -> Drawn {
    let mut headings = vec![
        t("devices.col_manufacturer"),
        text::OUI,
        t("devices.col_product"),
        t("devices.col_serial"),
        t("devices.col_last_inform"),
        t("devices.col_events"),
        t("devices.col_address"),
    ];
    if xmpp.is_some() {
        headings.push(text::XMPP);
    }
    let rows: Vec<Vec<String>> = devices
        .iter()
        .enumerate()
        .map(|(n, d)| cells(d, now, xmpp.map(|x| x.get(n).copied().unwrap_or(false))))
        .collect();
    let heads = ColumnHeadings::new(ui, &headings);
    let columns: Vec<Column> = heads
        .widths()
        .into_iter()
        .enumerate()
        .map(|(i, heading_width)| Column {
            value_width: shown_value_width(
                ui,
                rows.iter().map(|r| r[i].as_str()),
                TextStyle::Body,
                (i == EVENTS).then_some(EVENTS_MAX),
            ),
            heading_width,
            align: Align::Min,
        })
        .collect();
    let cols = Columns::with_default_gap(PAD, &columns);
    let width = cols.right(columns.len() - 1) + PAD;
    let mut drawn = Drawn::default();

    // The series' row heights, rows touching (LOG-6); values in the strong colour (COL-3).
    egui::ScrollArea::both().id_salt("devices").max_height(max_height).auto_shrink([false, true]).show(ui, |ui| {
        worker_ui::table::rows(ui, |ui| {
            drawn.headings = worker_ui::table::heading_row(ui, &heads, &cols, width).1;
            for (n, (row, device)) in rows.iter().zip(devices).enumerate() {
                let (rect, resp) = worker_ui::table::data_row(ui, width);
                if selected == Some(&device.key) {
                    paint_selected_row(ui, rect);
                }
                if resp.clicked() {
                    drawn.clicked = Some(n);
                }
                let color = ui.visuals().strong_text_color();
                for (i, value) in row.iter().enumerate() {
                    let galley = fit_value(ui, value.as_str(), cols.width(i));
                    let y = rect.center().y - galley.size().y / 2.0;
                    let x = rect.left() + cols.text_x(i, galley.size().x);
                    ui.painter().galley(pos2(x, y), galley, color);
                }
                // Only the events column is cut ("…"); its whole value shows on hover.
                if text_width(ui, &row[EVENTS], TextStyle::Body) > cols.width(EVENTS) {
                    resp.on_hover_text(row[EVENTS].as_str());
                }
                drawn.rows.push(rect);
            }
        });
    });
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Device {
        Device {
            key: DeviceKey { oui: "02ACE5".into(), product_class: "Box".into(), serial: "S1".into() },
            manufacturer: "Example".into(),
            remote: "127.0.0.1:1".parse().unwrap(),
            last_inform: SystemTime::UNIX_EPOCH,
            events: vec!["1 BOOT".into()],
            informs: 1,
            cwmp_version: None,
            software_version: None,
            connection_request_url: None,
            jabber_id: None,
            root: "Device.".into(),
        }
    }

    /// The XMPP column is there only while the XMPP server runs, and says G-4 "connected".
    #[test]
    fn the_xmpp_cell_follows_the_session() {
        let now = SystemTime::UNIX_EPOCH;
        assert_eq!(cells(&device(), now, None).len(), 7);
        assert_eq!(cells(&device(), now, Some(true)).last().unwrap(), t("devices.xmpp_connected"));
        assert_eq!(cells(&device(), now, Some(false)).last().unwrap(), "-");
    }
}
