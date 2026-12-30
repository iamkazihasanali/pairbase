use std::{borrow::Cow, future::Future, path::PathBuf, sync::Arc, time::Duration};

use russh::{
    Channel, ChannelOpenFailure, ChannelStream, MethodKind,
    client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse as Asked, Msg},
    keys::{
        Algorithm, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
        agent::{AgentIdentity, client::AgentClient},
        known_hosts::{known_host_keys_path, learn_known_hosts_path},
        load_secret_key,
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
};

use crate::{
    Error, Result, SignIn, Ssh, Tried, Why,
    connection::{Address, expand},
    error::file_trouble,
};

const STEP: Duration = Duration::from_secs(10);
/// Longer, because an agent may be waiting for a fingerprint or a touch.
const SIGN_IN: Duration = Duration::from_secs(60);

async fn within<T, E: Into<Error>>(
    time: Duration,
    server: &Address,
    work: impl Future<Output = Result<T, E>>,
) -> Result<T> {
    match tokio::time::timeout(time, work).await {
        Ok(done) => done.map_err(Into::into),
        Err(_) => Err(Error::SshUnreachable(server.to_string(), Why::Slow)),
    }
}

/// Checks that a server is the one the person already knows.
struct Guard {
    server: Address,
    known_hosts: PathBuf,
    trust: Vec<String>,
}

impl Guard {
    fn known(&self) -> Result<Vec<PublicKey>> {
        known_host_keys_path(&self.server.host, self.server.port, &self.known_hosts)
            .map(|list| list.into_iter().map(|(_, key)| key).collect())
            .map_err(|e| Error::BadSshFile(self.known_hosts.display().to_string(), e.to_string()))
    }

    /// `@revoked` lines name keys that must never be accepted.
    fn revoked(&self, key: &PublicKey) -> bool {
        let Ok(text) = std::fs::read_to_string(&self.known_hosts) else { return false };
        let Ok(line) = key.to_openssh() else { return false };
        let Some(key) = line.split_whitespace().nth(1) else { return false };
        text.lines().any(|l| l.starts_with("@revoked") && l.split_whitespace().any(|part| part == key))
    }

    fn check(&self, key: &PublicKey) -> Result<()> {
        let known = self.known()?;
        // Comments don't matter, only the key itself.
        if self.revoked(key) || (!known.is_empty() && !known.iter().any(|k| k.key_data() == key.key_data())) {
            return Err(Error::SshServerChanged(self.server.to_string()));
        }
        if known.is_empty() {
            let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
            if !self.trust.contains(&fingerprint) {
                return Err(Error::UnknownSshServer { server: self.server.to_string(), fingerprint });
            }
            private_folder(&self.known_hosts)
                .and_then(|()| {
                    learn_known_hosts_path(&self.server.host, self.server.port, key, &self.known_hosts)
                        .map_err(std::io::Error::other)
                })
                .map_err(|e| Error::BadSshFile(self.known_hosts.display().to_string(), e.to_string()))?;
        }
        Ok(())
    }
}

fn private_folder(file: &std::path::Path) -> std::io::Result<()> {
    let Some(folder) = file.parent() else { return Ok(()) };
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)
}

impl client::Handler for Guard {
    type Error = Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => self.check(key).map(|()| true),
            // Never asked for, so never expected.
            PublicKeyOrCertificate::Certificate(_) => Ok(false),
        }
    }
}

/// A signed-in SSH connection that can reach the database.
pub(crate) struct Tunnel {
    server: Handle<Guard>,
    address: Address,
    /// Kept open: the main connection runs through it.
    jump: Option<(Handle<Guard>, Address)>,
}

impl Tunnel {
    pub async fn open(ssh: &Ssh) -> Result<Self> {
        let address = Address::parse(&ssh.server)?;
        let Some(jump) = &ssh.jump else {
            let server = direct(ssh, &address).await?;
            return Ok(Self { server, address, jump: None });
        };
        let through = Address::parse(jump)?;
        let first = direct(ssh, &through).await?;
        let stream = match forward(&first, &through, &address.host, address.port).await {
            Ok(channel) => channel.into_stream(),
            // This is still about SSH, not about the database.
            Err(Error::SshNoRoute { server, to, why }) => {
                let why = format!("the jump server {server} could not connect to it: {why}");
                return Err(Error::SshUnreachable(to, Why::Other(why)));
            }
            Err(e) => return Err(e),
        };
        let server = start(ssh, &address, stream).await?;
        Ok(Self { server, address, jump: Some((first, through)) })
    }

    /// Opens a connection from the SSH server to the database.
    pub async fn reach(&self, host: &str, port: u16) -> Result<ChannelStream<Msg>> {
        Ok(forward(&self.server, &self.address, host, port).await?.into_stream())
    }
}

impl Tunnel {
    /// Opens a local port that lets one guest through to the database, and
    /// closes with it. For the MySQL driver, which can't be handed a
    /// connection. Returns the port.
    pub async fn one_guest(self: &Arc<Self>, host: &str, port: u16) -> Result<u16> {
        let mut database = self.reach(host, port).await?;
        let failed = |e: std::io::Error| Error::Database(format!("could not open a local port: {e}"));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
        let local = listener.local_addr().map_err(failed)?.port();
        let tunnel = self.clone();
        tokio::spawn(async move {
            let guest = tokio::time::timeout(STEP, listener.accept()).await;
            drop(listener);
            if let Ok(Ok((mut guest, _))) = guest {
                let _ = copy_bidirectional(&mut guest, &mut database).await;
            }
            drop(tunnel);
        });
        Ok(local)
    }
}

/// Part of a database's identity: `localhost` behind one SSH server is not
/// the same database as `localhost` behind another.
impl std::fmt::Display for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "through {}", self.address)?;
        match &self.jump {
            Some((_, jump)) => write!(f, " through {jump}"),
            None => Ok(()),
        }
    }
}

async fn forward(server: &Handle<Guard>, address: &Address, host: &str, port: u16) -> Result<Channel<Msg>> {
    let host = host.trim_matches(['[', ']']);
    within(STEP, address, async {
        server.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0).await.map_err(|e| {
            let no_route = |why: String| Error::SshNoRoute {
                server: address.to_string(),
                to: format!("{host}:{port}"),
                why,
            };
            match e {
                russh::Error::ChannelOpenFailure(why) => match why {
                    ChannelOpenFailure::AdministrativelyProhibited => {
                        Error::SshNoForwarding(address.to_string())
                    }
                    ChannelOpenFailure::ConnectFailed => no_route("nothing is answering there".into()),
                    ChannelOpenFailure::Other { reason, .. } if !reason.is_empty() => no_route(reason),
                    _ => no_route("it refused".into()),
                },
                e => e.into(),
            }
        })
    })
    .await
}

async fn direct(ssh: &Ssh, address: &Address) -> Result<Handle<Guard>> {
    let stream = within(STEP, address, async {
        TcpStream::connect((address.host.as_str(), address.port))
            .await
            .map_err(|e| Error::SshUnreachable(address.to_string(), (&e).into()))
    })
    .await?;
    let _ = stream.set_nodelay(true);
    start(ssh, address, stream).await
}

async fn start(
    ssh: &Ssh,
    address: &Address,
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
) -> Result<Handle<Guard>> {
    let guard = Guard {
        server: address.clone(),
        known_hosts: expand(ssh.known_hosts.as_deref().unwrap_or("~/.ssh/known_hosts".as_ref())),
        trust: ssh.trust.clone(),
    };
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(30));
    // Ask for the kind of key we already know, so that a server with several
    // keys doesn't look like a changed one.
    let known = guard.known()?;
    let same = |a: &Algorithm| {
        known.iter().any(|k| (a.clone().is_rsa() && k.algorithm().is_rsa()) || *a == k.algorithm())
    };
    let (mut order, rest): (Vec<_>, Vec<_>) = config.preferred.key.iter().cloned().partition(same);
    order.extend(rest);
    config.preferred.key = Cow::Owned(order);

    // Nobody has signed in yet, so hanging up now means something else than later.
    let greeting = async {
        client::connect_stream(Arc::new(config), stream, guard).await.map_err(|e| match e {
            Error::SshHungUp => Error::SshUnreachable(address.to_string(), Why::HungUp),
            Error::SshTooOld(_) => Error::SshTooOld(address.to_string()),
            Error::Ssh(_) => Error::SshUnreachable(address.to_string(), Why::Strange),
            e => e,
        })
    };
    let mut server = within(STEP, address, greeting).await?;
    within(SIGN_IN, address, sign_in(&mut server, address, &ssh.sign_in)).await?;
    Ok(server)
}

async fn sign_in(server: &mut Handle<Guard>, address: &Address, how: &SignIn) -> Result<()> {
    let refused = |tried: Tried| Error::SshRefused { server: address.to_string(), tried };
    let user = address.user.as_str();
    match how {
        SignIn::Key { file, passphrase } => {
            let path = expand(file);
            let name = path.display().to_string();
            let key = load_secret_key(&path, passphrase.as_ref().map(|p| p.text())).map_err(|e| match e {
                russh::keys::Error::KeyIsEncrypted => Error::KeyNeedsPassphrase(name.clone()),
                russh::keys::Error::IO(e) => Error::BadSshFile(name.clone(), file_trouble(&e)),
                _ if passphrase.is_some() => Error::WrongPassphrase(name.clone()),
                _ => Error::BadSshFile(name.clone(), "it isn't a private key that Pairbase can read".into()),
            })?;
            let hash = rsa_hash(server, key.algorithm().is_rsa()).await?;
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            finish(server.authenticate_publickey(user, key).await?, address, || {
                refused(Tried::Key(name.clone()))
            })
        }
        SignIn::Password(password) => {
            let result = server.authenticate_password(user, password.text()).await?;
            match &result {
                AuthResult::Failure { remaining_methods, partial_success: false }
                    if remaining_methods.contains(&MethodKind::KeyboardInteractive) =>
                {
                    ask(server, address, password.text()).await
                }
                AuthResult::Failure { remaining_methods, partial_success: false }
                    if !remaining_methods.is_empty()
                        && !remaining_methods.contains(&MethodKind::Password) =>
                {
                    Err(Error::SshNoPasswords(address.to_string()))
                }
                _ => finish(result, address, || refused(Tried::Password)),
            }
        }
        SignIn::Agent { socket } => {
            #[cfg(unix)]
            let agent = match socket {
                Some(path) => AgentClient::connect_uds(expand(path)).await,
                None => AgentClient::connect_env().await,
            };
            #[cfg(windows)]
            let agent = {
                // Where the agent that comes with Windows listens.
                let usual = std::path::Path::new(r"\\.\pipe\openssh-ssh-agent");
                AgentClient::connect_named_pipe(socket.as_deref().unwrap_or(usual)).await
            };
            let mut agent = agent.map_err(|e| {
                Error::NoSshAgent(match &e {
                    russh::keys::Error::EnvVar(_) => "none is running".into(),
                    russh::keys::Error::IO(e) => match e.kind() {
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                            "none is running".into()
                        }
                        _ => e.to_string(),
                    },
                    e => e.to_string(),
                })
            })?;
            let keys = agent.request_identities().await.map_err(|e| Error::NoSshAgent(e.to_string()))?;
            if keys.is_empty() {
                return Err(Error::NoSshAgent("it holds no keys".into()));
            }
            for identity in keys {
                let AgentIdentity::PublicKey { key, .. } = identity else { continue };
                let hash = rsa_hash(server, key.algorithm().is_rsa()).await?;
                match server.authenticate_publickey_with(user, key, hash, &mut agent).await {
                    Ok(AuthResult::Failure { partial_success: false, .. }) => {}
                    Ok(result) => return finish(result, address, || refused(Tried::Agent)),
                    // The server hangs up after too many keys.
                    Err(_) if server.is_closed() => break,
                    // The person declined this key, or the agent lost it.
                    Err(_) => {}
                }
            }
            Err(refused(Tried::Agent))
        }
    }
}

fn finish(result: AuthResult, address: &Address, refused: impl Fn() -> Error) -> Result<()> {
    match result {
        AuthResult::Success => Ok(()),
        AuthResult::Failure { partial_success: true, .. } => Err(Error::SshSecondStep(address.to_string())),
        AuthResult::Failure { .. } => Err(refused()),
    }
}

/// Some servers ask for the password as a question instead.
async fn ask(server: &mut Handle<Guard>, address: &Address, password: &str) -> Result<()> {
    let refused = || Error::SshRefused { server: address.to_string(), tried: Tried::Password };
    let mut answered = false;
    let mut reply =
        server.authenticate_keyboard_interactive_start(address.user.as_str(), None::<String>).await?;
    loop {
        let answers = match reply {
            Asked::Success => return Ok(()),
            Asked::Failure { partial_success: true, .. } => {
                return Err(Error::SshSecondStep(address.to_string()));
            }
            Asked::Failure { .. } => return Err(refused()),
            Asked::InfoRequest { prompts, .. } => match prompts.as_slice() {
                [] => vec![],
                // Only ever answer one hidden question with the password.
                [one] if !one.echo && !answered => {
                    answered = true;
                    vec![password.to_owned()]
                }
                _ => return Err(Error::SshSecondStep(address.to_string())),
            },
        };
        reply = server.authenticate_keyboard_interactive_respond(answers).await?;
    }
}

/// Never falls back to the old, broken SHA-1 signatures.
async fn rsa_hash(server: &Handle<Guard>, rsa: bool) -> Result<Option<HashAlg>> {
    if !rsa {
        return Ok(None);
    }
    Ok(server.best_supported_rsa_hash().await?.flatten().or(Some(HashAlg::Sha512)))
}

/// A way into the tunnel for the MongoDB driver, which can't be handed a
/// connection. It listens on this computer only, wants a random password so
/// other programs can't use it, and leads to one database and nowhere else.
pub(crate) struct Door {
    pub port: u16,
    pub user: String,
    pub password: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Door {
    pub async fn open(tunnel: Tunnel, host: String, port: u16) -> Result<Self> {
        // Try once, to be able to say what is wrong.
        drop(tunnel.reach(&host, port).await?);
        let random = || uuid::Uuid::new_v4().simple().to_string();
        let (user, password) = (random(), random() + &random());
        let failed = |e: std::io::Error| Error::Database(format!("could not open a local port: {e}"));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
        let local = listener.local_addr().map_err(failed)?.port();
        let expected = Arc::new((user.clone(), password.clone()));
        let tunnel = Arc::new(tunnel);
        let task = tokio::spawn(async move {
            // Dropped together with this task, which closes everything.
            let mut guests = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    guest = listener.accept() => match guest {
                        Ok((guest, _)) => {
                            let (expected, tunnel, host) = (expected.clone(), tunnel.clone(), host.clone());
                            guests.spawn(async move {
                                let _ = let_in(guest, &expected, &tunnel, &host, port).await;
                            });
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                    },
                    Some(_) = guests.join_next() => {}
                }
            }
        });
        Ok(Self { port: local, user, password, task })
    }
}

async fn let_in(
    mut guest: TcpStream,
    expected: &(String, String),
    tunnel: &Tunnel,
    host: &str,
    port: u16,
) -> std::io::Result<()> {
    if !tokio::time::timeout(STEP, knows_password(&mut guest, expected)).await?? {
        return Ok(());
    }
    let mut answer = [5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    match tunnel.reach(host, port).await {
        Ok(mut database) => {
            guest.write_all(&answer).await?;
            copy_bidirectional(&mut guest, &mut database).await?;
        }
        Err(_) => {
            answer[1] = 1;
            guest.write_all(&answer).await?;
        }
    }
    Ok(())
}

/// SOCKS5 with a password (RFC 1928 and 1929), as little as the driver needs.
async fn knows_password(guest: &mut TcpStream, expected: &(String, String)) -> std::io::Result<bool> {
    let methods = block(guest, 5).await?;
    if !methods.contains(&2) {
        guest.write_all(&[5, 0xff]).await?;
        return Ok(false);
    }
    guest.write_all(&[5, 2]).await?;
    let user = block(guest, 1).await?;
    let length = guest.read_u8().await?;
    let mut password = vec![0; length.into()];
    guest.read_exact(&mut password).await?;
    if user != expected.0.as_bytes() || password != expected.1.as_bytes() {
        guest.write_all(&[1, 1]).await?;
        return Ok(false);
    }
    guest.write_all(&[1, 0]).await?;
    // The requested address is read and ignored: there is only one way out.
    let mut head = [0; 4];
    guest.read_exact(&mut head).await?;
    let length = match head[3] {
        1 => 4,
        3 => guest.read_u8().await?.into(),
        4 => 16,
        _ => return Ok(false),
    };
    guest.read_exact(&mut vec![0; length + 2]).await?;
    Ok(head[..2] == [5, 1])
}

/// A version byte, a length, and that many bytes.
async fn block(guest: &mut TcpStream, version: u8) -> std::io::Result<Vec<u8>> {
    if guest.read_u8().await? != version {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; guest.read_u8().await?.into()];
    guest.read_exact(&mut bytes).await?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_door_needs_the_password() {
        let ask = [5, 1, 0, 1, 127, 0, 0, 1, 0, 80];
        let talk = |user: &str, password: &str| {
            let mut all = vec![5, 1, 2, 1, user.len() as u8];
            all.extend(user.bytes());
            all.push(password.len() as u8);
            all.extend(password.bytes());
            all.extend(ask);
            all
        };
        let no_password = [&[5, 1, 0][..], &ask].concat();
        for (said, welcome) in [
            (talk("me", "right"), true),
            (talk("me", "wrong"), false),
            (talk("you", "right"), false),
            (talk("", ""), false),
            (no_password, false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut guest = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
            guest.write_all(&said).await.unwrap();
            let (mut door, _) = listener.accept().await.unwrap();
            let expected = ("me".to_owned(), "right".to_owned());
            assert_eq!(knows_password(&mut door, &expected).await.unwrap(), welcome, "{said:?}");
        }
    }
}
