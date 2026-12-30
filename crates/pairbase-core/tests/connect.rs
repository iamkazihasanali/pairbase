//! SSL and SSH. Run with `scripts/test.sh connect`, which starts a throwaway
//! PostgreSQL, a real OpenSSH server and an SSH agent.

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use mongodb::bson::{Document, doc};
use pairbase_core::*;
use russh::{
    Channel, MethodKind, MethodSet,
    keys::{HashAlg, PrivateKey, load_public_key, load_secret_key},
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use serde_json::json;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
};

fn env(name: &str) -> String {
    std::env::var(name).expect("run these tests with scripts/test.sh")
}
fn file(name: &str) -> PathBuf {
    PathBuf::from(env("PAIRBASE_TEST_DIR")).join(name)
}
fn pg_port() -> u16 {
    env("PAIRBASE_TEST_POSTGRES").rsplit(':').next().unwrap().parse().unwrap()
}
fn link(user: &str, host: &str) -> String {
    format!("postgres://{user}@{host}:{}/connect", pg_port())
}
fn checked() -> Ssl {
    Ssl { ca: Some(file("certs/ca.crt")), ..Default::default() }
}
fn key(name: &str) -> SignIn {
    SignIn::Key { file: file(&format!("ssh/{name}")), passphrase: None }
}
fn fingerprint(name: &str) -> String {
    load_public_key(file(&format!("ssh/{name}.pub"))).unwrap().fingerprint(HashAlg::Sha256).to_string()
}

/// An SSH setup with its own empty known_hosts, trusting the test server.
fn ssh(sign_in: SignIn) -> (Ssh, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh {
        server: env("PAIRBASE_TEST_SSH"),
        sign_in,
        jump: None,
        trust: vec![fingerprint("host")],
        known_hosts: Some(dir.path().join("sub/known_hosts")),
    };
    (ssh, dir)
}

async fn open(link: &str, password: Option<&str>, place: Place) -> Result<Database> {
    Database::open(&Connection { link: link.into(), password: password.map(Into::into), place }).await
}
async fn through(ssh: Ssh, ssl: Option<Ssl>) -> Result<Database> {
    open(&link("pairbase", "localhost"), None, Place::Ssh { server: ssh, ssl }).await
}
fn error(result: Result<Database>) -> Error {
    match result {
        Ok(db) => panic!("connected to {}", db.source()),
        Err(e) => e,
    }
}

/// Proves that the connection works, by making a change over it.
async fn works(mut db: Database) {
    let (sql, connection) =
        tokio_postgres::connect(&format!("{}/connect", env("PAIRBASE_TEST_POSTGRES")), tokio_postgres::NoTls)
            .await
            .unwrap();
    tokio::spawn(connection);
    let table = format!("t{}", uuid::Uuid::new_v4().simple());
    sql.batch_execute(&format!(
        "CREATE TABLE {table} (id int PRIMARY KEY, v text); INSERT INTO {table} VALUES (1, 'old');
         GRANT ALL ON {table} TO PUBLIC"
    ))
    .await
    .unwrap();
    let change = serde_json::from_value(json!({"table": table, "action": "update",
        "filter": {"where": [{"field": "id", "is": {"equal": 1}}]}, "set": {"v": "new"}}))
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::open(dir.path().join("journal")).unwrap();
    let preview = db.preview(change).await.unwrap();
    let entry = db.apply(&journal, &preview, &Approved::All).await.unwrap();
    let now =
        async || sql.query_one(&format!("SELECT v FROM {table}"), &[]).await.unwrap().get::<_, String>(0);
    assert_eq!(now().await, "new");
    db.undo(&journal, entry.id).await.unwrap();
    assert_eq!(now().await, "old");
}

#[tokio::test]
async fn ssl_checks_the_certificate() {
    works(open(&link("pairbase", "localhost"), None, Place::Online(checked())).await.unwrap()).await;

    // Not signed by a public authority.
    let e = error(open(&link("pairbase", "localhost"), None, Place::Online(Ssl::default())).await);
    assert!(matches!(e, Error::NotTrusted(..)), "{e}");
    // The certificate is for "localhost", not for this address.
    let e = error(open(&link("pairbase", "127.0.0.1"), None, Place::Online(checked())).await);
    assert!(matches!(e, Error::NotTrusted(..)), "{e}");

    let encrypt_only = Ssl { check: false, ..Default::default() };
    works(open(&link("pairbase", "127.0.0.1"), None, Place::Online(encrypt_only)).await.unwrap()).await;
}

#[tokio::test]
async fn ssl_can_not_be_turned_off_by_the_link() {
    // "certified" is refused without SSL, so signing in proves that it is on.
    let ssl = Ssl { cert: Some(file("certs/client.crt")), key: Some(file("certs/client.key")), ..checked() };
    let link = link("certified", "localhost") + "?sslmode=disable";
    works(open(&link, None, Place::Online(ssl)).await.unwrap()).await;
    let e = error(open(&link, None, Place::Online(checked())).await);
    assert!(matches!(e, Error::SslRefused(..)), "{e}");
}

#[tokio::test]
async fn ssl_refuses_a_server_without_it() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let seen = tokio::spawn(async move {
        let (mut s, _) = server.accept().await.unwrap();
        s.read_exact(&mut [0; 8]).await.unwrap();
        s.write_all(b"N").await.unwrap();
        let mut rest = vec![];
        let _ = s.read_to_end(&mut rest).await;
        rest
    });
    let link = format!("postgres://u:secret@localhost:{port}/x");
    error(open(&link, None, Place::Online(checked())).await);
    assert!(seen.await.unwrap().is_empty(), "something was sent without encryption");
}

#[tokio::test]
async fn passwords_and_bad_files() {
    let place = || Place::Online(checked());
    works(open(&link("locked", "localhost"), Some("p@ss/word"), place()).await.unwrap()).await;
    let e = error(open(&link("locked", "localhost"), Some("hunter2"), place()).await);
    assert!(matches!(e, Error::SignInRefused(_)) && !e.to_string().contains("hunter2"), "{e}");

    for ssl in [
        Ssl { ca: Some(file("nothing")), ..Default::default() },
        Ssl { ca: Some(file("certs/ca.key")), ..Default::default() },
        Ssl { cert: Some(file("certs/client.crt")), ..checked() },
        Ssl { key: Some(file("certs/client.key")), ..checked() },
    ] {
        let e = error(open(&link("pairbase", "localhost"), None, Place::Online(ssl)).await);
        assert!(matches!(e, Error::BadFile(..)), "{e}");
    }
}

#[tokio::test]
async fn ssh_signs_in_with_keys() {
    for name in ["plain", "rsa"] {
        let (ssh, _dir) = ssh(key(name));
        works(through(ssh, None).await.unwrap()).await;
    }
    let with = |p: &str| SignIn::Key { file: file("ssh/locked"), passphrase: Some(p.into()) };
    works(through(ssh(with("open sesame")).0, None).await.unwrap()).await;

    let e = error(through(ssh(with("wrong")).0, None).await);
    assert!(matches!(e, Error::WrongPassphrase(_)), "{e}");
    let e = error(through(ssh(key("locked")).0, None).await);
    assert!(matches!(e, Error::KeyNeedsPassphrase(_)), "{e}");
    let e = error(through(ssh(key("stranger")).0, None).await);
    assert!(matches!(e, Error::SshRefused { .. }), "{e}");
    let e = error(through(ssh(key("nothing")).0, None).await);
    assert!(matches!(e, Error::BadSshFile(..)), "{e}");
}

#[tokio::test]
async fn ssh_signs_in_with_the_agent() {
    let agent = |s: &str| SignIn::Agent { socket: Some(file(s)) };
    let (ssh1, _dir) = ssh(agent("ssh/agent.sock"));
    works(through(ssh1, None).await.unwrap()).await;
    let e = error(through(ssh(agent("ssh/nothing.sock")).0, None).await);
    assert!(matches!(e, Error::NoSshAgent(_)), "{e}");
}

#[tokio::test]
async fn ssh_with_ssl_and_a_jump_server() {
    // The certificate is checked against the name in the link, not the tunnel.
    let (mut ssh, _dir) = ssh(key("plain"));
    ssh.jump = Some(ssh.server.clone());
    let db = through(ssh.clone(), Some(checked())).await.unwrap();
    let place = env("PAIRBASE_TEST_SSH").rsplit('@').next().unwrap().to_owned();
    assert_eq!(
        db.source(),
        format!("postgres://localhost:{}/connect through {place} through {place}", pg_port())
    );
    works(db).await;
    let to = link("pairbase", "127.0.0.1");
    let e = error(open(&to, None, Place::Ssh { server: ssh, ssl: Some(checked()) }).await);
    assert!(matches!(e, Error::NotTrusted(..)), "{e}");
}

#[tokio::test]
async fn ssh_server_must_be_known() {
    let (mut ssh, _dir) = ssh(key("plain"));
    let known_hosts = ssh.known_hosts.clone().unwrap();
    let trust = std::mem::take(&mut ssh.trust);
    match error(through(ssh.clone(), None).await) {
        Error::UnknownSshServer { fingerprint, .. } => assert_eq!(fingerprint, trust[0]),
        e => panic!("{e}"),
    }
    assert!(!known_hosts.exists(), "nothing is remembered without approval");

    // Approved once, then remembered.
    ssh.trust = trust;
    through(ssh.clone(), None).await.unwrap();
    ssh.trust.clear();
    through(ssh.clone(), None).await.unwrap();
    assert_eq!(std::fs::read_to_string(&known_hosts).unwrap().trim().lines().count(), 1);

    // A different key is refused, even one that was just approved.
    let place = ssh.server.rsplit('@').next().unwrap().replace("127.0.0.1", "[127.0.0.1]");
    let public = |n: &str| std::fs::read_to_string(file(&format!("ssh/{n}.pub"))).unwrap();
    std::fs::write(&known_hosts, format!("{place} {}", public("stranger"))).unwrap();
    ssh.trust = vec![fingerprint("host"), fingerprint("host_rsa")];
    let e = error(through(ssh.clone(), None).await);
    assert!(matches!(e, Error::SshServerChanged(_)), "{e}");

    // So is a revoked one.
    std::fs::write(&known_hosts, format!("@revoked * {}", public("host"))).unwrap();
    let e = error(through(ssh.clone(), None).await);
    assert!(matches!(e, Error::SshServerChanged(_)), "{e}");

    // Knowing only the server's other key is fine.
    std::fs::write(&known_hosts, format!("{place} {}", public("host_rsa"))).unwrap();
    ssh.trust.clear();
    through(ssh, None).await.unwrap();
}

#[tokio::test]
async fn ssh_explains_what_it_can_not_reach() {
    let (ssh, _dir) = ssh(key("plain"));
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let place = Place::Ssh { server: ssh.clone(), ssl: None };
    for link in [format!("postgres://u@localhost:{free}/x"), format!("mongodb://localhost:{free}/x")] {
        let e = error(open(&link, None, place.clone()).await);
        assert!(matches!(e, Error::SshNoRoute { .. }), "{e}");
    }
    let gone = Ssh { server: format!("me@127.0.0.1:{free}"), ..ssh };
    let e = error(through(gone, None).await);
    assert!(matches!(e, Error::SshUnreachable(_, Why::Refused)), "{e}");
}

/// Accepts connections, says something, and hangs up.
async fn says(what: &'static [u8]) -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = server.accept().await {
            tokio::spawn(async move {
                let _ = s.write_all(what).await;
                let _ = s.shutdown().await;
                let _ = tokio::io::copy(&mut s, &mut tokio::io::sink()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn failed_connections_say_why_and_what_to_do() {
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let closed = says(b"").await;
    let web = says(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    let explained = |e: Error| {
        let text = e.to_string();
        for raw in ["os error", "Kind", "Topology", "lookup", "ConnectFailed", "bytes", "max_allowed"] {
            assert!(!text.contains(raw), "{text}");
        }
        assert!(e.hint().is_some(), "no hint: {text}");
        println!("{text}\n    {}", e.hint().unwrap());
        e
    };
    // All at once, because the MongoDB driver keeps trying for ten seconds.
    let cases = ["postgres", "mysql", "mongodb"].into_iter().flat_map(|kind| {
        [
            (kind, format!("127.0.0.1:{free}"), Place::Local, Some(Why::Refused)),
            (kind, "nowhere.invalid".into(), Place::Online(checked()), Some(Why::NoSuchHost)),
            (kind, format!("127.0.0.1:{closed}"), Place::Local, None),
            (kind, format!("127.0.0.1:{web}"), Place::Local, None),
        ]
    });
    futures_util::future::join_all(cases.map(async |(kind, at, place, expected)| {
        let e = explained(error(open(&format!("{kind}://u:p@{at}/x"), None, place).await));
        let Error::Unreachable(_, why) = &e else { panic!("{kind}: {e}") };
        assert!(expected.is_none_or(|expected| *why == expected), "{kind}: {e}");
    }))
    .await;
    let e =
        error(open(&link("pairbase", "127.0.0.1").replace("/connect", "/missing"), None, Place::Local).await);
    assert!(matches!(explained(e), Error::NoSuchDatabase(_)));

    let (good, _dir) = ssh(key("plain"));
    let to = |server: String| Ssh { server, ..good.clone() };
    for (server, why) in [
        (format!("me@127.0.0.1:{free}"), Why::Refused),
        ("me@nowhere.invalid".into(), Why::NoSuchHost),
        (format!("me@127.0.0.1:{closed}"), Why::HungUp),
    ] {
        let e = explained(Database::test_ssh(&to(server)).await.unwrap_err());
        assert!(matches!(&e, Error::SshUnreachable(_, w) if *w == why), "{e}");
    }
    let e = explained(Database::test_ssh(&to(format!("me@127.0.0.1:{web}"))).await.unwrap_err());
    assert!(matches!(e, Error::SshUnreachable(..)), "{e}");
    // The server behind the jump server is the one that is missing.
    let behind = Ssh { jump: Some(good.server.clone()), ..to(format!("me@127.0.0.1:{free}")) };
    let e = explained(Database::test_ssh(&behind).await.unwrap_err());
    assert!(matches!(e, Error::SshUnreachable(..)) && e.to_string().contains("jump server"), "{e}");
    // The test server only takes keys.
    let password = Ssh { sign_in: SignIn::Password("x".into()), ..good.clone() };
    let e = explained(Database::test_ssh(&password).await.unwrap_err());
    assert!(matches!(e, Error::SshNoPasswords(_)), "{e}");
    for name in ["stranger", "nothing", "plain.pub"] {
        explained(Database::test_ssh(&Ssh { sign_in: key(name), ..good.clone() }).await.unwrap_err());
    }
    let agent = SignIn::Agent { socket: Some(file("ssh/nothing.sock")) };
    explained(Database::test_ssh(&Ssh { sign_in: agent, ..good.clone() }).await.unwrap_err());
    let place = Place::Ssh { server: good, ssl: None };
    explained(error(open(&format!("postgres://u@localhost:{free}/x"), None, place).await));
}

#[tokio::test]
async fn refuses_links_it_can_not_keep_safe() {
    let (ssh, _dir) = ssh(key("plain"));
    let ssh = Place::Ssh { server: ssh, ssl: None };
    for (link, place) in [
        ("postgres://u@a,b/x", Place::Online(Ssl::default())),
        ("postgres://u@db/x?hostaddr=203.0.113.5", Place::Online(Ssl::default())),
        ("mongodb://a,b/x", ssh.clone()),
        ("mongodb+srv://a.example/x", ssh),
        ("mongodb+srv://a.example/x", Place::Local),
        ("mongodb://localhost/x?proxyHost=evil.example", Place::Local),
    ] {
        let e = error(open(link, None, place).await);
        assert!(matches!(e, Error::BadLink(_)), "{link}: {e}");
    }
}

#[tokio::test]
async fn ssl_is_not_quietly_dropped() {
    let (ssh, _dir) = ssh(key("plain"));
    for link in ["postgres://u@localhost/x?sslmode=require", "mongodb://localhost/x?tls=true"] {
        let e = error(open(link, None, Place::Ssh { server: ssh.clone(), ssl: None }).await);
        assert!(matches!(e, Error::SslWanted), "{link}: {e}");
    }
}

async fn test_ssl(link: &str, place: Place) -> Result<()> {
    Database::test_ssl(&Connection { link: link.into(), password: Some("wrong".into()), place }).await
}

#[tokio::test]
async fn ssl_can_be_tested_on_its_own() {
    // The user, password and database are all wrong, which must not matter.
    let pg = |host: &str| format!("postgres://nobody:wrong@{host}:{}/nothing", pg_port());
    let (ssh, _dir) = ssh(key("plain"));
    let behind = |ssl| Place::Ssh { server: ssh.clone(), ssl };
    let encrypt_only = Ssl { check: false, ..Default::default() };
    let safe = format!("mongodb://nobody:wrong@localhost:{}/x", mongo(true).await);

    for link in [&pg("localhost"), &safe] {
        test_ssl(link, Place::Online(checked())).await.unwrap();
        test_ssl(link, behind(Some(checked()))).await.unwrap();
        test_ssl(link, Place::Online(encrypt_only.clone())).await.unwrap();
        let e = test_ssl(link, Place::Online(Ssl::default())).await.unwrap_err();
        assert!(matches!(e, Error::NotTrusted(..)), "{e}");
        for off in [Place::Local, behind(None)] {
            assert!(matches!(test_ssl(link, off).await, Err(Error::SslOff)));
        }
    }
    let wrong_name = pg("127.0.0.1");
    for place in [Place::Online(checked()), behind(Some(checked()))] {
        let e = test_ssl(&wrong_name, place).await.unwrap_err();
        assert!(matches!(e, Error::NotTrusted(..)), "{e}");
    }
    let bad_ssh = Ssh { sign_in: key("stranger"), ..ssh.clone() };
    let e = test_ssl(&safe, Place::Ssh { server: bad_ssh, ssl: Some(checked()) }).await.unwrap_err();
    assert!(matches!(e, Error::SshRefused { .. }), "{e}");
}

#[tokio::test]
async fn ssl_test_explains_failures_and_sends_no_password() {
    // Says no to SSL, and remembers what else it was sent.
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let seen = tokio::spawn(async move {
        let (mut s, _) = server.accept().await.unwrap();
        s.read_exact(&mut [0; 8]).await.unwrap();
        s.write_all(b"N").await.unwrap();
        let mut rest = vec![];
        let _ = s.read_to_end(&mut rest).await;
        rest
    });
    let link = format!("postgres://u:secret@localhost:{port}/x");
    let e = test_ssl(&link, Place::Online(checked())).await.unwrap_err();
    assert!(matches!(e, Error::NoSsl(_)), "{e}");
    assert!(seen.await.unwrap().is_empty());
    let e = test_ssl(&link, Place::Online(checked())).await.unwrap_err();
    assert!(matches!(e, Error::Unreachable(..)), "{e}");

    // Wants a client certificate.
    let port = tls_server(true, true).await;
    let link = format!("mongodb://localhost:{port}/x");
    let e = test_ssl(&link, Place::Online(checked())).await.unwrap_err();
    assert!(matches!(e, Error::SslRefused(..)), "{e}");
    let client =
        Ssl { cert: Some(file("certs/client.crt")), key: Some(file("certs/client.key")), ..checked() };
    test_ssl(&link, Place::Online(client)).await.unwrap();
}

#[tokio::test]
async fn ssh_can_be_tested_on_its_own() {
    let (good, _dir) = ssh(key("plain"));
    Database::test_ssh(&good).await.unwrap();
    Database::test_ssh(&Ssh { jump: Some(good.server.clone()), ..good.clone() }).await.unwrap();
    let e = Database::test_ssh(&Ssh { sign_in: key("stranger"), ..good.clone() }).await.unwrap_err();
    assert!(matches!(e, Error::SshRefused { .. }), "{e}");
    let (new, _dir) = ssh(key("plain"));
    let e = Database::test_ssh(&Ssh { trust: vec![], ..new }).await.unwrap_err();
    assert!(matches!(e, Error::UnknownSshServer { .. }), "{e}");
}

/// An SSH server that takes a password, which OpenSSH only does as root.
#[derive(Clone)]
struct PasswordServer {
    /// Ask for the password as a question instead.
    asks: bool,
}

impl server::Handler for PasswordServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, russh::Error> {
        Ok(if !self.asks && (user, password) == ("me", "correct horse") {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }
    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, russh::Error> {
        let Some(mut answers) = response else {
            return Ok(Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            });
        };
        let right = answers.next().is_some_and(|a| &a[..] == b"correct horse");
        Ok(if self.asks && user == "me" && right { Auth::Accept } else { Auth::reject() })
    }
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), russh::Error> {
        let mut to = TcpStream::connect((host, port as u16)).await?;
        reply.accept().await;
        tokio::spawn(async move { copy_bidirectional(&mut channel.into_stream(), &mut to).await });
        Ok(())
    }
}

async fn password_server(asks: bool) -> SocketAddr {
    let mut config = server::Config::default();
    config.keys = vec![load_secret_key(file("ssh/host"), None).unwrap() as PrivateKey];
    config.auth_rejection_time = std::time::Duration::from_millis(50);
    config.methods =
        MethodSet::from(&[if asks { MethodKind::KeyboardInteractive } else { MethodKind::Password }][..]);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let running = server::run_stream(config.clone(), stream, PasswordServer { asks });
            tokio::spawn(async move { running.await?.await });
        }
    });
    address
}

#[tokio::test]
async fn ssh_signs_in_with_a_password() {
    for asks in [false, true] {
        let server = format!("me@{}", password_server(asks).await);
        let (right, _dir) = ssh(SignIn::Password("correct horse".into()));
        works(through(Ssh { server: server.clone(), ..right }, None).await.unwrap()).await;
        let (wrong, _dir) = ssh(SignIn::Password("battery".into()));
        let e = error(through(Ssh { server, ..wrong }, None).await);
        assert!(matches!(e, Error::SshRefused { .. }) && !e.to_string().contains("battery"), "{e}");
    }
}

/// Just enough of MongoDB to be connected to: it says hello.
async fn hello(mut s: impl AsyncRead + AsyncWrite + Unpin) -> std::io::Result<()> {
    loop {
        let mut head = [0; 16];
        s.read_exact(&mut head).await?;
        let number = |i: usize| i32::from_le_bytes(head[i..i + 4].try_into().unwrap());
        let (length, id, kind) = (number(0), number(4), number(12));
        s.read_exact(&mut vec![0; length as usize - 16]).await?;
        let reply: Document = doc! {"ok": 1, "isWritablePrimary": true, "ismaster": true, "setName": "x",
        "hosts": ["elsewhere.example:27017"], "me": "elsewhere.example:27017",
        "minWireVersion": 0, "maxWireVersion": 25, "maxBsonObjectSize": 16777216,
        "maxMessageSizeBytes": 48000000, "maxWriteBatchSize": 100000};
        let reply = mongodb::bson::to_vec(&reply).unwrap();
        // 2004 is the old kind of question, 2013 the new kind.
        let (answer, before) =
            if kind == 2004 { (1, [&[0; 16][..], &[1, 0, 0, 0]].concat()) } else { (2013, vec![0; 5]) };
        let mut out = vec![];
        for n in [(16 + before.len() + reply.len()) as i32, 1, id, answer] {
            out.extend(n.to_le_bytes());
        }
        out.extend(before);
        out.extend(reply);
        s.write_all(&out).await?;
    }
}

async fn mongo(ssl: bool) -> u16 {
    tls_server(ssl, false).await
}

async fn tls_server(ssl: bool, wants_client: bool) -> u16 {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(file("certs/ca.crt")).unwrap()).unwrap();
    let clients =
        rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone());
    let config =
        rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap();
    let config = if wants_client {
        config.with_client_cert_verifier(clients.build().unwrap())
    } else {
        config.with_no_client_auth()
    };
    let config = config
        .with_single_cert(
            vec![CertificateDer::from_pem_file(file("certs/server.crt")).unwrap()],
            PrivateKeyDer::from_pem_file(file("certs/server.key")).unwrap(),
        )
        .unwrap();
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let tls = tls.clone();
            tokio::spawn(async move {
                if ssl { hello(tls.accept(stream).await?).await } else { hello(stream).await }
            });
        }
    });
    port
}

#[tokio::test]
async fn mongodb_over_ssl_and_ssh() {
    let (plain, safe) = (mongo(false).await, mongo(true).await);
    let to = |port: u16, more: &str| format!("mongodb://localhost:{port}/shop{more}");
    let (ssh, _dir) = ssh(key("plain"));
    let behind = |ssl| Place::Ssh { server: ssh.clone(), ssl };
    let client =
        Ssl { cert: Some(file("certs/client.crt")), key: Some(file("certs/client.key")), ..checked() };

    open(&to(plain, ""), None, Place::Local).await.unwrap();
    open(&to(safe, "?tls=false"), None, Place::Online(checked())).await.unwrap();
    open(&to(safe, ""), None, Place::Online(client)).await.unwrap();
    let db = open(&to(plain, ""), None, behind(None)).await.unwrap();
    assert!(db.source().starts_with(&format!("mongodb://localhost:{plain}/shop through ")));
    open(&to(safe, ""), None, behind(Some(checked()))).await.unwrap();

    let (a, b) = (to(safe, ""), to(safe, "?tlsInsecure=true"));
    let (a, b) = tokio::join!(
        open(&a, None, Place::Online(Ssl::default())),
        open(&b, None, behind(Some(Ssl::default()))),
    );
    for e in [error(a), error(b)] {
        assert!(matches!(e, Error::NotTrusted(..)), "{e}");
    }
}

/// MySQL and MariaDB with SSL: the whole links, without a user.
fn mysql_servers() -> Vec<String> {
    env("PAIRBASE_TEST_MYSQL_SSL").split(' ').map(Into::into).collect()
}
fn mysql(server: &str, user: &str) -> String {
    server.replace("root@", &format!("{user}@")) + "/mysql"
}

/// Proves that the connection is encrypted, and that it can read.
async fn mysql_works(db: Result<Database>, encrypted: bool) {
    let mut db = db.unwrap();
    let page = db.query("SHOW SESSION STATUS LIKE 'Ssl_cipher'", false).await.unwrap();
    assert_eq!(page.rows[0].cells[1].text.as_ref().is_some_and(|t| !t.is_empty()), encrypted);
}

#[tokio::test]
async fn mysql_over_ssl_and_ssh() {
    let (ssh, _dir) = ssh(key("plain"));
    let behind = |ssl| Place::Ssh { server: ssh.clone(), ssl };
    let encrypt_only = Ssl { check: false, ..Default::default() };
    let client =
        Ssl { cert: Some(file("certs/client.crt")), key: Some(file("certs/client.key")), ..checked() };
    for server in mysql_servers() {
        let link = mysql(&server, "locked");
        let password = Some("p@ss/word");
        for place in [Place::Online(checked()), Place::Online(encrypt_only.clone()), behind(Some(checked()))]
        {
            mysql_works(open(&link, password, place).await, true).await;
        }
        mysql_works(open(&link, password, behind(None)).await, false).await;
        let e = error(open(&link, Some("wrong"), Place::Online(checked())).await);
        assert!(matches!(e, Error::SignInRefused(_)) && !e.to_string().contains("wrong"), "{e}");

        let e = error(open(&link, password, Place::Online(Ssl::default())).await);
        assert!(matches!(e, Error::NotTrusted(..)), "{e}");
        // The certificate is for "localhost", not for this address.
        let other = link.replace("localhost", "127.0.0.1");
        for place in [Place::Online(checked()), behind(Some(checked()))] {
            let e = error(open(&other, password, place).await);
            assert!(matches!(e, Error::NotTrusted(..)), "{e}");
        }
        // This user is refused without a certificate of its own.
        let link = mysql(&server, "certified");
        mysql_works(open(&link, None, Place::Online(client.clone())).await, true).await;
        assert!(open(&link, None, Place::Online(checked())).await.is_err());

        // Stopping a query needs a second way through SSH.
        let mut db = open(&mysql(&server, "locked"), password, behind(Some(checked()))).await.unwrap();
        let stopper = db.stopper().unwrap();
        let (done, _) = tokio::join!(db.query("SELECT SLEEP(20) + COUNT(*) FROM user", false), async {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            stopper.stop().await.unwrap();
        });
        assert!(done.is_err() || done.is_ok_and(|p| p.rows.len() == 1));
        assert!(db.answers().await);
    }
}

#[tokio::test]
async fn mysql_ssl_can_be_tested_on_its_own() {
    let (ssh, _dir) = ssh(key("plain"));
    for server in mysql_servers() {
        let link = mysql(&server, "nobody");
        test_ssl(&link, Place::Online(checked())).await.unwrap();
        test_ssl(&link, Place::Ssh { server: ssh.clone(), ssl: Some(checked()) }).await.unwrap();
        let e = test_ssl(&link, Place::Online(Ssl::default())).await.unwrap_err();
        assert!(matches!(e, Error::NotTrusted(..)), "{e}");
        assert!(matches!(test_ssl(&link, Place::Local).await, Err(Error::SslOff)));
    }
}

#[tokio::test]
async fn mysql_refuses_a_server_without_ssl() {
    // A greeting that doesn't offer SSL. Nothing may be sent back.
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let seen = tokio::spawn(async move {
        let mut all = vec![];
        for _ in 0..2 {
            let (mut s, _) = server.accept().await.unwrap();
            let mut hello = b"\x0a8.0.0\0\x01\0\0\0abcdefgh\0\xff\xf7\x21\x02\0\xff\x81\x15".to_vec();
            hello.extend([0; 10]);
            hello.extend(b"abcdefghijkl\0mysql_native_password\0");
            let mut packet = (hello.len() as u32).to_le_bytes()[..3].to_vec();
            packet.push(0);
            packet.extend(hello);
            s.write_all(&packet).await.unwrap();
            let _ = s.read_to_end(&mut all).await;
        }
        all
    });
    let link = format!("mysql://u:secret@localhost:{port}/x");
    let e = error(open(&link, None, Place::Online(checked())).await);
    assert!(!e.to_string().contains("secret"), "{e}");
    let e = test_ssl(&link, Place::Online(checked())).await.unwrap_err();
    assert!(matches!(e, Error::NoSsl(_)), "{e}");
    assert!(seen.await.unwrap().is_empty(), "something was sent without encryption");
}
