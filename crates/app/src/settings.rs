//! The settings file: `settings.json` in the user's config folder (`%APPDATA%\ACSWorker` on
//! Windows, `~/.config/ACSWorker` on Linux). The language and the ACS settings without the
//! password: passwords are never written to disk (series rule), so it is typed again after a
//! start.

use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use acs_core::{AcsConfig, Auth};
use serde::{Deserialize, Serialize};

use crate::i18n::Lang;

/// The config folder's name.
const APP_DIR: &str = "ACSWorker";
pub const FILE_NAME: &str = "settings.json";
/// Names a config folder for a test or demo run instead of the user's own.
pub const CONFIG_DIR_ENV: &str = "ACSWORKER_CONFIG_DIR";

pub fn config_dir() -> PathBuf {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = env(CONFIG_DIR_ENV) {
        return dir;
    }
    // The `dirs` crate would do the same, but it pulls in an MPL-2.0 crate (option-ext), which
    // the licence policy of the notices generator does not allow.
    let base = if cfg!(windows) {
        env("APPDATA")
    } else {
        env("XDG_CONFIG_HOME").filter(|p| p.is_absolute()).or_else(|| env("HOME").map(|h| h.join(".config")))
    };
    base.unwrap_or_else(std::env::temp_dir).join(APP_DIR)
}

/// What is kept between runs. Unknown or missing fields take their defaults, so an older or
/// newer file still loads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `None`: follow the OS language.
    pub lang: Option<LangSetting>,
    pub acs: AcsSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangSetting {
    Ko,
    En,
}

impl From<LangSetting> for Lang {
    fn from(l: LangSetting) -> Lang {
        match l {
            LangSetting::Ko => Lang::Ko,
            LangSetting::En => Lang::En,
        }
    }
}

impl From<Lang> for LangSetting {
    fn from(l: Lang) -> LangSetting {
        match l {
            Lang::Ko => LangSetting::Ko,
            Lang::En => LangSetting::En,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthSetting {
    None,
    Basic,
    Digest,
}

/// The ACS settings as stored: no passwords.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AcsSettings {
    pub bind: IpAddr,
    pub port: u16,
    pub auth: AuthSetting,
    pub username: String,
    pub cr_username: String,
    pub file_port: u16,
    pub files_dir: Option<PathBuf>,
    pub https: bool,
    pub xmpp: bool,
    pub xmpp_port: u16,
    pub xmpp_domain: String,
    pub xmpp_tls: bool,
}

impl Default for AcsSettings {
    fn default() -> Self {
        AcsSettings::from_config(&AcsConfig::default())
    }
}

impl AcsSettings {
    pub fn from_config(c: &AcsConfig) -> Self {
        let auth = match c.auth {
            Auth::None => AuthSetting::None,
            Auth::Basic => AuthSetting::Basic,
            Auth::Digest => AuthSetting::Digest,
        };
        AcsSettings {
            bind: c.bind,
            port: c.port,
            auth,
            username: c.username.clone(),
            cr_username: c.cr_username.clone(),
            file_port: c.file_port,
            files_dir: c.files_dir.clone(),
            https: c.https,
            xmpp: c.xmpp,
            xmpp_port: c.xmpp_port,
            xmpp_domain: c.xmpp_domain.clone(),
            xmpp_tls: c.xmpp_tls,
        }
    }

    /// The ACS settings with empty passwords.
    pub fn to_config(&self) -> AcsConfig {
        let auth = match self.auth {
            AuthSetting::None => Auth::None,
            AuthSetting::Basic => Auth::Basic,
            AuthSetting::Digest => Auth::Digest,
        };
        AcsConfig {
            bind: self.bind,
            port: self.port,
            auth,
            username: self.username.clone(),
            password: String::new(),
            cr_username: self.cr_username.clone(),
            cr_password: String::new(),
            file_port: self.file_port,
            files_dir: self.files_dir.clone(),
            https: self.https,
            tls_dir: None,
            xmpp: self.xmpp,
            xmpp_port: self.xmpp_port,
            xmpp_domain: self.xmpp_domain.clone(),
            xmpp_password: String::new(),
            xmpp_tls: self.xmpp_tls,
        }
    }
}

impl Settings {
    /// The file in `dir`; defaults when it is missing or cannot be read (logged).
    #[cfg(test)]
    pub fn load(dir: &Path) -> Settings {
        Settings::load_checked(dir).0
    }

    /// As [`Settings::load`], and why the file could not be read, for the user (N-V3): a file
    /// that is there but unreadable is kept beside as `settings.json.bad` before the next save
    /// writes the defaults over it. A missing file is not a problem (first start).
    pub fn load_checked(dir: &Path) -> (Settings, Option<String>) {
        let path = dir.join(FILE_NAME);
        let why = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(settings) => return (settings, None),
                Err(e) => e.to_string(),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Settings::default(), None),
            Err(e) => e.to_string(),
        };
        log::warn!("{}: {why}; using the defaults", path.display());
        let bad = dir.join(format!("{FILE_NAME}.bad"));
        let _ = std::fs::copy(&path, &bad);
        (Settings::default(), Some(format!("{}: {why}", path.display())))
    }

    /// Writes the file in `dir` (made if missing), through a temporary file so that a crash
    /// never leaves half a file.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = dir.join(format!("{FILE_NAME}.tmp"));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, dir.join(FILE_NAME))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("acsworker-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// N-V3: a file that is there but cannot be read is told and kept as settings.json.bad.
    #[test]
    fn an_unreadable_file_is_told_and_kept() {
        let dir = temp_dir("unreadable");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Settings::load_checked(&dir).1, None, "missing: first start, no problem");
        std::fs::write(dir.join(FILE_NAME), r#"{"acs":{"port":70000}}"#).unwrap();
        let (settings, why) = Settings::load_checked(&dir);
        assert_eq!(settings, Settings::default());
        assert!(why.is_some());
        assert!(dir.join(format!("{FILE_NAME}.bad")).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_round_trip_without_the_password() {
        let dir = temp_dir("round-trip");
        let config = AcsConfig {
            port: 7600,
            auth: Auth::Basic,
            username: "cpe".into(),
            password: "secret".into(),
            cr_username: "cr".into(),
            cr_password: "crpw".into(),
            xmpp: true,
            xmpp_domain: "lab.test".into(),
            xmpp_password: "xmpppw".into(),
            ..AcsConfig::default()
        };
        let s = Settings { lang: Some(LangSetting::Ko), acs: AcsSettings::from_config(&config) };
        s.save(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(!text.contains("secret") && !text.contains("crpw") && !text.contains("xmpppw"), "{text}");
        let back = Settings::load(&dir);
        assert_eq!(back, s);
        assert_eq!(
            back.acs.to_config(),
            AcsConfig { password: String::new(), cr_password: String::new(), xmpp_password: String::new(), ..config }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let dir = temp_dir("broken");
        assert_eq!(Settings::load(&dir), Settings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE_NAME), "{ not json").unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        std::fs::write(dir.join(FILE_NAME), r#"{"lang":"en","future":1}"#).unwrap();
        assert_eq!(Settings::load(&dir).lang, Some(LangSetting::En));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
