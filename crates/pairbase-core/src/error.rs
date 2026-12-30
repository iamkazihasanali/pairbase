use tokio_postgres::error::SqlState;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Messages are shown to people, so they say what happened in plain words.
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
    #[error("{0} doesn't offer SSL")]
    NoSsl(String),
    #[error("{0} refused the SSL connection: {1}")]
    SslRefused(String, String),
    #[error("{0} could not be reached: {1}")]
    Unreachable(String, String),
    #[error("{0} could not be used: {1}")]
    BadFile(String, String),
    #[error("{0} could not be used: {1}")]
    BadSshFile(String, String),
    #[error("the certificate of {0} could not be verified, so nothing was sent to it: {1}")]
    NotTrusted(String, String),
    #[error("the SSH server should look like you@server.example or you@server.example:2222, not {0}")]
    BadSshAddress(String),
    #[error("the SSH server {0} could not be reached: {1}")]
    SshUnreachable(String, String),
    #[error("this is the first connection to the SSH server {server}; its fingerprint is {fingerprint}")]
    UnknownSshServer { server: String, fingerprint: String },
    #[error(
        "the SSH server {0} has a different key than before; someone may be pretending to be it, so nothing was sent. If the server was replaced, remove its old line from known_hosts"
    )]
    SshServerChanged(String),
    #[error("the SSH server {server} didn't accept {tried}")]
    SshRefused { server: String, tried: String },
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
    #[error("the SSH server hung up; after a few failed sign-ins, some servers do that for a while")]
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
    #[error("{} row(s) were changed by someone else in the meantime, so nothing was done", .0.len())]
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

impl From<tokio_postgres::Error> for Error {
    fn from(e: tokio_postgres::Error) -> Self {
        // Only the short message: the detail line can contain row values.
        match e.as_db_error() {
            Some(db) if *db.code() == SqlState::QUERY_CANCELED => Self::Stopped,
            Some(db) if *db.code() == SqlState::INSUFFICIENT_PRIVILEGE => {
                Self::NoPermission(db.message().to_owned())
            }
            Some(db) => Self::Database(db.message().to_owned()),
            None => Self::Database(e.to_string()),
        }
    }
}

impl From<russh::Error> for Error {
    fn from(e: russh::Error) -> Self {
        match e {
            russh::Error::Disconnect | russh::Error::HUP | russh::Error::IO(_) => Self::SshHungUp,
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
