//! Screen tests without a window: one egui pass per frame, clicks as raw pointer events. The ACS
//! runs for real on 127.0.0.1; a device is a raw HTTP POST of an Inform.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};

use super::*;
use crate::i18n::test_lang;
use crate::settings::LangSetting;

fn ctx() -> egui::Context {
    let ctx = egui::Context::default();
    worker_ui::fonts::install(&ctx, None);
    crate::theme::apply(&ctx);
    ctx
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 760.0))),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.show(ui));
    out.textures_delta.clear();
}

/// Moves there, presses and releases, then one more frame to settle.
fn click(ctx: &egui::Context, app: &mut App, at: Pos2) {
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    frame(ctx, app, vec![Event::PointerMoved(at), button(true)]);
    frame(ctx, app, vec![button(false)]);
    frame(ctx, app, vec![]);
}

/// A config folder of its own for each test.
fn config_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("acsworker-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The first frames lay the toolbar out (it measures its groups first).
fn started(name: &str) -> (egui::Context, App) {
    let ctx = ctx();
    let mut app = App::new(&ctx, config_dir(name));
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    (ctx, app)
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Settings that can start at once: 127.0.0.1, a free port, no login.
fn open_config() -> AcsConfig {
    AcsConfig { bind: "127.0.0.1".parse().unwrap(), port: free_port(), auth: Auth::None, ..AcsConfig::default() }
}

/// An Inform as a device sends it, on a new connection; returns the HTTP status line.
fn inform(addr: SocketAddr, serial: &str) -> String {
    let body = format!(
        r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:cwmp="urn:dslforum-org:cwmp-1-0"><soap:Header><cwmp:ID soap:mustUnderstand="1">1</cwmp:ID></soap:Header><soap:Body><cwmp:Inform><DeviceId><Manufacturer>Example Networks</Manufacturer><OUI>02ACE5</OUI><ProductClass>DemoGateway</ProductClass><SerialNumber>{serial}</SerialNumber></DeviceId><Event><EventStruct><EventCode>1 BOOT</EventCode><CommandKey></CommandKey></EventStruct></Event><MaxEnvelopes>1</MaxEnvelopes><CurrentTime>2026-12-10T00:00:00Z</CurrentTime><RetryCount>0</RetryCount><ParameterList></ParameterList></cwmp:Inform></soap:Body></soap:Envelope>"#
    );
    let mut s = TcpStream::connect(addr).unwrap();
    write!(s, "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        .unwrap();
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    answer.lines().next().unwrap_or_default().to_owned()
}

#[test]
fn the_language_switch_changes_every_screen_and_is_saved() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("lang");
    assert_eq!(app.last.lang_cells.len(), 2);
    let at = app.last.lang_cells[0].center();
    click(&ctx, &mut app, at);
    assert_eq!(i18n::current(), Lang::Ko);
    assert_eq!(t("window.btn_about"), "\u{c815}\u{bcf4}");
    assert_eq!(Settings::load(&app.config_dir).lang, Some(LangSetting::Ko));
    let at = app.last.lang_cells[1].center();
    click(&ctx, &mut app, at);
    assert_eq!(i18n::current(), Lang::En);
}

#[test]
fn about_opens_from_the_toolbar() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("about");
    assert!(!about::is_open(&ctx));
    let at = app.last.about_button.expect("about button drawn").center();
    click(&ctx, &mut app, at);
    assert!(about::is_open(&ctx));
}

#[test]
fn the_toolbar_fits_in_one_row_in_both_languages() {
    for lang in [Lang::Ko, Lang::En] {
        let _lang = test_lang(lang);
        let (_ctx, app) = started("toolbar");
        let start = app.last.start_button.unwrap();
        let about = app.last.about_button.unwrap();
        assert!((start.center().y - about.center().y).abs() < 2.0, "{lang:?}");
        assert!(app.last.lang_cells[1].right() < about.left(), "{lang:?}");
    }
}

#[test]
fn start_waits_for_the_password_of_this_run() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("no-password");
    // The default asks for Digest; no username or password yet.
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
    assert!(app.listening().is_none());
    assert_eq!(app.last.status, "ACS off \u{b7} 0 devices");
}

#[test]
fn a_device_appears_after_its_inform_and_the_list_clears() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("inform");
    app.apply_settings(open_config());
    frame(&ctx, &mut app, vec![]);
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
    let addr = app.listening().expect("listening");
    assert_eq!(app.last.status, format!("ACS listening \u{b7} http://{addr}/ \u{b7} No login \u{b7} 0 devices"));

    assert!(inform(addr, "ACSW-DEMO-0001").starts_with("HTTP/1.1 200"));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.devices().snapshot().1.len(), 1);
    let table = app.last.table.as_ref().expect("table drawn");
    assert_eq!((table.headings.len(), table.rows.len()), (7, 1));
    assert!(app.last.status.ends_with("1 device"), "{}", app.last.status);

    // Settings were saved without a password, and a stop frees the port.
    let saved = Settings::load(&app.config_dir);
    assert_eq!(saved.acs.port, addr.port());
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
    assert!(app.listening().is_none());
    assert!(std::net::TcpListener::bind(addr).is_ok());
    app.devices().clear();
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.last.status, "ACS off \u{b7} 0 devices");
}

#[test]
fn a_port_in_use_is_told_in_the_status_line() {
    let _lang = test_lang(Lang::En);
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let (ctx, mut app) = started("in-use");
    app.apply_settings(AcsConfig { port, ..open_config() });
    frame(&ctx, &mut app, vec![]);
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
    assert!(app.listening().is_none());
    assert_eq!(
        app.last.status,
        format!(
            "ACS failed to start \u{b7} another program is using 127.0.0.1:{port} (ACS). Change the port in ACS settings"
        )
    );
}

#[test]
fn read_all_queues_names_and_values_for_the_selected_device() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("read-all");
    app.apply_settings(open_config());
    frame(&ctx, &mut app, vec![]);
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
    let addr = app.listening().expect("listening");
    assert!(inform(addr, "ACSW-DEMO-0001").starts_with("HTTP/1.1 200"));
    // The only device is selected by itself; its panel needs a frame to lay out its buttons.
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    let panel = app.last.params.as_ref().expect("parameter panel drawn");
    let at = panel.read_all.unwrap().center();
    click(&ctx, &mut app, at);

    let key = app.devices().snapshot().1[0].key.clone();
    let jobs = app.devices().jobs(&key);
    let methods: Vec<&str> = jobs.iter().map(|j| j.request.method()).collect();
    assert_eq!(methods, ["GetParameterNames", "GetParameterValues"]);
    let lines = &app.last.params.as_ref().unwrap().jobs;
    assert_eq!(lines[0], "GetParameterNames \u{b7} Device. \u{b7} Waiting to be sent");
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
}

#[test]
fn factory_reset_is_asked_first_and_escape_sends_nothing() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("reset");
    app.apply_settings(open_config());
    frame(&ctx, &mut app, vec![]);
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
    let addr = app.listening().expect("listening");
    assert!(inform(addr, "ACSW-DEMO-0001").starts_with("HTTP/1.1 200"));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    let key = app.devices().snapshot().1[0].key.clone();
    let reset = app.last.commands.as_ref().expect("command row").reset.unwrap().center();

    click(&ctx, &mut app, reset);
    assert!(app.ask.is_some(), "asked first");
    let escape = |pressed| Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::default(),
    };
    frame(&ctx, &mut app, vec![escape(true)]);
    frame(&ctx, &mut app, vec![escape(false)]);
    assert!(app.ask.is_none());
    assert!(app.devices().jobs(&key).is_empty(), "nothing sent");

    click(&ctx, &mut app, reset);
    frame(&ctx, &mut app, vec![]);
    let yes = app.last.confirm_primary.unwrap().center();
    click(&ctx, &mut app, yes);
    let methods: Vec<&str> = app.devices().jobs(&key).iter().map(|j| j.request.method()).collect();
    assert_eq!(methods, ["FactoryReset"]);
    let at = app.last.start_button.unwrap().center();
    click(&ctx, &mut app, at);
}

/// On 0.0.0.0 every interface's URL is a line of its own, named; the status shows the first and
/// how many more (interfaces as the OS might give them, documentation addresses).
#[test]
fn device_urls_are_named_by_their_interface() {
    let _lang = test_lang(Lang::En);
    let wired = ("http://192.0.2.184:7547/".to_owned(), Some("Ethernet".to_owned()));
    assert_eq!(url_line(&wired), "http://192.0.2.184:7547/  (Ethernet)");
    assert_eq!(url_line(&("http://127.0.0.1:7547/".to_owned(), None)), "http://127.0.0.1:7547/");
    assert_eq!(
        tf("status.more_urls", &[("url", &url_line(&wired)), ("count", "1")]),
        "http://192.0.2.184:7547/  (Ethernet) and 1 more"
    );
}

/// C5: when the settings cannot be written while the ACS runs, the restart does not hide it.
#[test]
fn a_failed_save_is_told_after_the_restart() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("save-fails");
    app.apply_settings(open_config());
    app.start();
    assert!(app.listening().is_some());
    // A file where the config folder should be: the write fails.
    let blocked = config_dir("save-fails-file");
    std::fs::write(&blocked, b"x").unwrap();
    app.config_dir = blocked.clone();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    app.apply_settings(AcsConfig { port, ..open_config() });
    frame(&ctx, &mut app, vec![]);
    assert!(app.listening().is_some());
    assert!(app.last.status.starts_with("Settings not saved"), "{}", app.last.status);
    app.stop();
    let _ = std::fs::remove_file(&blocked);
}

/// The same settings again: no write and no restart (open sessions go on).
#[test]
fn the_same_settings_do_not_restart() {
    let _lang = test_lang(Lang::En);
    let (ctx, mut app) = started("same");
    let config = open_config();
    app.apply_settings(config.clone());
    app.start();
    let at = app.listening();
    assert!(at.is_some());
    // Nothing is written for the same settings: the file taken away stays away.
    let file = app.config_dir.join(crate::settings::FILE_NAME);
    std::fs::remove_file(&file).unwrap();
    app.apply_settings(config);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.listening(), at);
    assert!(app.notice.is_none());
    assert!(!file.exists());
    app.stop();
}

/// C3: a new CA restarts an ACS that runs HTTPS or XMPP (with or without TLS), not a plain one.
#[test]
fn a_new_ca_restarts_https_and_xmpp() {
    let plain = AcsConfig::default();
    assert!(!uses_the_ca(&plain));
    assert!(uses_the_ca(&AcsConfig { https: true, ..plain.clone() }));
    assert!(uses_the_ca(&AcsConfig { xmpp: true, xmpp_tls: false, ..plain.clone() }));
    assert!(uses_the_ca(&AcsConfig { xmpp: true, ..plain }));
}

/// N1 (ASD1): after a failed write, the same settings are written again on [Save].
#[test]
fn the_same_settings_are_written_again_after_a_failed_write() {
    let _lang = test_lang(Lang::En);
    let (_ctx, mut app) = started("rewrite");
    let dir = app.config_dir.clone();
    let blocked = config_dir("rewrite-file");
    std::fs::write(&blocked, b"x").unwrap();
    app.config_dir = blocked.clone();
    let config = AcsConfig { tls_dir: Some(blocked.join(TLS_DIR)), ..open_config() };
    app.apply_settings(config.clone());
    assert!(matches!(app.notice, Some(Notice::Save(_))));
    app.config_dir = dir.clone();
    app.config.tls_dir = Some(dir.join(TLS_DIR));
    let again = AcsConfig { tls_dir: Some(dir.join(TLS_DIR)), ..config };
    app.config = again.clone();
    app.apply_settings(again);
    assert!(app.notice.is_none());
    assert!(dir.join(crate::settings::FILE_NAME).is_file());
    let _ = std::fs::remove_file(&blocked);
}

/// SRF-2: behind an open card the scrim is the only shade, once. The panels (toolbar, status bar,
/// device area) keep opaque fills while their content is disabled; a root `Ui` disabled before
/// them drew the fills half transparent, and the window behind the card far darker.
#[test]
fn the_scrim_is_the_only_shade_behind_an_open_card() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let (ctx, mut app) = started(&format!("scrim-{theme:?}"));
        ctx.set_theme(theme);
        app.open_settings();
        let mut out = None;
        // Enough passes for the scrim's fade-in to end.
        for _ in 0..60 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 760.0))),
                ..Default::default()
            };
            let mut o = ctx.run_ui(input, |ui| app.show(ui));
            o.textures_delta.clear();
            out = Some(o);
        }
        fn walk(s: &egui::Shape, found: &mut Vec<egui::Color32>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
                egui::Shape::Rect(r) if r.rect.width() >= 1000.0 && r.rect.height() >= 30.0 => found.push(r.fill),
                _ => {}
            }
        }
        let mut large = Vec::new();
        for c in &out.unwrap().shapes {
            walk(&c.shape, &mut large);
        }
        let scrim = worker_ui::card::scrim_color(&ctx);
        assert_eq!(large.iter().filter(|c| **c == scrim).count(), 1, "{theme:?}: one scrim: {large:?}");
        let panels: Vec<_> = large.iter().filter(|c| **c != scrim).collect();
        assert!(panels.len() >= 3, "{theme:?}: toolbar, status bar, device area: {large:?}");
        assert!(panels.iter().all(|c| c.a() == 255), "{theme:?}: opaque panel fills: {large:?}");
    }
}
