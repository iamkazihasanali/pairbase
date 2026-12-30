//! The private line between the app and `pairbase mcp`: a socket in a folder
//! that only this user can open. One connection carries one question and its
//! answer, each a line of JSON.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{Notify, Semaphore},
    time::timeout,
};

use crate::app::{App, Ask};

/// The longest question. Suggesting many new rows takes some room.
const LONGEST: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Call {
    who: String,
    ask: Value,
}

fn path(dir: &Path) -> PathBuf {
    dir.join("ai/socket")
}

/// Answers AI tools for as long as the app runs.
pub async fn serve(app: Arc<App>, dir: PathBuf) {
    match listen(&dir) {
        Ok((listener, _only)) => answer_all(app, listener).await,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            app.ai_trouble("Another Pairbase is already open, and AI tools talk to that one.".into());
        }
        Err(e) => app.ai_trouble(format!("AI tools can't reach Pairbase: {e}.")),
    }
}

/// The socket, and a lock that says no other Pairbase may take it over.
fn listen(dir: &Path) -> io::Result<(UnixListener, std::fs::File)> {
    use std::os::unix::fs::PermissionsExt;
    let path = path(dir);
    let folder = path.parent().unwrap_or(dir);
    std::fs::create_dir_all(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    let lock = std::fs::File::create(folder.join("lock"))?;
    lock.try_lock().map_err(io::Error::from)?;
    // Left over from last time. The lock says that nobody is using it.
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    Ok((UnixListener::bind(&path)?, lock))
}

async fn answer_all(app: Arc<App>, listener: UnixListener) {
    let places = Arc::new(Semaphore::new(32));
    loop {
        let Ok(place) = places.clone().acquire_owned().await else { return };
        match listener.accept().await {
            Ok((stream, _)) => {
                let app = app.clone();
                tokio::spawn(async move {
                    let _ = answer(&app, stream).await;
                    drop(place);
                });
            }
            // Out of files, for example. It may get better.
            Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
}

async fn answer(app: &Arc<App>, stream: UnixStream) -> io::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader.take(LONGEST));
    let mut line = vec![];
    timeout(Duration::from_secs(10), reader.read_until(b'\n', &mut line)).await??;
    let stop = Notify::new();
    let work = async {
        let call: Call =
            serde_json::from_slice(&line).map_err(|_| "this wasn't a complete question".to_owned())?;
        let ask: Ask =
            serde_json::from_value(call.ask).map_err(|e| format!("this can't be understood: {e}"))?;
        app.ai(&call.who, ask, &stop).await.map_err(|e| e.message)
    };
    let mut work = std::pin::pin!(work);
    let done = tokio::select! {
        done = &mut work => done,
        // Nothing more is ever sent, so this only ends when the tool hangs up.
        _ = reader.read_u8() => {
            stop.notify_one();
            work.await
        }
    };
    let answer = match done {
        Ok(value) => json!({ "ok": value }),
        Err(message) => json!({ "error": message }),
    };
    writer.write_all(format!("{answer}\n").as_bytes()).await
}

/// Asks the running app. The outer error means that it can't be reached.
pub async fn ask(dir: &Path, who: &str, ask: Value) -> io::Result<Result<Value, String>> {
    let mut stream = UnixStream::connect(path(dir)).await?;
    let call = serde_json::to_string(&Call { who: who.into(), ask })?;
    let lost = || io::Error::other("Pairbase closed before it could answer");
    stream.write_all(format!("{call}\n").as_bytes()).await.map_err(|_| lost())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).await.map_err(|_| lost())?;
    let mut answer: Value = serde_json::from_str(&line).map_err(|_| lost())?;
    Ok(match answer.get("error").and_then(Value::as_str) {
        Some(message) => Err(message.into()),
        None => Ok(answer["ok"].take()),
    })
}
