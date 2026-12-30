use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Text that must never end up in logs or error messages.
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub(crate) fn text(&self) -> &str {
        &self.0
    }
}

impl<T: Into<String>> From<T> for Secret {
    fn from(text: T) -> Self {
        Self(text.into())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(hidden)")
    }
}

/// Everything needed to open a database.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    /// A `postgres://`, `mysql://`, `mariadb://`, `sqlite://`, `mongodb://` or
    /// `mongodb+srv://` link.
    pub link: Secret,
    /// Used instead of a password in the link.
    #[serde(default)]
    pub password: Option<Secret>,
    pub place: Place,
}

/// Where the database is.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// This computer.
    Local,
    /// Reached directly, always encrypted.
    Online(Ssl),
    /// Reached through an SSH server. The link's host is as that server sees it.
    Ssh {
        server: Ssh,
        /// Without this, traffic between the SSH server and the database is not encrypted.
        #[serde(default)]
        ssl: Option<Ssl>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ssl {
    /// Make sure this is really the right server. When off, the connection is
    /// encrypted, but someone in between could pretend to be the server.
    pub check: bool,
    /// CA certificate to trust instead of the public ones.
    pub ca: Option<PathBuf>,
    /// Client certificate, for servers that ask for one.
    pub cert: Option<PathBuf>,
    /// Key of the client certificate, if it is not in the same file.
    pub key: Option<PathBuf>,
}

impl Default for Ssl {
    fn default() -> Self {
        Self { check: true, ca: None, cert: None, key: None }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssh {
    /// `user@host` or `user@host:port`.
    pub server: String,
    pub sign_in: SignIn,
    /// Another SSH server to pass through first, with the same sign-in.
    #[serde(default)]
    pub jump: Option<String>,
    /// Fingerprints the person has just approved, after `Error::UnknownSshServer`.
    #[serde(default)]
    pub trust: Vec<String>,
    /// Defaults to `~/.ssh/known_hosts`.
    #[serde(default)]
    pub known_hosts: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignIn {
    Key {
        file: PathBuf,
        #[serde(default)]
        passphrase: Option<Secret>,
    },
    Password(Secret),
    Agent {
        /// Defaults to the agent in `SSH_AUTH_SOCK`, or to the one that comes with Windows.
        #[serde(default)]
        socket: Option<PathBuf>,
    },
}

/// Replaces a leading `~/` with the home folder.
pub(crate) fn expand(path: &std::path::Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path.to_owned(),
    }
}

/// Reads the `%41` parts of a link.
pub(crate) fn decode(text: &str) -> Result<String> {
    let bad = || Error::BadLink("a % in it isn't followed by two hex digits; write % itself as %25".into());
    let mut out = vec![];
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let mut digit = || bytes.next().and_then(|b| char::from(b).to_digit(16)).ok_or_else(bad);
            (digit()? * 16 + digit()?) as u8
        } else {
            b
        });
    }
    String::from_utf8(out).map_err(|_| bad())
}

/// Writes a path so that a link can hold it.
pub(crate) fn encode(path: &str) -> String {
    path.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b.into());
        } else {
            out += &format!("%{b:02X}");
        }
        out
    })
}

/// An SSH server's address, split up.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Address {
    pub user: String,
    pub host: String,
    pub port: u16,
}

impl Address {
    pub fn parse(text: &str) -> Result<Self> {
        let bad = || Error::BadSshAddress(text.to_owned());
        let (user, place) = text.trim().rsplit_once('@').ok_or_else(bad)?;
        let (host, port) = if let Some(rest) = place.strip_prefix('[') {
            let (host, after) = rest.split_once(']').ok_or_else(bad)?;
            (host, if after.is_empty() { None } else { Some(after.strip_prefix(':').ok_or_else(bad)?) })
        } else if place.matches(':').count() > 1 {
            (place, None) // a bare IPv6 address
        } else {
            place.split_once(':').map_or((place, None), |(h, p)| (h, Some(p)))
        };
        let port = port.map_or(Ok(22), str::parse).map_err(|_| bad())?;
        // A user name may hold a password by mistake; don't accept or repeat it.
        if user.contains(':') {
            return Err(Error::BadSshAddress(place.to_owned()));
        }
        if user.is_empty() || host.is_empty() || port == 0 || host.contains(char::is_whitespace) {
            return Err(bad());
        }
        Ok(Self { user: user.to_owned(), host: host.to_lowercase(), port })
    }
}

/// Without the user name.
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ssh_addresses() {
        let ok = |t: &str| Address::parse(t).map(|a| (a.user, a.host, a.port)).unwrap();
        assert_eq!(ok("me@Gate.example"), ("me".into(), "gate.example".into(), 22));
        assert_eq!(ok("me@gate.example:2222"), ("me".into(), "gate.example".into(), 2222));
        assert_eq!(ok("a@b@gate.example"), ("a@b".into(), "gate.example".into(), 22));
        assert_eq!(ok("me@[::1]:2222"), ("me".into(), "::1".into(), 2222));
        assert_eq!(ok("me@::1"), ("me".into(), "::1".into(), 22));
        for bad in ["gate.example", "@gate", "me@", "me@gate:x", "me@gate:0", "me@gate:99999", "me@[::1]22"] {
            assert!(matches!(Address::parse(bad), Err(Error::BadSshAddress(_))), "{bad}");
        }
        let Err(e) = Address::parse("me:hunter2@gate") else { panic!() };
        assert!(!e.to_string().contains("hunter2"));
    }

    #[test]
    fn writes_paths_into_links_and_back() {
        let path = "/a b/ü%?#.db";
        assert_eq!(encode(path), "/a%20b/%C3%BC%25%3F%23.db");
        assert_eq!(decode(&encode(path)).unwrap(), path);
        assert!(decode("100%").is_err() && decode("%zz").is_err());
    }

    #[test]
    fn reads_the_form_and_hides_secrets() {
        let c: Connection = serde_json::from_value(serde_json::json!({
            "link": "postgres://u:secret1@db/shop", "password": "secret2",
            "place": {"ssh": {"server": {"server": "me@gate",
                "sign_in": {"key": {"file": "~/.ssh/id_rsa", "passphrase": "secret3"}}}, "ssl": {}}}
        }))
        .unwrap();
        assert!(!format!("{c:?}").contains("secret"));
        let Place::Ssh { ssl: Some(ssl), .. } = c.place else { panic!() };
        assert!(ssl.check, "checking the certificate is the default");
    }
}
