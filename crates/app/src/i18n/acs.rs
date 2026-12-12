//! The ACS: the toolbar's start, stop and settings buttons, the status line and the start errors
//! (GLOSSARY G-145 to G-148, G-151; G-47 start/stop, G-21 listening, G-67 off).

use super::Area;

pub const AREA: Area = Area { name: "acs", prefixes: &["acs.", "status.", "error."], ko: KO, en: EN };

const KO: &[(&str, &str)] = &[
    ("acs.btn_start", "ACS 시작"),
    ("acs.start_tip", "장비가 Inform을 보낼 수 있게 ACS를 켭니다"),
    ("acs.start_blocked", "ACS 설정: {why}"),
    ("acs.btn_stop", "ACS 중지"),
    ("acs.stop_tip", "ACS를 끕니다. 진행 중인 세션은 끝납니다"),
    ("acs.btn_settings", "ACS 설정"),
    ("acs.settings_tip", "받을 주소, 포트, 장비 로그인"),
    ("acs.btn_clear", "장비 목록 지우기"),
    ("acs.clear_tip", "목록에서 장비를 모두 뺍니다. 장비는 다음 Inform에서 다시 나옵니다"),
    ("acs.clear_empty_tip", "목록에 장비가 없습니다"),
    ("status.off", "ACS 꺼짐"),
    ("status.listening", "ACS 대기 중"),
    ("status.no_login", "로그인 없음"),
    ("status.files", "파일 서버 {addr}"),
    ("status.xmpp", "XMPP {port} · 연결 {count}"),
    ("status.xmpp_tls_off", "XMPP {port} · TLS 꺼짐 · 연결 {count}"),
    ("status.more_urls", "{url} 외 {count}개"),
    ("status.devices", "장비 {count}대"),
    ("status.devices_one", "장비 {count}대"),
    ("error.in_use", "ACS 시작 실패 · {addr}({server})를 다른 프로그램이 쓰는 중. ACS 설정에서 포트를 바꿔 주세요"),
    ("error.permission", "ACS 시작 실패 · {addr}({server})를 열 권한이 없음. ACS 설정에서 다른 포트로 바꿔 주세요"),
    ("error.server_files", "파일 서버"),
    ("error.server_xmpp", "XMPP 서버"),
    (
        "error.not_available",
        "ACS 시작 실패 · {addr} 주소가 이 PC에 없음. 받을 주소를 0.0.0.0이나 이 PC 주소로 바꿔 주세요",
    ),
    ("error.other", "ACS 시작 실패 · {addr} · {detail}"),
    ("error.config", "ACS 시작 실패 · ACS 설정을 확인해 주세요"),
    ("error.tls", "ACS 시작 실패 · 인증서를 만들지 못함 · {detail}"),
    ("error.save_settings", "설정 저장 실패 · {detail}"),
    ("error.restart_saved_off", "설정은 저장됨, ACS는 꺼짐"),
    (
        "error.settings_unreadable",
        "설정 파일을 읽지 못해 기본값을 씁니다. 원래 파일은 settings.json.bad로 남겼습니다 · {detail}",
    ),
    ("error.regenerate_ca", "CA를 다시 만들지 못함 · {detail}"),
];

const EN: &[(&str, &str)] = &[
    ("acs.btn_start", "Start ACS"),
    ("acs.start_tip", "Turn the ACS on so that devices can send their Inform"),
    ("acs.start_blocked", "ACS settings: {why}"),
    ("acs.btn_stop", "Stop ACS"),
    ("acs.stop_tip", "Turn the ACS off. Open sessions end"),
    ("acs.btn_settings", "ACS settings"),
    ("acs.settings_tip", "Bind address, port, device login"),
    ("acs.btn_clear", "Clear device list"),
    ("acs.clear_tip", "Remove every device from the list. A device comes back with its next Inform"),
    ("acs.clear_empty_tip", "The list has no devices"),
    ("status.off", "ACS off"),
    ("status.listening", "ACS listening"),
    ("status.no_login", "No login"),
    ("status.files", "File server {addr}"),
    ("status.xmpp", "XMPP {port} · {count} connected"),
    ("status.xmpp_tls_off", "XMPP {port} · TLS off · {count} connected"),
    ("status.more_urls", "{url} and {count} more"),
    ("status.devices", "{count} devices"),
    ("status.devices_one", "{count} device"),
    (
        "error.in_use",
        "ACS failed to start · another program is using {addr} ({server}). Change the port in ACS settings",
    ),
    (
        "error.permission",
        "ACS failed to start · no permission to open {addr} ({server}). Choose another port in ACS settings",
    ),
    ("error.server_files", "file server"),
    ("error.server_xmpp", "XMPP server"),
    (
        "error.not_available",
        "ACS failed to start · {addr} is not an address of this PC. Change the bind address to 0.0.0.0 or an address of this PC",
    ),
    ("error.other", "ACS failed to start · {addr} · {detail}"),
    ("error.config", "ACS failed to start · check the ACS settings"),
    ("error.tls", "ACS failed to start · the certificate could not be made · {detail}"),
    ("error.save_settings", "Settings not saved · {detail}"),
    ("error.restart_saved_off", "settings saved, ACS off"),
    (
        "error.settings_unreadable",
        "The settings file could not be read; the defaults are in use. The file is kept as settings.json.bad · {detail}",
    ),
    ("error.regenerate_ca", "CA not regenerated · {detail}"),
];
