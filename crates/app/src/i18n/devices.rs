//! The device list (GLOSSARY G-144, G-149, G-150) and the time words
//! (GM-54, G-112: seconds as "10초" / "10 s", a minute or more in words).

use super::Area;

pub const AREA: Area = Area { name: "devices", prefixes: &["devices.", "common."], ko: KO, en: EN };

const KO: &[(&str, &str)] = &[
    ("devices.col_manufacturer", "제조사"),
    ("devices.col_product", "제품 클래스"),
    ("devices.col_serial", "시리얼 번호"),
    ("devices.col_last_inform", "마지막 Inform"),
    ("devices.col_events", "이벤트"),
    ("devices.col_address", "주소"),
    ("devices.xmpp_connected", "연결됨"),
    ("devices.ago", "{time} 전"),
    ("devices.empty_hint_off", "ACS를 시작하면 장비가 이 ACS로 Inform을 보낼 수 있습니다."),
    ("common.btn_cancel", "취소"),
    ("common.btn_close", "닫기"),
    ("common.seconds", "{n}초"),
    ("common.minutes", "{m}분"),
    ("common.minutes_seconds", "{m}분 {s}초"),
    ("common.hours", "{h}시간"),
    ("common.hours_minutes", "{h}시간 {m}분"),
];

const EN: &[(&str, &str)] = &[
    ("devices.col_manufacturer", "Manufacturer"),
    ("devices.col_product", "Product class"),
    ("devices.col_serial", "Serial number"),
    ("devices.col_last_inform", "Last Inform"),
    ("devices.col_events", "Events"),
    ("devices.col_address", "Address"),
    ("devices.xmpp_connected", "Connected"),
    ("devices.ago", "{time} ago"),
    ("devices.empty_hint_off", "Start the ACS so that devices can send their Inform to it."),
    ("common.btn_cancel", "Cancel"),
    ("common.btn_close", "Close"),
    ("common.seconds", "{n} s"),
    ("common.minutes", "{m} min"),
    ("common.minutes_seconds", "{m} min {s} s"),
    ("common.hours", "{h} h"),
    ("common.hours_minutes", "{h} h {m} min"),
];
