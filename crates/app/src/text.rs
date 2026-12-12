//! Texts that are the same in both languages (the product name, protocol names): not in the
//! dictionary (see `i18n.rs`).

pub const PRODUCT: &str = "ACSWorker";
/// The server itself (TR-069 name), e.g. the server a start error is about.
pub const ACS: &str = "ACS";
/// The language's own name in the language switch: the same on Korean and English screens. The
/// Korean name is Hangul, so it is in the dictionary (`window.lang_ko`); this is the English one.
pub const LANG_EN_NAME: &str = "English";
/// The open-source project whose parts the app uses (its notice is in the about window).
pub const DHONOMOS: &str = "Dhonomos";
/// The login methods' names (HTTP authentication schemes), the same in both languages.
pub const BASIC: &str = "Basic";
pub const DIGEST: &str = "Digest";
/// The column of the manufacturer's IEEE OUI.
pub const OUI: &str = "OUI";
/// The ACS's protocols (A7).
pub const HTTP: &str = "HTTP";
pub const HTTPS: &str = "HTTPS";
/// The TR-069 name of the ACS calling a device (G-150), also the button's text.
pub const CONNECTION_REQUEST: &str = "Connection Request";
/// The protocol of Connection Requests over XMPP (TR-069 Annex K), the device list's column.
pub const XMPP: &str = "XMPP";
