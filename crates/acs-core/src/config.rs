//! What the user sets for the ACS: where it listens, how a CPE logs in, how the ACS calls a CPE
//! (Connection Request) and what its file server serves (Download).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

/// The usual CWMP port of an ACS's HTTP listener.
pub const DEFAULT_PORT: u16 = 7547;
/// The built-in file server's port (Download URLs).
pub const DEFAULT_FILE_PORT: u16 = 7548;
/// The usual XMPP client port (RFC 6120), for Connection Requests over XMPP (TR-069 Annex K).
pub const DEFAULT_XMPP_PORT: u16 = 5222;
/// The XMPP domain a device logs in to when none is set: under `.test`, a name kept for tests
/// (RFC 2606), so it is no one else's.
pub const DEFAULT_XMPP_DOMAIN: &str = "acsworker.test";

/// How a CPE logs in to the ACS (TR-069 3.4.4: Basic or Digest; none for a quick try).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    None,
    Basic,
    Digest,
}

/// The ACS settings. The passwords are kept in memory only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcsConfig {
    /// The address to listen on: all addresses (`0.0.0.0`) by default.
    pub bind: IpAddr,
    pub port: u16,
    pub auth: Auth,
    /// The user name the CPE logs in with (its ManagementServer.Username).
    pub username: String,
    /// Its password (ManagementServer.Password).
    pub password: String,
    /// The account the ACS uses to call the CPE (its ManagementServer.ConnectionRequestUsername
    /// and ConnectionRequestPassword); empty when the CPE asks for none. The other way round from
    /// `username` (GLOSSARY G-148).
    pub cr_username: String,
    pub cr_password: String,
    /// The file server: its port, and the folder whose files it serves (`None`: no file server).
    pub file_port: u16,
    pub files_dir: Option<PathBuf>,
    /// HTTPS instead of HTTP (A7), with the test CA kept in `tls_dir`.
    pub https: bool,
    pub tls_dir: Option<PathBuf>,
    /// The built-in XMPP server (TR-069 Annex K): a device keeps a connection to it, and the ACS
    /// sends its Connection Requests over that connection. Always TLS (STARTTLS), with the test CA
    /// of `tls_dir`.
    pub xmpp: bool,
    pub xmpp_port: u16,
    /// The XMPP domain: a device logs in as `<its user name>@<domain>`.
    pub xmpp_domain: String,
    /// A password any device account may log in with, for a device set up by hand (empty: none).
    /// A device the ACS sets up gets a password of its own.
    pub xmpp_password: String,
    /// TLS between a device and the ACS on XMPP. Off (a test aid for a device that cannot trust
    /// the test CA): the device talks plain XMPP to this PC, and the ACS itself does the TLS that
    /// the Dhonomos server requires.
    pub xmpp_tls: bool,
}

impl Default for AcsConfig {
    fn default() -> Self {
        AcsConfig {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: DEFAULT_PORT,
            auth: Auth::Digest,
            username: String::new(),
            password: String::new(),
            cr_username: String::new(),
            cr_password: String::new(),
            file_port: DEFAULT_FILE_PORT,
            files_dir: None,
            https: false,
            tls_dir: None,
            xmpp: false,
            xmpp_port: DEFAULT_XMPP_PORT,
            xmpp_domain: DEFAULT_XMPP_DOMAIN.to_owned(),
            xmpp_password: String::new(),
            xmpp_tls: true,
        }
    }
}

/// A setting that keeps the ACS from starting. The UI words each kind (no text here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// Port 0 would pick a random port that the CPE does not know.
    PortZero,
    UsernameEmpty,
    /// Basic sends `user:password`, so the user name cannot hold a colon (RFC 7617).
    UsernameHasColon,
    PasswordEmpty,
    /// The file server cannot share the ACS's port, nor take port 0.
    FilePortTaken,
    /// The files folder is not a folder (missing, or a file).
    FilesDirMissing,
    /// The XMPP port is 0, or the ACS's or the file server's port.
    XmppPortTaken,
    /// The XMPP domain is not a host name (letters, digits, hyphens, dots).
    XmppDomainInvalid,
}

impl AcsConfig {
    pub fn addr(&self) -> SocketAddr {
        SocketAddr::new(self.bind, self.port)
    }

    /// Every problem, in the order of the fields. Empty = can start. Without login the user name
    /// and password are not looked at.
    pub fn problems(&self) -> Vec<ConfigError> {
        let mut out = Vec::new();
        if self.port == 0 {
            out.push(ConfigError::PortZero);
        }
        if self.auth != Auth::None {
            if self.username.is_empty() {
                out.push(ConfigError::UsernameEmpty);
            } else if self.username.contains(':') {
                out.push(ConfigError::UsernameHasColon);
            }
            if self.password.is_empty() {
                out.push(ConfigError::PasswordEmpty);
            }
        }
        if self.files_dir.is_some() && (self.file_port == 0 || self.file_port == self.port) {
            out.push(ConfigError::FilePortTaken);
        }
        if self.files_dir.as_ref().is_some_and(|d| !d.is_dir()) {
            out.push(ConfigError::FilesDirMissing);
        }
        if self.xmpp {
            let file_port = self.files_dir.is_some().then_some(self.file_port);
            if self.xmpp_port == 0 || self.xmpp_port == self.port || Some(self.xmpp_port) == file_port {
                out.push(ConfigError::XmppPortTaken);
            }
            if !is_domain(&self.xmpp_domain) {
                out.push(ConfigError::XmppDomainInvalid);
            }
        }
        out
    }
}

/// A host name: dot-separated labels of ASCII letters, digits and hyphens (not at a label's ends).
pub fn is_domain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(auth: Auth, user: &str, pass: &str) -> AcsConfig {
        AcsConfig { auth, username: user.into(), password: pass.into(), ..AcsConfig::default() }
    }

    #[test]
    fn login_fields_are_checked_only_with_login() {
        assert_eq!(with(Auth::None, "", "").problems(), []);
        assert_eq!(with(Auth::Digest, "cpe", "pw").problems(), []);
        assert_eq!(with(Auth::Digest, "", "").problems(), [ConfigError::UsernameEmpty, ConfigError::PasswordEmpty]);
        assert_eq!(with(Auth::Basic, "a:b", "pw").problems(), [ConfigError::UsernameHasColon]);
        let zero = AcsConfig { port: 0, ..with(Auth::None, "", "") };
        assert_eq!(zero.problems(), [ConfigError::PortZero]);
    }

    #[test]
    fn xmpp_needs_its_own_port_and_a_host_name() {
        let on = AcsConfig { xmpp: true, xmpp_password: "x".into(), ..with(Auth::None, "", "") };
        assert_eq!(on.problems(), []);
        assert_eq!(AcsConfig { xmpp_port: 7547, ..on.clone() }.problems(), [ConfigError::XmppPortTaken]);
        assert_eq!(AcsConfig { xmpp_port: 0, ..on.clone() }.problems(), [ConfigError::XmppPortTaken]);
        for bad in ["", "a..b", "-a.test", "a b", "a@b", "\u{d55c}.test"] {
            assert_eq!(
                AcsConfig { xmpp_domain: bad.into(), ..on.clone() }.problems(),
                [ConfigError::XmppDomainInvalid],
                "{bad}"
            );
        }
        // No password: the devices the ACS sets up have their own.
        assert_eq!(AcsConfig { xmpp_password: String::new(), ..on.clone() }.problems(), []);
        // Off: not looked at.
        assert_eq!(AcsConfig { xmpp: false, xmpp_port: 0, ..on }.problems(), []);
    }

    #[test]
    fn the_default_listens_everywhere_on_7547_with_digest() {
        let c = AcsConfig::default();
        assert_eq!(c.addr().to_string(), "0.0.0.0:7547");
        assert_eq!(c.auth, Auth::Digest);
    }
}
