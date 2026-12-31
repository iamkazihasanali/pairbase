use std::{fmt, io};

use tokio_postgres::error::SqlState;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a server could not be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    NoSuchHost,
    Refused,
    Slow,
    NoRoute,
    /// It was reached, but ended the conversation.
    HungUp,
    /// It was reached, but talks like something else.
    Strange,
    Other(String),
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSuchHost => "no server with this name was found",
            Self::Refused => "nothing is answering on this port",
            Self::Slow => "it took too long to answer",
            Self::NoRoute => "there is no way to it from this network",
            Self::HungUp => "it closed the connection",
            Self::Strange => "it doesn't answer like this kind of server",
            Self::Other(why) => why,
        })
    }
}

impl From<&io::Error> for Why {
    fn from(e: &io::Error) -> Self {
        use io::ErrorKind::*;
        match e.kind() {
            ConnectionRefused => Self::Refused,
            TimedOut => Self::Slow,
            HostUnreachable | NetworkUnreachable | NetworkDown | AddrNotAvailable => Self::NoRoute,
            ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof | NotConnected => Self::HungUp,
            InvalidData | InvalidInput => Self::Strange,
            // Looking up a name has no kind of its own. The numbers are from Windows.
            _ if matches!(e.raw_os_error(), Some(11001..=11004))
                || e.to_string().starts_with("failed to lookup address") =>
            {
                Self::NoSuchHost
            }
            // What the drivers say when an answer makes no sense to them.
            _ if ["bytes remaining on stream", "Packet is larger than max_allowed_packet"]
                .contains(&e.to_string().as_str()) =>
            {
                Self::Strange
            }
            _ => Self::Other(e.to_string()),
        }
    }
}

const NO_FILE: &str = "there is no such file";

/// What is wrong with a file, without the system's error numbers.
pub(crate) fn file_trouble(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => NO_FILE.into(),
        io::ErrorKind::PermissionDenied => "Pairbase isn't allowed to open it".into(),
        io::ErrorKind::IsADirectory => "it is a folder".into(),
        _ => e.to_string(),
    }
}

/// How somebody tried to sign in to an SSH server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    Key(String),
    Password,
    Agent,
}

impl fmt::Display for Tried {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(file) => write!(f, "the key {file}"),
            Self::Password => f.write_str("this user name and password"),
            Self::Agent => f.write_str("any of the SSH agent's keys"),
        }
    }
}

/// Messages are shown to people, so they say what happened in plain words.
/// What to do about it is in `hint`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this link isn't for a kind of database that Pairbase knows")]
    UnknownLink,
    #[error("the link must name a database")]
    NoDatabaseName,
    #[error("{0} is not on this computer; choose Online or Behind SSH instead")]
    NotLocal(String),
    #[error("this link can't be used: {0}")]
    BadLink(String),
    #[error("the link asks for SSL, but SSL is turned off for this connection")]
    SslWanted,
    #[error("SSL is turned off for this connection, so there is nothing to test")]
    SslOff,
    #[error("the database on {0} doesn't offer SSL")]
    NoSsl(String),
    #[error("{0} refused the SSL connection: {1}")]
    SslRefused(String, String),
    #[error("{0} could not be reached: {1}")]
    Unreachable(String, Why),
    #[error("the database didn't accept the sign-in: {0}")]
    SignInRefused(String),
    #[error("{0}")]
    NoSuchDatabase(String),
    #[error("the database doesn't let this computer in: {0}")]
    AddressRefused(String),
    #[error("the database only accepts connections with SSL")]
    SslNeeded,
    #[error("the database has no room for another connection: {0}")]
    Full(String),
    #[error("the database isn't ready: {0}")]
    NotReady(String),
    #[error("{0} could not be used: {1}")]
    BadFile(String, String),
    #[error("{0} could not be used: {1}")]
    BadSshFile(String, String),
    #[error("the certificate of {0} could not be verified, so nothing was sent to it: {1}")]
    NotTrusted(String, String),
    #[error("the SSH server should look like you@server.example or you@server.example:2222, not {0}")]
    BadSshAddress(String),
    #[error("the SSH server {0} could not be reached: {1}")]
    SshUnreachable(String, Why),
    #[error("this is the first connection to the SSH server {server}; its fingerprint is {fingerprint}")]
    UnknownSshServer { server: String, fingerprint: String },
    #[error("the SSH server {0} has a different key than before, so nothing was sent to it")]
    SshServerChanged(String),
    #[error("the SSH server {server} didn't accept {tried}")]
    SshRefused { server: String, tried: Tried },
    #[error("the SSH server {0} doesn't accept passwords")]
    SshNoPasswords(String),
    #[error("the SSH server {0} and Pairbase have no safe encryption in common")]
    SshTooOld(String),
    #[error("the SSH server {0} wants a second sign-in step, which isn't supported yet")]
    SshSecondStep(String),
    #[error("the key {0} needs its passphrase")]
    KeyNeedsPassphrase(String),
    #[error("the passphrase for the key {0} is wrong, or the key is damaged")]
    WrongPassphrase(String),
    #[error("the SSH agent can't be used: {0}")]
    NoSshAgent(String),
    #[error("the SSH server {server} could not connect to {to}: {why}")]
    SshNoRoute { server: String, to: String, why: String },
    #[error("the SSH server {0} doesn't allow connections to go through it")]
    SshNoForwarding(String),
    #[error("the SSH server closed the connection")]
    SshHungUp,
    #[error("SSH error: {0}")]
    Ssh(String),
    #[error("this change belongs to a different database")]
    WrongDatabase,
    #[error(
        "the change has no filter, so it would affect every row; ask for all rows explicitly if that is intended"
    )]
    NoFilter,
    #[error("the change is incomplete: {0}")]
    BadChange(String),
    #[error("{0} was not found")]
    NotFound(String),
    #[error("{0} can't be changed safely: {1}")]
    Unsupported(String, String),
    #[error("only queries that read can run here")]
    OnlyReads,
    #[error("nothing would change")]
    NothingToChange,
    #[error("the change affects more than {0} rows, which is the limit")]
    TooManyRows(usize),
    #[error("one of the approved rows is not part of the preview")]
    NotInPreview,
    #[error(
        "{} {} changed by someone else in the meantime, so nothing was done",
        .0.len(),
        if .0.len() == 1 { "row was" } else { "rows were" }
    )]
    Conflict(Vec<Vec<String>>),
    #[error(
        "the database produced a different result from the one that was approved, so nothing was changed"
    )]
    ResultDiffers,
    #[error("this would also change {0}, which can't be undone yet, so nothing was changed")]
    SideEffects(String),
    #[error("this change was already undone")]
    AlreadyUndone,
    #[error("no recorded change has the id {0}")]
    UnknownChange(uuid::Uuid),
    #[error("the connection was lost while saving, so it is unclear whether the change went through: {0}")]
    Unclear(String),
    #[error("the change went through, but its record could not be updated: {0}")]
    RecordNotUpdated(String),
    #[error("the undo record could not be read or saved: {0}")]
    Journal(#[from] std::io::Error),
    #[error("this took too long, so it was stopped")]
    Stopped,
    #[error("{0} does more than read, so it can't run here")]
    Acts(String),
    #[error("this user isn't allowed to do that: {0}")]
    NoPermission(String),
    #[error("database error: {0}")]
    Database(String),
}

impl Error {
    /// What a person can do about a failed connection, if there is something.
    pub fn hint(&self) -> Option<&'static str> {
        Some(match self {
            Self::Unreachable(at, why) => match why {
                Why::NoSuchHost => {
                    "Check the host for typing mistakes, and that you are online. Some names only work with a VPN."
                }
                Why::Refused
                    if at.starts_with("localhost") || at.starts_with("127.") || at.starts_with("[::1]") =>
                {
                    "Check that the database is running on this computer, and the port."
                }
                Why::Refused => {
                    "Check the port, and that the database is running and accepts connections from other computers."
                }
                Why::Slow => {
                    "A firewall may be in the way. Check the host and port, your VPN, and whether your provider has to allow your IP address first."
                }
                Why::NoRoute => NO_ROUTE,
                Why::HungUp => {
                    "Check the port and the SSL settings. Some providers also do this until you allow your IP address."
                }
                Why::Strange => "Check the port, and that you chose the right type of database.",
                Why::Other(_) => "Check the host and port.",
            },
            Self::SshUnreachable(_, why) => match why {
                Why::NoSuchHost => {
                    "Check the SSH host for typing mistakes, and that you are online. Some names only work with a VPN."
                }
                Why::Refused => "Check the SSH port, which is usually 22, and that the server is running.",
                Why::Slow => {
                    "A firewall may be in the way. Check the SSH host and port, your VPN, and whether the server only lets in certain IP addresses."
                }
                Why::NoRoute => NO_ROUTE,
                Why::HungUp => {
                    "Check the SSH port. After a few failed sign-ins, some servers also do this for a while, so wait a few minutes."
                }
                Why::Strange => "Check the SSH host and port. This may be another kind of server.",
                Why::Other(_) => "Check the SSH host and port, and the jump server if you use one.",
            },
            Self::SignInRefused(_) => "Check the user name and password.",
            Self::NoSuchDatabase(_) => "Check the name of the database. Capital letters can matter.",
            Self::AddressRefused(_) => {
                "Allow your IP address and user on the database server or at your provider. If it wants SSL, turn that on in the SSL tab."
            }
            Self::SslNeeded | Self::SslWanted => {
                "Turn on SSL in the SSL tab. For a database on this computer, choose Online first."
            }
            Self::Full(_) => "Close other programs that use this database, or try again in a moment.",
            Self::NotReady(_) => "Try again in a moment.",
            Self::NoSsl(_) => {
                "Behind SSH, you can turn SSL off in the SSL tab, because SSH already encrypts the way there. Online, the database server has to offer it."
            }
            Self::SslRefused(_, why) if why.contains("InternalError") => {
                "Providers such as MongoDB Atlas answer like this until you allow your IP address."
            }
            Self::SslRefused(..) => "Check the port, and whether the server wants a client certificate.",
            Self::NotTrusted(..) => {
                "Check the host. If your provider gave you a CA certificate, choose it in the SSL tab."
            }
            Self::SshServerChanged(_) => {
                "Someone may be pretending to be this server. Ask whoever runs it. Only if it really was replaced, remove its old line from ~/.ssh/known_hosts and try again."
            }
            Self::SshRefused { tried: Tried::Key(_), .. } => {
                "Check the SSH user, and that the public half of this key is in ~/.ssh/authorized_keys on the server."
            }
            Self::SshRefused { tried: Tried::Password, .. } => {
                "Check the SSH user and password. This is not the database password."
            }
            Self::SshRefused { tried: Tried::Agent, .. } => {
                "Check the SSH user, and which keys are loaded with ssh-add -l. You can also choose a key file."
            }
            Self::SshNoPasswords(_) => "Sign in with a key file or the SSH agent instead.",
            Self::SshSecondStep(_) => "Use a user or key that doesn't need a second step, such as a code.",
            Self::SshTooOld(_) => {
                "The server's SSH software is probably old. Ask whoever runs it to update it."
            }
            Self::BadSshFile(name, _) if name.ends_with("known_hosts") => {
                "Check that Pairbase may read and write this file."
            }
            Self::BadSshFile(_, why) if why == NO_FILE => "Check the path, or choose the file again.",
            Self::BadSshFile(..) => "Choose your private key, not the one ending in .pub.",
            Self::KeyNeedsPassphrase(_) => "Type it in the Passphrase field.",
            Self::WrongPassphrase(_) => "Type the passphrase again, or choose another key.",
            Self::NoSshAgent(_) => {
                "Start the agent and add your key with ssh-add, or choose a key file instead."
            }
            Self::SshNoRoute { .. } => {
                "SSH itself works. Check the database's host and port as the SSH server sees them, often localhost, and that the database is running."
            }
            Self::SshNoForwarding(_) => "Ask whoever runs it to turn on AllowTcpForwarding for your user.",
            Self::SshHungUp => {
                "After a few failed sign-ins, some servers do this for a while. Wait a few minutes and try again."
            }
            _ => return None,
        })
    }
}

// Since macOS 15, apps that may not look around the local network get the same error.
#[cfg(target_os = "macos")]
const NO_ROUTE: &str = "Check your network and VPN. If the server is on your local network, allow Pairbase in System Settings, Privacy & Security, Local Network.";
#[cfg(not(target_os = "macos"))]
const NO_ROUTE: &str = "Check your network and VPN.";

impl From<tokio_postgres::Error> for Error {
    fn from(e: tokio_postgres::Error) -> Self {
        // Only the short message: the detail line can contain row values.
        match e.as_db_error() {
            Some(db) if *db.code() == SqlState::QUERY_CANCELED => Self::Stopped,
            Some(db) if *db.code() == SqlState::INSUFFICIENT_PRIVILEGE => {
                Self::NoPermission(db.message().to_owned())
            }
            Some(db) => {
                let why = db.message().to_owned();
                match *db.code() {
                    SqlState::INVALID_PASSWORD => Self::SignInRefused(why),
                    SqlState::INVALID_AUTHORIZATION_SPECIFICATION if why.contains("pg_hba.conf") => {
                        Self::AddressRefused(why)
                    }
                    SqlState::INVALID_AUTHORIZATION_SPECIFICATION if why.contains("certificate") => {
                        Self::SslRefused("the database".into(), why)
                    }
                    SqlState::INVALID_AUTHORIZATION_SPECIFICATION => Self::SignInRefused(why),
                    SqlState::INVALID_CATALOG_NAME => Self::NoSuchDatabase(why),
                    SqlState::TOO_MANY_CONNECTIONS => Self::Full(why),
                    SqlState::CANNOT_CONNECT_NOW => Self::NotReady(why),
                    _ => Self::Database(why),
                }
            }
            None => Self::Database(e.to_string()),
        }
    }
}

impl From<russh::Error> for Error {
    fn from(e: russh::Error) -> Self {
        match e {
            russh::Error::Disconnect
            | russh::Error::HUP
            | russh::Error::IO(_)
            | russh::Error::SendError
            | russh::Error::RecvError
            | russh::Error::ConnectionTimeout
            | russh::Error::KeepaliveTimeout
            | russh::Error::InactivityTimeout => Self::SshHungUp,
            // Whoever knows the server's name fills it in.
            russh::Error::NoCommonAlgo { .. } => Self::SshTooOld(String::new()),
            e => Self::Ssh(e.to_string()),
        }
    }
}

impl From<mongodb::error::Error> for Error {
    fn from(e: mongodb::error::Error) -> Self {
        use mongodb::error::{ErrorKind, WriteFailure};
        if matches!(e.kind.as_ref(), ErrorKind::Command(c) if c.code == 13) {
            return Self::NoPermission("the database refused it".into());
        }
        // The second one is how MongoDB Atlas says it.
        if matches!(e.kind.as_ref(), ErrorKind::Authentication { .. })
            || matches!(e.kind.as_ref(), ErrorKind::Command(c) if matches!(c.code, 18 | 8000))
        {
            return Self::SignInRefused("this user name and password don't work here".into());
        }
        Self::Database(match e.kind.as_ref() {
            ErrorKind::Command(c) => c.message.clone(),
            ErrorKind::Write(WriteFailure::WriteError(w)) if w.code == 11000 => {
                "a document with the same unique value already exists".into()
            }
            ErrorKind::Write(WriteFailure::WriteError(w)) => w.message.clone(),
            other => other.to_string(),
        })
    }
}
