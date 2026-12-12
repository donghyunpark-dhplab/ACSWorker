//! The About window (G-12 "ACSWorker 정보") and its rows: third-party licences (G-33 "서드파티
//! 라이선스") and the notice of Dhonomos, whose parts the app uses (Apache-2.0 section 4(d)). The
//! licence, website, e-mail and the notice text itself are the same in both languages and are in
//! `crate::about`.

use super::Area;

pub const AREA: Area = Area { name: "about", prefixes: &["about."], ko: KO, en: EN };

const KO: &[(&str, &str)] = &[
    ("about.title", "ACSWorker 정보"),
    ("about.version", "버전 {version}"),
    ("about.tagline", "책상 위 장비의 TR-069(CWMP) 동작을 내장 ACS로 시험합니다."),
    ("about.license", "라이선스"),
    ("about.copyright", "저작권"),
    ("about.website", "웹사이트"),
    ("about.support", "문의"),
    ("about.third_party", "서드파티 라이선스"),
    ("about.btn_open_file", "열기"),
    ("about.notices_missing_tip", "THIRD-PARTY-NOTICES.txt를 찾지 못해 열 수 없습니다"),
    ("about.dhonomos_text", "Dhonomos 오픈소스 프로젝트의 부품을 Apache-2.0 라이선스로 씁니다."),
    ("about.notice_fold", "NOTICE 전문"),
];

const EN: &[(&str, &str)] = &[
    ("about.title", "About ACSWorker"),
    ("about.version", "Version {version}"),
    ("about.tagline", "Test the TR-069 (CWMP) client of a device on your desk with a built-in ACS."),
    ("about.license", "License"),
    ("about.copyright", "Copyright"),
    ("about.website", "Website"),
    ("about.support", "Support"),
    ("about.third_party", "Third-party licenses"),
    ("about.btn_open_file", "Open"),
    ("about.notices_missing_tip", "THIRD-PARTY-NOTICES.txt was not found, so it cannot be opened"),
    ("about.dhonomos_text", "Uses parts of the Dhonomos open-source project under the Apache-2.0 license."),
    ("about.notice_fold", "Full NOTICE"),
];
