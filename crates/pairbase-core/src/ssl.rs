use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;

use crate::{Error, Place, Result, Ssl, Why, connection::expand, error::file_trouble, ssh::Tunnel};

const LIMIT: Duration = Duration::from_secs(10);

fn bad(path: &Path, why: impl ToString) -> Error {
    Error::BadFile(path.display().to_string(), why.to_string())
}

/// The same for a file that holds a certificate or a key.
fn bad_pem(path: &Path, e: rustls::pki_types::pem::Error) -> Error {
    match e {
        rustls::pki_types::pem::Error::Io(e) => bad(path, file_trouble(&e)),
        e => bad(path, e),
    }
}

fn certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let list = CertificateDer::pem_file_iter(path)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| bad_pem(path, e))?;
    if list.is_empty() { Err(bad(path, "there is no certificate in it")) } else { Ok(list) }
}

pub(crate) fn config(ssl: &Ssl) -> Result<ClientConfig> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let mut roots = RootCertStore::empty();
    match &ssl.ca {
        Some(path) => {
            let path = expand(path);
            for cert in certificates(&path)? {
                roots.add(cert).map_err(|e| bad(&path, e))?;
            }
        }
        None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    }
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Database(e.to_string()))?
        .with_root_certificates(roots);
    let mut config = match (&ssl.cert, &ssl.key) {
        (Some(cert), key) => {
            let cert = expand(cert);
            let key = key.as_deref().map_or_else(|| cert.clone(), expand);
            let secret = PrivateKeyDer::from_pem_file(&key).map_err(|e| match e {
                rustls::pki_types::pem::Error::NoItemsFound => bad(
                    &key,
                    "there is no private key in it, or the key has a passphrase, which isn't supported",
                ),
                e => bad_pem(&key, e),
            })?;
            builder.with_client_auth_cert(certificates(&cert)?, secret).map_err(|e| bad(&cert, e))?
        }
        (None, Some(key)) => return Err(bad(key, "a client key also needs its client certificate")),
        (None, None) => builder.with_no_client_auth(),
    };
    if !ssl.check {
        config.dangerous().set_certificate_verifier(Arc::new(EncryptOnly(provider)));
    }
    Ok(config)
}

/// How a kind of server gets to SSL.
#[derive(Clone, Copy)]
pub(crate) enum Greeting {
    /// It starts with it, as MongoDB does.
    Straight,
    Postgres,
    Mysql,
}

/// Tests SSL with each server, without signing in to the database.
pub(crate) async fn test(place: &Place, servers: &[(String, u16)], greeting: Greeting) -> Result<()> {
    let (ssl, ssh) = match place {
        Place::Online(ssl) => (ssl, None),
        Place::Ssh { server, ssl: Some(ssl) } => (ssl, Some(server)),
        _ => return Err(Error::SslOff),
    };
    let tls = TlsConnector::from(Arc::new(config(ssl)?));
    let tunnel = match ssh {
        Some(ssh) => Some(Tunnel::open(ssh).await?),
        None => None,
    };
    for (host, port) in servers {
        let host = host.trim_matches(['[', ']']);
        match &tunnel {
            Some(tunnel) => greet(&tls, tunnel.reach(host, *port).await?, host, greeting).await?,
            None => {
                let unreachable = |why: Why| Error::Unreachable(format!("{host}:{port}"), why);
                let stream = timeout(LIMIT, TcpStream::connect((host, *port)))
                    .await
                    .map_err(|_| unreachable(Why::Slow))?
                    .map_err(|e| unreachable((&e).into()))?;
                greet(&tls, stream, host, greeting).await?;
            }
        }
    }
    Ok(())
}

async fn greet(
    tls: &TlsConnector,
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    host: &str,
    greeting: Greeting,
) -> Result<()> {
    let refused = |e: std::io::Error| match e.get_ref().and_then(|c| c.downcast_ref::<rustls::Error>()) {
        Some(rustls::Error::InvalidCertificate(why)) => Error::NotTrusted(host.into(), why.to_string()),
        Some(why) => Error::SslRefused(host.into(), why.to_string()),
        None => Error::SslRefused(host.into(), Why::from(&e).to_string()),
    };
    let slow = |_| Error::SslRefused(host.into(), "it took too long to answer".into());
    let name = ServerName::try_from(host.to_owned()).map_err(|e| Error::BadLink(e.to_string()))?;
    let started = Instant::now();
    let mut stream = timeout(LIMIT, async {
        match greeting {
            Greeting::Straight => {}
            Greeting::Postgres => {
                // SSLRequest: its length, then a fixed code.
                stream.write_all(&[0, 0, 0, 8, 4, 210, 22, 47]).await.map_err(refused)?;
                if stream.read_u8().await.map_err(refused)? != b'S' {
                    return Err(Error::NoSsl(host.into()));
                }
            }
            Greeting::Mysql => ask_mysql(&mut stream, host).await?,
        }
        tls.connect(name, stream).await.map_err(refused)
    })
    .await
    .map_err(slow)??;
    // A server that wants another client certificate says so just after the
    // greeting. One that is happy waits for us, so silence is good news.
    let wait = Duration::from_millis(500).max(started.elapsed() * 2).min(LIMIT);
    match timeout(wait, stream.read_u8()).await {
        Ok(Err(e)) => Err(refused(e)),
        _ => Ok(()),
    }
}

/// MySQL speaks first and says whether it knows SSL. Then it wants to be asked.
async fn ask_mysql(stream: &mut (impl AsyncRead + AsyncWrite + Unpin), host: &str) -> Result<()> {
    let refused = |why: String| Error::SslRefused(host.into(), why);
    let failed = |e: std::io::Error| refused(Why::from(&e).to_string());
    // Three bytes of length and one that counts.
    let length = (stream.read_u32_le().await.map_err(failed)? & 0xff_ffff) as usize;
    if length > 10_000 {
        return Err(refused("it doesn't answer like a MySQL server".into()));
    }
    let mut hello = vec![0; length];
    stream.read_exact(&mut hello).await.map_err(failed)?;
    if hello.first() == Some(&0xff) {
        return Err(refused(String::from_utf8_lossy(hello.get(3..).unwrap_or_default()).into_owned()));
    }
    // The version ends with a zero. After 13 more bytes come two of abilities.
    let version = hello.iter().skip(1).position(|b| *b == 0).map(|i| i + 2);
    let able = version.and_then(|v| hello.get(v + 13..v + 15)).map(|b| u16::from_le_bytes([b[0], b[1]]));
    match able {
        Some(able) if hello[0] == 10 && able & 0x800 != 0 => {}
        Some(_) if hello[0] == 10 => return Err(Error::NoSsl(host.into())),
        _ => return Err(refused("it doesn't answer like a MySQL server".into())),
    }
    // SSLRequest: what we can do, the largest packet, a character set, zeros.
    let mut ask = vec![32, 0, 0, 1];
    ask.extend(0x0008_8a00_u32.to_le_bytes());
    ask.extend(0x0100_0000_u32.to_le_bytes());
    ask.push(45);
    ask.resize(36, 0);
    stream.write_all(&ask).await.map_err(failed)
}

/// Accepts any certificate. Only for people who chose "Encrypt only".
#[derive(Debug)]
struct EncryptOnly(Arc<CryptoProvider>);

impl ServerCertVerifier for EncryptOnly {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
