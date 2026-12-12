//! The main window: the toolbar (language, about) and the empty device list. GLOSSARY: G-12
//! "정보 / About", G-32 "언어 / Language".

use super::Area;

pub const AREA: Area = Area { name: "window", prefixes: &["window."], ko: KO, en: EN };

const KO: &[(&str, &str)] = &[
    ("window.lang", "언어"),
    ("window.lang_tip", "화면 언어를 바꿉니다"),
    ("window.lang_ko", "한국어"),
    ("window.btn_about", "정보"),
    ("window.about_tip", "ACSWorker 정보"),
    ("window.empty", "아직 장비가 없습니다"),
    ("window.empty_failed", "ACS를 시작하지 못했습니다. 이유는 아래 상태줄에 있습니다."),
    ("window.empty_login", "장비 로그인: {method}, 사용자 이름 {user} (장비의 ManagementServer.Username·Password)"),
    (
        "window.empty_firewall",
        "장비가 나오지 않으면 Windows 방화벽이 ACSWorker를 허용하는지, 이 PC의 네트워크 프로필이 개인 네트워크인지 확인해 주세요.",
    ),
    ("window.empty_hint_url", "장비의 ManagementServer.URL을 아래 주소로 맞추면 Inform이 여기에 나옵니다."),
    (
        "window.empty_hint_urls",
        "장비의 ManagementServer.URL을 아래 주소 가운데 장비가 닿는 인터페이스의 주소로 맞추면 Inform이 여기에 나옵니다.",
    ),
    ("window.empty_hint_xmpp", "XMPP를 쓰는 장비에는 XMPP 서버로 같은 인터페이스의 아래 주소를 넣습니다."),
    (
        "window.loopback_warning",
        "받을 주소가 127.0.0.1이라 이 PC 안의 프로그램만 연결할 수 있습니다. 다른 장비를 붙이려면 ACS 설정에서 받을 주소를 0.0.0.0으로 바꿔 주세요.",
    ),
];

const EN: &[(&str, &str)] = &[
    ("window.lang", "Language"),
    ("window.lang_tip", "Change the language of the screens"),
    ("window.lang_ko", "한국어"),
    ("window.btn_about", "About"),
    ("window.about_tip", "About ACSWorker"),
    ("window.empty", "No devices yet"),
    ("window.empty_failed", "The ACS did not start. The status line below says why."),
    (
        "window.empty_login",
        "Device login: {method}, username {user} (the device's ManagementServer.Username and Password)",
    ),
    (
        "window.empty_firewall",
        "If no device shows, check that Windows Firewall allows ACSWorker and that this PC's network profile is Private.",
    ),
    (
        "window.empty_hint_url",
        "Set the device's ManagementServer.URL to the address below; its Inform then shows here.",
    ),
    (
        "window.empty_hint_urls",
        "Set the device's ManagementServer.URL to the address below on the interface the device can reach; its Inform then shows here.",
    ),
    (
        "window.empty_hint_xmpp",
        "A device that uses XMPP takes the address below on the same interface as its XMPP server.",
    ),
    (
        "window.loopback_warning",
        "The bind address is 127.0.0.1, so only programs on this PC can connect. To connect other devices, set the bind address to 0.0.0.0 in ACS settings.",
    ),
];
