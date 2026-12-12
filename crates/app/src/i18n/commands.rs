//! The device commands, the factory reset question and the Download window (GLOSSARY
//! G-152 to G-165: Reboot is "다시 시작" in Korean and "Reboot" in English; English "restart" is
//! only for the ACS itself, G-157; the
//! Connection Request account has its own name, apart from G-148; TR-069 names in English, G-150).

use super::Area;

pub const AREA: Area = Area { name: "commands", prefixes: &["cmd.", "reset.", "download."], ko: KO, en: EN };

const KO: &[(&str, &str)] = &[
    ("cmd.cr_tip", "지금 장비를 불러 세션을 열게 합니다(장비의 ConnectionRequestURL로)"),
    ("cmd.acs_off_tip", "ACS를 시작하면 쓸 수 있습니다"),
    ("cmd.btn_restart", "다시 시작"),
    ("cmd.restart_tip", "장비를 다시 시작합니다(Reboot). 장비가 다음에 연결할 때 보냅니다"),
    ("cmd.btn_factory_reset", "공장 초기화"),
    ("cmd.factory_reset_tip", "장비 설정을 공장 값으로 되돌립니다(FactoryReset). 보내기 전에 확인합니다"),
    ("cmd.btn_download", "파일 내려보내기"),
    ("cmd.download_tip", "파일 서버의 파일을 장비가 받아 적용하게 합니다(Download)"),
    ("cmd.files_off_tip", "ACS 설정에서 파일 폴더를 정하고 ACS를 시작하면 쓸 수 있습니다"),
    ("cmd.cr_sending", "보내는 중"),
    ("cmd.cr_accepted", "받아들임, 장비가 세션을 엽니다"),
    ("cmd.cr_no_url", "장비가 ConnectionRequestURL을 보내지 않았음"),
    ("cmd.cr_invalid_url", "맞지 않는 주소 {url}"),
    ("cmd.cr_connect", "연결하지 못함 {detail}"),
    ("cmd.cr_timeout", "5초 안에 답이 없음"),
    ("cmd.cr_unauthorized", "장비가 Connection Request 사용자 이름이나 비밀번호를 받지 않음"),
    ("cmd.cr_status", "HTTP {code} 응답"),
    ("cmd.cr_other", "실패 {detail}"),
    ("cmd.cr_xmpp_gone", "XMPP 연결이 끊겨 답을 받지 못함"),
    ("cmd.cr_stopped", "답을 받기 전에 ACS가 꺼지거나 다시 시작함"),
    ("reset.title", "공장 초기화"),
    (
        "reset.text",
        "장비의 설정이 모두 공장 값으로 돌아갑니다. 장비의 ACS 주소(ManagementServer.URL)도 지워져 이 ACS로 다시 오지 않을 수 있고, 되돌릴 수 없습니다. 장비가 다음에 연결할 때 FactoryReset으로 보냅니다.",
    ),
    ("reset.btn_reset", "초기화"),
    ("download.title", "파일 내려보내기"),
    ("download.file", "파일"),
    ("download.file_type", "파일 종류"),
    ("download.no_files", "파일 폴더에 내줄 파일이 없습니다."),
    ("download.folder_unreadable", "파일 폴더를 읽지 못합니다. ACS 설정에서 폴더를 확인해 주세요 · {detail}"),
    ("download.file_line", "{name} \u{b7} {size}바이트"),
    ("download.hint", "장비가 다음에 연결할 때 Download로 보냅니다. 장비는 이 PC의 파일 서버에서 파일을 받습니다."),
    ("download.choose_tip", "파일을 고르세요"),
    ("download.btn_next", "다음"),
    (
        "download.confirm_text",
        "장비가 {url}에서 {file} 파일을 받아 적용합니다 ({type}). 펌웨어면 장비가 다시 시작하니, 그동안 장비의 전원을 끄지 마세요.",
    ),
    ("download.btn_send", "내려보내기"),
];

const EN: &[(&str, &str)] = &[
    ("cmd.cr_tip", "Call the device now so that it opens a session (at its ConnectionRequestURL)"),
    ("cmd.acs_off_tip", "Start the ACS first"),
    ("cmd.btn_restart", "Reboot"),
    ("cmd.restart_tip", "Reboot the device. Sent when the device next connects"),
    ("cmd.btn_factory_reset", "Factory reset"),
    (
        "cmd.factory_reset_tip",
        "Put the device's settings back to the factory values (FactoryReset). Asks before it is sent",
    ),
    ("cmd.btn_download", "Download file"),
    ("cmd.download_tip", "Have the device fetch a file of the file server and apply it (Download)"),
    ("cmd.files_off_tip", "Set a files folder in ACS settings and start the ACS first"),
    ("cmd.cr_sending", "sending"),
    ("cmd.cr_accepted", "accepted, the device opens a session"),
    ("cmd.cr_no_url", "the device sent no ConnectionRequestURL"),
    ("cmd.cr_invalid_url", "not a valid URL {url}"),
    ("cmd.cr_connect", "could not connect {detail}"),
    ("cmd.cr_timeout", "no answer within 5 s"),
    ("cmd.cr_unauthorized", "the device refused the Connection Request username or password"),
    ("cmd.cr_status", "HTTP {code} answer"),
    ("cmd.cr_other", "failed {detail}"),
    ("cmd.cr_xmpp_gone", "failed the XMPP connection ended before the answer"),
    ("cmd.cr_stopped", "the ACS stopped or restarted before the answer"),
    ("reset.title", "Factory reset"),
    (
        "reset.text",
        "Every setting of the device goes back to its factory value. Its ACS address (ManagementServer.URL) is cleared too, so it may not come back to this ACS, and this cannot be undone. Sent as FactoryReset when the device next connects.",
    ),
    ("reset.btn_reset", "Reset"),
    ("download.title", "Download file"),
    ("download.file", "File"),
    ("download.file_type", "File type"),
    ("download.no_files", "The files folder has no file to serve."),
    ("download.folder_unreadable", "The files folder cannot be read. Check the folder in ACS settings · {detail}"),
    ("download.file_line", "{name} \u{b7} {size} bytes"),
    (
        "download.hint",
        "Sent as Download when the device next connects. The device fetches the file from this PC's file server.",
    ),
    ("download.choose_tip", "Choose a file"),
    ("download.btn_next", "Next"),
    (
        "download.confirm_text",
        "The device will fetch {file} from {url} and apply it ({type}). A firmware image reboots the device: do not turn its power off meanwhile.",
    ),
    ("download.btn_send", "Download"),
];
