//! Everything the window can ask for. It knows nothing about the window
//! itself, so it can be tested without one.

mod ai;
mod import;

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as Lock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use pairbase_core::{
    Action, Alter, Approved, Cell, Change, Connection, Database, Entry, Error, Image, Journal, Look, Page,
    Place, Preview, RowChange, Step,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::{
    sync::{Mutex, Notify, OnceCell, OwnedMutexGuard},
    time::{sleep, timeout},
};
use uuid::Uuid;

use crate::tools::Tool;
pub use ai::Ask;
use ai::{Ai, Lasts, Level};

/// Where passwords are kept. In the app that is the computer's own keychain.
pub trait Vault: Send + Sync + 'static {
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn set(&self, id: &str, secret: &str) -> Result<(), String>;
    fn remove(&self, id: &str) -> Result<(), String>;
}

/// A request, with a number if it should be possible to stop it.
#[derive(Deserialize)]
pub struct Asked {
    #[serde(default)]
    job: Option<u64>,
    #[serde(flatten)]
    request: Request,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// The saved connections.
    List,
    /// Opens a new or changed connection and saves it once it works.
    Connect {
        #[serde(default)]
        id: Option<String>,
        name: String,
        to: Value,
        keep: bool,
        /// Show every database on the server, not only the one in the link.
        #[serde(default)]
        all: bool,
    },
    /// Saves a changed connection without opening it, so that it can be
    /// renamed or corrected while its database can't be reached.
    Save {
        id: String,
        name: String,
        to: Value,
        keep: bool,
        #[serde(default)]
        all: bool,
    },
    /// Stops the request with this number. Saving can't be stopped.
    Stop,
    /// Opens a saved connection.
    Open {
        id: String,
        #[serde(default)]
        secrets: Secrets,
        /// A fingerprint the person has just approved.
        #[serde(default)]
        trust: Option<String>,
    },
    /// Tries out all of a connection or one part of it. Saves nothing.
    Test {
        #[serde(default)]
        id: Option<String>,
        to: Value,
        part: Part,
        #[serde(default)]
        all: bool,
    },
    /// Forgets a connection and its passwords. The database is not touched.
    Forget {
        id: String,
    },
    /// The databases on the server of a connection. In the requests below,
    /// `connection/name` as the id reaches one of the others.
    Databases {
        id: String,
    },
    Tables {
        id: String,
    },
    Browse {
        id: String,
        look: Look,
    },
    Count {
        id: String,
        look: Look,
    },
    /// Facts about a table, or about the whole database without one.
    About {
        id: String,
        #[serde(default)]
        table: Option<Named>,
    },
    /// Changes how a table is built. Without `approved` this only answers with
    /// the SQL, and with exactly that SQL it runs. AI tools can't ask for this.
    Alter {
        id: String,
        table: Named,
        change: Alter,
        #[serde(default)]
        approved: Option<Vec<String>>,
    },
    /// The same for several changes at once, from the design of a diagram.
    AlterAll {
        id: String,
        steps: Vec<Step>,
        #[serde(default)]
        approved: Option<Vec<String>>,
        /// The design of an AI tool this started from.
        #[serde(default)]
        design: Option<Uuid>,
    },
    /// Every table and how they link, for a diagram.
    Map {
        id: String,
    },
    /// Only the desktop editor. Never exposed through the AI Ask enum.
    Editor {
        id: String,
        sql: String,
        #[serde(default)]
        confirmed: bool,
    },
    Query {
        id: String,
        sql: String,
    },
    /// One whole value of a query's result.
    Value {
        id: String,
        sql: String,
        row: usize,
        column: usize,
    },
    Preview {
        id: String,
        change: Change,
    },
    Apply {
        preview: Uuid,
        rows: Vec<usize>,
    },
    Discard {
        preview: Uuid,
    },
    History,
    Entry {
        entry: Uuid,
    },
    Undo {
        entry: Uuid,
    },
    /// Deletes one undo record, or all of them.
    Erase {
        entry: Option<Uuid>,
    },
    /// The changes AI tools want to make.
    AiWaiting,
    /// What AI tools may do.
    AiRules,
    /// Shares a database with AI tools, or stops that. With `every`, all
    /// databases on the server of a connection.
    AiLevel {
        id: String,
        level: Option<Level>,
        #[serde(default)]
        every: bool,
    },
    AiDesign {
        id: String,
        on: bool,
    },
    AiRevoke {
        rule: Uuid,
    },
    AiLook {
        change: Uuid,
    },
    AiApprove {
        change: Uuid,
        rows: Option<Vec<usize>>,
        lasts: Lasts,
    },
    AiReject {
        change: Uuid,
    },
    /// How to connect each AI tool to Pairbase, and which ones are.
    AiTools,
    /// Adds Pairbase to the settings of an AI tool.
    AiConnect {
        tool: Tool,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    All,
    Ssh,
    Ssl,
}

/// Which table.
#[derive(Deserialize)]
pub struct Named {
    #[serde(default)]
    schema: Option<String>,
    pub name: String,
}

/// What to write to a file.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// These columns of what `look` finds.
    Look { look: Look, fields: Vec<String> },
    /// The whole result of a query.
    Sql(String),
}

/// Passwords typed in because they were not remembered.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Secrets {
    password: Option<String>,
    ssh: Option<String>,
    phrase: Option<String>,
}

/// What went wrong, for showing to a person.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Problem {
    /// `asks` needs passwords, `fingerprint` needs an approval, and `stopped`
    /// was stopped on request.
    pub kind: &'static str,
    pub message: String,
    /// The part of the way to the database that failed: `ssh`, `ssl` or `database`,
    /// or `form` when nothing was tried yet.
    pub at: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Box<str>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<Box<str>>,
    /// What the person can do about it. Boxed, because errors are passed around a lot.
    #[expect(clippy::redundant_allocation)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<Box<&'static str>>,
}

type Result<T, E = Problem> = std::result::Result<T, E>;

pub fn problem(message: impl ToString) -> Problem {
    Problem { kind: "error", message: message.to_string(), at: "database", ..Default::default() }
}

fn stopped() -> Problem {
    Problem { kind: "stopped", ..problem("stopped") }
}

fn in_form(message: &str) -> Problem {
    Problem { at: "form", ..problem(message) }
}

impl From<Error> for Problem {
    fn from(e: Error) -> Self {
        use Error::*;
        let at = match &e {
            BadSshAddress(_)
            | BadSshFile(..)
            | SshUnreachable(..)
            | UnknownSshServer { .. }
            | SshServerChanged(_)
            | SshRefused { .. }
            | SshSecondStep(_)
            | KeyNeedsPassphrase(_)
            | WrongPassphrase(_)
            | NoSshAgent(_)
            | SshNoPasswords(_)
            | SshNoForwarding(_)
            | SshTooOld(_)
            | SshHungUp
            | Ssh(_) => "ssh",
            // SSH did its part. What is wrong is behind it.
            SshNoRoute { .. } => "database",
            // Only certificates and keys for SSL, or a SQLite file, which has no such tab.
            SslWanted | SslOff | SslNeeded | NoSsl(_) | SslRefused(..) | NotTrusted(..) | BadFile(..) => {
                "ssl"
            }
            UnknownLink => "form",
            _ => "database",
        };
        let fingerprint = match &e {
            UnknownSshServer { fingerprint, .. } => Some(fingerprint.as_str().into()),
            _ => None,
        };
        let kind = match &e {
            UnknownSshServer { .. } => "fingerprint",
            // It may have been saved, so nobody should say that it wasn't.
            Unclear(_) => "unclear",
            _ => "error",
        };
        let hint = e.hint().map(Box::new);
        Self { kind, at, fingerprint, hint, ..problem(e) }
    }
}

impl From<io::Error> for Problem {
    fn from(e: io::Error) -> Self {
        problem(e)
    }
}

/// A connection as it is written to disk: without any password.
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    id: String,
    name: String,
    to: Value,
    keep: bool,
    /// Show every database on the server.
    #[serde(default)]
    all: bool,
    /// As in [`Database::source`], to find the way back for an undo.
    source: String,
}

struct Open {
    db: Database,
    used: Instant,
    /// It stopped answering, so it has to be opened again.
    lost: bool,
}

/// An open connection. `to` has the passwords, to open it again.
#[derive(Clone)]
struct Slot {
    to: Arc<Value>,
    open: Arc<Mutex<Open>>,
}

impl Slot {
    fn new(db: Database, to: Value) -> Self {
        let open = Open { db, used: Instant::now(), lost: false };
        Self { to: Arc::new(to), open: Arc::new(Mutex::new(open)) }
    }
}

/// The connection of an id such as `connection/name`, and the other database
/// on its server, if it names one.
fn split_id(id: &str) -> (&str, Option<&str>) {
    id.split_once('/').map_or((id, None), |(id, name)| (id, Some(name)))
}

/// Opens a connection. With `all`, it finds a database by itself if the link
/// names none, and puts it into the link.
async fn reach(to: &mut Value, all: bool) -> Result<Database> {
    let ready = parse(to)?;
    if !all {
        return Ok(Database::open(&ready).await?);
    }
    let (db, link) = Database::open_any(&ready).await?;
    to["link"] = link.into();
    Ok(db)
}

/// Where the key for the undo records is kept in the vault.
const RECORDS: &str = "undo-records";

/// After this long without use, a connection is checked first.
const IDLE: Duration = Duration::from_secs(3);
/// How long a stopped request may take to let go of the connection.
const LET_GO: Duration = Duration::from_secs(5);
/// The database gives up on reads by itself before this.
const READ: Duration = Duration::from_secs(40);
/// Previews and files can be large and take several steps.
const LONG: Duration = Duration::from_secs(180);
/// Writing down a whole database.
const DUMP: Duration = Duration::from_secs(1800);
/// The largest file to import, in bytes.
const MAX_FILE: u64 = 100_000_000;
/// Saving is only given up when there is no hope left, because after that
/// nobody can say whether it worked.
const WRITE: Duration = Duration::from_secs(300);

pub struct App {
    dir: PathBuf,
    /// Opened when first needed, because its key is in the vault.
    journal: OnceCell<Journal>,
    vault: Arc<dyn Vault>,
    /// Something to tell the person once, when the window opens.
    notice: Option<String>,
    saved: Mutex<Vec<Saved>>,
    open: Mutex<HashMap<String, Slot>>,
    previews: Mutex<HashMap<Uuid, (String, Preview)>>,
    /// The requests that can be stopped right now.
    jobs: Lock<HashMap<u64, Arc<Notify>>>,
    ai: Ai,
}

/// A file that takes no more once it is halted. A database only hears a stop
/// while it runs a query, and a dump is many of them.
struct Halting<W> {
    file: W,
    halted: Arc<AtomicBool>,
}

impl<W> Halting<W> {
    fn check(&self) -> io::Result<()> {
        if self.halted.load(Ordering::Relaxed) { Err(io::Error::other("stopped")) } else { Ok(()) }
    }
}

impl<W: io::Write> io::Write for Halting<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check()?;
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.check()?;
        self.file.flush()
    }
}

/// Runs something that saves nothing until it is done, unless it is stopped.
async fn until<T>(stop: &Notify, work: impl Future<Output = T>) -> Result<T> {
    tokio::select! {
        biased;
        () = stop.notified() => Err(stopped()),
        done = work => Ok(done),
    }
}

impl App {
    pub fn new(dir: PathBuf, vault: impl Vault) -> Result<Arc<Self>> {
        fs::create_dir_all(&dir)?;
        let (saved, notice) = saved_list(&dir)?;
        Ok(Arc::new(Self {
            dir,
            journal: OnceCell::new(),
            vault: Arc::new(vault),
            notice,
            saved: Mutex::new(saved),
            open: Mutex::default(),
            previews: Mutex::default(),
            jobs: Lock::default(),
            ai: Ai::default(),
        }))
    }

    pub async fn run(self: &Arc<Self>, asked: Asked) -> Result<Value> {
        let jobs = || self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Request::Stop = asked.request {
            if let Some(stop) = asked.job.and_then(|job| jobs().get(&job).cloned()) {
                stop.notify_one();
            }
            return Ok(Value::Null);
        }
        let stop = Arc::new(Notify::new());
        if let Some(job) = asked.job {
            jobs().insert(job, stop.clone());
        }
        // On the heap, because all requests together are too big for a thread's stack.
        let done = Box::pin(self.answer(asked.request, &stop)).await;
        if let Some(job) = asked.job {
            jobs().remove(&job);
        }
        done
    }

    async fn answer(self: &Arc<Self>, request: Request, stop: &Notify) -> Result<Value> {
        Ok(match request {
            // Handled in `run`.
            Request::Stop => Value::Null,
            Request::List => {
                let saved = self.saved.lock().await;
                json!({ "connections": *saved, "key": default_key(), "notice": self.notice })
            }
            Request::Connect { id, name, to, keep, all } => {
                self.connect(id, name, to, (keep, all), stop).await?
            }
            Request::Save { id, name, to, keep, all } => {
                let (mut to, missing) = self.with_old_secrets(Some(&id), to).await?;
                // An empty one is asked for when it is next opened.
                for path in missing {
                    if let Some(slot) = to.pointer_mut(path) {
                        *slot = "".into();
                    }
                }
                parse(&to)?;
                // Until it is opened, nobody knows where a new address leads.
                let old = self.saved.lock().await.iter().find(|s| s.id == id).cloned();
                let old = old.ok_or_else(|| problem("this connection is gone"))?;
                let source = if server_of(&old.to) == server_of(&to) && old.to["link"] == strip_of(&to) {
                    old.source
                } else {
                    String::new()
                };
                let name = self.free_name(name, Some(&id)).await;
                let new = self.save(id, name, &to, (keep, all), source).await?;
                let mut open = self.open.lock().await;
                if open.get(&new.id).is_none_or(|slot| *slot.to != to) {
                    open.retain(|id, _| split_id(id).0 != new.id);
                }
                out(&new)
            }
            Request::Open { id, secrets, trust } => {
                self.open(&id, &secrets, trust, stop).await?;
                Value::Null
            }
            Request::Test { id, to, part, all } => {
                let (to, missing) = self.with_old_secrets(id.as_deref(), to).await?;
                let to = parse(&to)?;
                let work = async {
                    match (part, &to.place) {
                        (Part::All, _) if all => Database::open_any(&to).await.map(drop),
                        (Part::All, _) => Database::open(&to).await.map(drop),
                        (Part::Ssl, _) => Database::test_ssl(&to).await,
                        (Part::Ssh, Place::Ssh { server, .. }) => Database::test_ssh(server).await,
                        (Part::Ssh, _) => Err(Error::Unsupported("SSH".into(), "it isn't used here".into())),
                    }
                };
                until(stop, work).await?.map_err(|e| not_sent(e, &missing))?;
                Value::Null
            }
            Request::Forget { id } => {
                self.ai_forget(&id).await?;
                // The passwords go first: if that fails, the connection is still listed.
                self.in_vault(&id, |vault, id| vault.remove(id)).await?;
                let mut saved = self.saved.lock().await;
                let rest: Vec<Saved> = saved.iter().filter(|s| s.id != id).cloned().collect();
                self.write(&rest)?;
                *saved = rest;
                self.open.lock().await.retain(|other, _| split_id(other).0 != id);
                Value::Null
            }
            Request::Databases { id } => {
                out(self.read(&id, READ, stop, async |db| db.databases().await).await?)
            }
            Request::Tables { id } => out(self.read(&id, READ, stop, async |db| db.tables().await).await?),
            Request::Browse { id, look } => {
                out(self.read(&id, READ, stop, async move |db| db.browse(&look).await).await?)
            }
            Request::Count { id, look } => {
                out(self.read(&id, READ, stop, async move |db| db.count(&look).await).await?)
            }
            Request::About { id, table } => {
                let about = async move |db: &mut Database| {
                    db.about(table.as_ref().map(|t| (t.schema.as_deref(), t.name.as_str()))).await
                };
                out(self.read(&id, READ, stop, about).await?)
            }
            Request::Alter { id, table, change, approved } => {
                let at = (table.schema.as_deref(), table.name.as_str());
                if approved.is_none() {
                    let plan = async |db: &mut Database| db.alter(at, &change, None).await;
                    return Ok(out(self.read(&id, READ, stop, plan).await?));
                }
                let mut open = self.ready(&id, Duration::ZERO, stop).await?;
                let work = timeout(WRITE, open.db.alter(at, &change, approved.as_deref())).await;
                out(finished(work, &mut open)?)
            }
            Request::AlterAll { id, steps, approved, design } => {
                if approved.is_none() {
                    let plan = async |db: &mut Database| db.alter_all(&steps, None).await;
                    return Ok(out(self.read(&id, READ, stop, plan).await?));
                }
                let mut open = self.ready(&id, Duration::ZERO, stop).await?;
                if let Some(design) = design {
                    self.ai.design_starts(design);
                }
                let work = timeout(WRITE, open.db.alter_all(&steps, approved.as_deref())).await;
                let done = finished(work, &mut open);
                if let Some(design) = design {
                    self.ai.design_ends(design, &done);
                }
                out(done?)
            }
            Request::Map { id } => out(self.read(&id, READ, stop, async |db| db.map().await).await?),
            Request::Editor { id, sql, confirmed } => {
                let mut open = self.ready(&id, IDLE, stop).await?;
                if let Some(verb) = open.db.editor_change(&sql)? {
                    if !confirmed {
                        return Ok(json!({"review": verb}));
                    }
                    let result = timeout(WRITE, open.db.execute_change(&sql)).await;
                    let outcome = finished(result, &mut open);
                    // Do not reuse session state left by user-authored SQL.
                    open.lost = true;
                    json!({"affected": outcome?, "verb": verb})
                } else {
                    let page = Self::read_with(open, READ, stop, async move |db| db.query(&sql, false).await)
                        .await?;
                    json!({"page": page})
                }
            }
            Request::Query { id, sql } => {
                out(self.read(&id, READ, stop, async move |db| db.query(&sql, false).await).await?)
            }
            Request::Value { id, sql, row, column } => out(self
                .read(&id, READ, stop, async move |db| db.query_value(&sql, row, column).await)
                .await?),
            Request::Preview { id, change } => self.preview(id, change, stop).await?,
            Request::Apply { preview, rows } => {
                let found = self.previews.lock().await.get(&preview).cloned();
                let (id, change) = found.ok_or_else(|| problem("this preview is no longer open"))?;
                // Before anything is locked: the keychain may ask the person first.
                let journal = self.journal().await?;
                let mut open = self.ready(&id, Duration::ZERO, stop).await?;
                let work = timeout(WRITE, open.db.apply(journal, &change, &Approved::Only(rows))).await;
                let entry = finished(work, &mut open)?;
                self.previews.lock().await.remove(&preview);
                summary(&entry)
            }
            Request::Discard { preview } => {
                self.previews.lock().await.remove(&preview);
                Value::Null
            }
            Request::History => {
                let (entries, damaged) = self.journal().await?.list()?;
                json!({ "entries": entries.iter().map(summary).collect::<Value>(), "damaged": damaged })
            }
            Request::Entry { entry } => {
                let entry = self.journal().await?.get(entry)?;
                let mut shown = summary(&entry);
                shown["rows"] = rows(&entry.rows)?;
                shown
            }
            Request::Undo { entry } => summary(&self.undo(entry, stop).await?),
            Request::Erase { entry } => {
                let journal = self.journal().await?;
                entry.map_or_else(|| journal.erase_all(), |id| journal.erase(id))?;
                Value::Null
            }
            Request::AiWaiting => self.ai_waiting(),
            Request::AiRules => self.ai_rules().await?,
            Request::AiLevel { id, level, every } => self.ai_level(id, level, every).await?,
            Request::AiDesign { id, on } => self.ai_design(id, on).await?,
            Request::AiRevoke { rule } => self.ai_revoke(rule).await?,
            Request::AiLook { change } => self.ai_look(change)?,
            Request::AiApprove { change, rows, lasts } => self.ai_approve(change, rows, lasts).await?,
            Request::AiReject { change } => self.ai_reject(change),
            Request::AiTools => crate::tools::list(),
            Request::AiConnect { tool } => {
                tool.connect().map_err(problem)?;
                crate::tools::list()
            }
        })
    }

    async fn preview(&self, id: String, change: Change, stop: &Notify) -> Result<Value> {
        let preview = self.read(&id, LONG, stop, async move |db| db.preview(change).await).await?;
        let token = Uuid::new_v4();
        let shown = json!({ "id": token, "rows": rows(preview.rows())? });
        self.previews.lock().await.insert(token, (id.clone(), preview.via(id)));
        Ok(shown)
    }

    /// Shows what adding the rows of a CSV or JSON file would do.
    pub async fn import(&self, id: String, table: Named, path: &Path) -> Result<Value> {
        let never = Notify::new();
        if fs::metadata(path)?.len() > MAX_FILE {
            return Err(problem(
                "this file is larger than 100 MB, which is the limit; split it into smaller ones",
            ));
        }
        let look =
            Look { schema: table.schema.clone(), table: table.name.clone(), limit: 1, ..Look::default() };
        let page = self.read(&id, READ, &never, async move |db| db.browse(&look).await).await?;
        if let Some(why) = page.locked {
            return Err(problem(why));
        }
        let link = self.stored(&id).await?["link"].as_str().unwrap_or_default().to_owned();
        let ending = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
        let csv = !matches!(ending.as_str(), "json" | "ndjson" | "jsonl");
        let rows = import::rows(&fs::read(path)?, csv, &page.fields, link.starts_with("mongodb"))?;
        let change = Change { schema: table.schema, table: table.name, action: Action::Insert { rows } };
        self.preview(id, change, &never).await
    }

    /// Writes a table, or a whole database without one, to a file as SQL. It
    /// uses a connection of its own, so that the window can go on with the usual one.
    pub async fn dump(&self, id: &str, table: Option<Named>, job: u64, path: &Path) -> Result<Value> {
        let jobs = || self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let stop = Arc::new(Notify::new());
        jobs().insert(job, stop.clone());
        // Half a dump must not look like a whole one, or replace an older one.
        let mut half = path.as_os_str().to_owned();
        half.push(".part");
        let half = PathBuf::from(half);
        let halted = Arc::new(AtomicBool::new(false));
        let work = async {
            drop(self.ready(id, IDLE, &stop).await?);
            let to = self.open.lock().await.get(id).map(|slot| slot.to.clone());
            let to = to.ok_or_else(|| problem("the connection was closed"))?;
            let db = until(&stop, Box::pin(Database::open(&parse(&to)?))).await??;
            let slot = Slot::new(db, (*to).clone());
            let file = Halting { file: io::BufWriter::new(private(&half)?), halted: halted.clone() };
            let dump = async move |db: &mut Database| {
                db.dump(table.as_ref().map(|t| (t.schema.as_deref(), t.name.as_str())), Box::new(file)).await
            };
            let halt = Notify::new();
            let watch = async {
                stop.notified().await;
                halted.store(true, Ordering::Relaxed);
                halt.notify_one();
                std::future::pending().await
            };
            let done = tokio::select! {
                done = Self::read_in(slot, DUMP, &halt, dump) => done,
                never = watch => never,
            };
            let done = done.map_err(|e| if halted.load(Ordering::Relaxed) { stopped() } else { e })?;
            fs::rename(&half, path)?;
            Ok(out(done))
        };
        let done = Box::pin(work).await;
        jobs().remove(&job);
        if done.is_err() {
            let _ = fs::remove_file(&half);
        }
        done
    }

    /// Undoes a change with the connection that made it. If that one is gone
    /// or may no longer do it, any other to the same database will do.
    async fn undo(&self, id: Uuid, stop: &Notify) -> Result<Entry> {
        let journal = self.journal().await?;
        let Entry { source, via, .. } = journal.get(id)?;
        let mut ways: Vec<String> =
            self.saved.lock().await.iter().filter(|s| s.source == source).map(|s| s.id.clone()).collect();
        // It may have been made in another database than the one it starts with.
        if let Some(via) = &via
            && let (id, Some(_)) = split_id(via)
            && self.saved.lock().await.iter().any(|s| s.id == id)
        {
            ways.push(via.clone());
        }
        ways.sort_by_key(|way| Some(way) != via.as_ref());
        let mut refused = None;
        for way in ways {
            let mut open = self.ready(&way, Duration::ZERO, stop).await?;
            // The connection may lead to another server by now.
            if open.db.source() != source {
                continue;
            }
            let work = timeout(WRITE, open.db.undo(journal, id)).await;
            match work {
                Ok(Err(e @ Error::NoPermission(_))) => {
                    refused.get_or_insert(e);
                }
                work => return finished(work, &mut open),
            }
        }
        Err(refused.map_or_else(
            || problem(format!("the connection to {source} is gone; connect it again to undo this")),
            Problem::from,
        ))
    }

    /// Writes rows to a file, as CSV or JSON, and returns their number and
    /// whether there were more than the limit.
    pub async fn export(&self, id: &str, what: What, csv: bool, path: &Path) -> Result<Value> {
        let never = Notify::new();
        let (page, fields): (Page, _) = match what {
            What::Look { mut look, fields } => {
                look.full = true;
                look.offset = 0;
                look.limit = pairbase_core::MAX_ROWS;
                (self.read(id, LONG, &never, async move |db| db.browse(&look).await).await?, Some(fields))
            }
            What::Sql(sql) => {
                (self.read(id, LONG, &never, async move |db| db.query(&sql, true).await).await?, None)
            }
        };
        let columns: Vec<(usize, String)> = match fields {
            Some(fields) => fields
                .into_iter()
                .filter_map(|f| page.fields.iter().position(|p| p.name == f).map(|i| (i, f)))
                .collect(),
            None => {
                // A query may give two columns the same name.
                let mut taken: Vec<(usize, String)> = vec![];
                for (i, field) in page.fields.iter().enumerate() {
                    let names = std::iter::once(field.name.clone())
                        .chain((2..).map(|n| format!("{}_{n}", field.name)));
                    let mut free = names.skip_while(|n| taken.iter().any(|(_, t)| t == n));
                    taken.extend(free.next().map(|name| (i, name)));
                }
                taken
            }
        };
        let mut text = String::new();
        if csv {
            let line = |cells: Vec<String>| cells.join(",") + "\r\n";
            text += &line(columns.iter().map(|(_, f)| quoted(f)).collect());
            for row in &page.rows {
                let cells = columns.iter().map(|(i, _)| row.cells[*i].text.as_deref().map(quoted));
                text += &line(cells.map(Option::unwrap_or_default).collect());
            }
        } else {
            let rows: Vec<Map<String, Value>> = page
                .rows
                .iter()
                .map(|row| columns.iter().map(|(i, f)| (f.clone(), as_json(&row.cells[*i]))).collect())
                .collect();
            text = serde_json::to_string_pretty(&rows).map_err(problem)?;
        }
        private(path)?.write_all(text.as_bytes())?;
        Ok(json!({ "rows": page.rows.len(), "more": page.more }))
    }

    async fn connect(
        &self,
        id: Option<String>,
        name: String,
        to: Value,
        (keep, all): (bool, bool),
        stop: &Notify,
    ) -> Result<Value> {
        let (mut to, missing) = self.with_old_secrets(id.as_deref(), to).await?;
        without_secrets(&to)?;
        let db = until(stop, Box::pin(reach(&mut to, all))).await?.map_err(|e| not_sent(e, &missing))?;
        let name = self.free_name(name, id.as_deref()).await;
        let id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let new = self.save(id, name, &to, (keep, all), db.source().to_owned()).await?;
        let mut open = self.open.lock().await;
        open.retain(|id, _| split_id(id).0 != new.id);
        open.insert(new.id.clone(), Slot::new(db, to));
        Ok(out(&new))
    }

    /// The undo records. They are encrypted with a key that is made once and
    /// kept in the vault.
    async fn journal(&self) -> Result<&Journal> {
        let open = async || {
            let key = self
                .in_vault(RECORDS, |vault, id| {
                    if let Some(key) = vault.get(id)? {
                        return Ok(key);
                    }
                    let key = pairbase_core::new_key().map_err(|e| e.to_string())?;
                    let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
                    vault.set(id, &key)?;
                    Ok(key)
                })
                .await?;
            let bytes = (0..key.len()).step_by(2).map(|i| u8::from_str_radix(key.get(i..i + 2)?, 16).ok());
            let bytes: Option<[u8; 32]> = bytes.collect::<Option<Vec<_>>>().and_then(|b| b.try_into().ok());
            let key = bytes.ok_or_else(|| problem("the key for the undo records is damaged"))?;
            Ok(Journal::encrypted(self.dir.join("changes"), &key)?)
        };
        self.journal.get_or_try_init(open).await
    }

    /// This name, with a number if another connection already has it.
    async fn free_name(&self, name: String, id: Option<&str>) -> String {
        let saved = self.saved.lock().await;
        let taken = |n: &str| saved.iter().any(|s| Some(s.id.as_str()) != id && s.name == n);
        let numbered = (2..).map(|n| format!("{name} {n}"));
        std::iter::once(name.clone()).chain(numbered).find(|n| !taken(n)).unwrap_or(name)
    }

    /// Writes a connection to the list, and its passwords to the vault.
    async fn save(
        &self,
        id: String,
        name: String,
        to: &Value,
        (keep, all): (bool, bool),
        source: String,
    ) -> Result<Saved> {
        let new = Saved { id, name, to: without_secrets(to)?, keep, all, source };
        let old = self.saved.lock().await.iter().find(|s| s.id == new.id).map(|s| s.source.clone());
        if old.is_some_and(|old| !old.is_empty() && old != new.source) {
            // What AI tools may do was meant for the other database.
            self.ai_forget(&new.id).await?;
        }
        if keep && !asks(to).is_empty() {
            let secret = to.to_string();
            self.in_vault(&new.id, move |vault, id| vault.set(id, &secret)).await?;
        } else {
            self.in_vault(&new.id, |vault, id| vault.remove(id)).await?;
        }
        let mut saved = self.saved.lock().await;
        let mut all = saved.clone();
        match all.iter_mut().find(|s| s.id == new.id) {
            Some(old) => *old = new.clone(),
            None => all.push(new.clone()),
        }
        self.write(&all)?;
        *saved = all;
        drop(saved);
        self.ai_reconnect(&new.id).await;
        Ok(new)
    }

    async fn open(&self, id: &str, secrets: &Secrets, trust: Option<String>, stop: &Notify) -> Result<()> {
        let mut to = self.stored(id).await?;
        let mut typed_in = false;
        for (path, typed) in SECRETS.iter().zip([&secrets.password, &secrets.ssh, &secrets.phrase]) {
            if let (Some(typed), Some(slot)) = (typed, to.pointer_mut(path)) {
                *slot = typed.as_str().into();
                typed_in = true;
            }
        }
        let missing = asks(&to).into_iter().filter(|(_, value)| value.is_none()).map(|(name, _)| name);
        let missing: Vec<_> = missing.collect();
        if !missing.is_empty() {
            let id = Some(split_id(id).0.into());
            return Err(Problem { kind: "asks", id, asks: missing, ..problem("the password is needed") });
        }
        if let (Some(trust), Some(server)) = (trust, to.pointer_mut("/place/ssh/server")) {
            server["trust"] = json!([trust]);
        }
        let old = self.saved.lock().await.iter().find(|s| s.id == id).cloned();
        let db = until(stop, Box::pin(reach(&mut to, old.as_ref().is_some_and(|s| s.all))))
            .await?
            .map_err(|e| Problem { id: Some(split_id(id).0.into()), ..e })?;
        if let Some(old) = old
            && (old.source != db.source() || typed_in && old.keep)
        {
            self.save(old.id, old.name, &to, (old.keep, old.all), db.source().to_owned()).await?;
        }
        let mut open = self.open.lock().await;
        if let (one, Some(_)) = split_id(id) {
            // Looking through many databases shouldn't use up the server's connections.
            open.retain(|other, slot| {
                let (other, name) = split_id(other);
                other != one || name.is_none() || slot.open.try_lock().is_err()
            });
        }
        open.insert(id.to_owned(), Slot::new(db, to));
        Ok(())
    }

    /// An open connection that is alive, opened again if it was lost. One that
    /// was used within `idle` is trusted without asking the server.
    async fn ready(&self, id: &str, idle: Duration, stop: &Notify) -> Result<OwnedMutexGuard<Open>> {
        let find = async || self.open.lock().await.get(id).cloned();
        let slot = match find().await {
            Some(slot) => slot,
            None => {
                self.open(id, &Secrets::default(), None, stop).await?;
                find().await.ok_or_else(|| problem("the connection was closed"))?
            }
        };
        Self::awake(slot, idle, stop).await
    }

    async fn awake(slot: Slot, idle: Duration, stop: &Notify) -> Result<OwnedMutexGuard<Open>> {
        let work = async {
            let mut now = slot.open.lock_owned().await;
            let alive =
                !now.lost && !now.db.is_closed() && (now.used.elapsed() < idle || now.db.answers().await);
            if !alive {
                now.lost = true;
                now.db = Box::pin(Database::open(&parse(&slot.to)?)).await?;
                now.lost = false;
            }
            now.used = Instant::now();
            Ok(now)
        };
        until(stop, work).await?
    }

    /// Asks an open database for something. This never waits forever, and
    /// stopping it leaves the connection usable.
    async fn read<T>(
        &self,
        id: &str,
        limit: Duration,
        stop: &Notify,
        work: impl AsyncFnOnce(&mut Database) -> Result<T, Error>,
    ) -> Result<T> {
        let open = self.ready(id, IDLE, stop).await?;
        Self::read_with(open, limit, stop, work).await
    }

    async fn read_in<T>(
        slot: Slot,
        limit: Duration,
        stop: &Notify,
        work: impl AsyncFnOnce(&mut Database) -> Result<T, Error>,
    ) -> Result<T> {
        let open = Self::awake(slot, IDLE, stop).await?;
        Self::read_with(open, limit, stop, work).await
    }

    async fn read_with<T>(
        mut open: OwnedMutexGuard<Open>,
        limit: Duration,
        stop: &Notify,
        work: impl AsyncFnOnce(&mut Database) -> Result<T, Error>,
    ) -> Result<T> {
        let stopper = open.db.stopper();
        let (done, asked) = {
            let mut work = Box::pin(work(&mut open.db));
            let asked = tokio::select! {
                biased;
                done = &mut work => return done.map_err(Problem::from),
                () = stop.notified() => true,
                () = sleep(limit) => false,
            };
            let done = match stopper {
                Some(stopper) => {
                    let (_, done) = tokio::join!(stopper.stop(), timeout(LET_GO, &mut work));
                    done.ok()
                }
                // Dropping it is enough.
                None => Some(Err(Error::Stopped)),
            };
            (done, asked)
        };
        match done {
            Some(done) => {
                // A round trip, so that a late stop can't hit the next request.
                open.lost = !open.db.answers().await;
                open.used = Instant::now();
                done.map_err(|e| if asked && matches!(e, Error::Stopped) { stopped() } else { e.into() })
            }
            None => {
                open.lost = true;
                Err(if asked {
                    stopped()
                } else {
                    problem("the database stopped answering; try again to reconnect")
                })
            }
        }
    }

    /// A saved connection, with its passwords if they were remembered. A
    /// password that is needed but missing is `null`.
    async fn stored(&self, id: &str) -> Result<Value> {
        let (id, name) = split_id(id);
        let Some(name) = name else { return self.stored_one(id).await };
        // The open connection knows passwords that aren't remembered.
        let slot = self.open.lock().await.get(id).cloned();
        let mut to = match slot {
            Some(slot) => (*slot.to).clone(),
            None => self.stored_one(id).await?,
        };
        to["link"] = pairbase_core::with_database(to["link"].as_str().unwrap_or_default(), name).into();
        Ok(to)
    }

    async fn stored_one(&self, id: &str) -> Result<Value> {
        let saved = self.saved.lock().await.iter().find(|s| s.id == id).cloned();
        let saved = saved.ok_or_else(|| problem("this connection is gone"))?;
        if saved.keep
            && !asks(&saved.to).is_empty()
            && let Some(text) = self.in_vault(id, |vault, id| vault.get(id)).await?
        {
            return serde_json::from_str(&text).map_err(|_| problem("the stored passwords are damaged"));
        }
        Ok(saved.to)
    }

    /// When a saved connection is changed, passwords left blank stay the same,
    /// but only for the same server and user. Otherwise a typing mistake would
    /// send them to a stranger. Also returns the ones left out for that.
    async fn with_old_secrets(&self, id: Option<&str>, mut to: Value) -> Result<(Value, Vec<&'static str>)> {
        let Some(id) = id else { return Ok((to, vec![])) };
        let slot = self.open.lock().await.get(id).cloned();
        let old = match slot {
            Some(slot) => (*slot.to).clone(),
            None => self.stored(id).await?,
        };
        let link = to["link"].as_str().unwrap_or_default();
        let in_link = has_password(link)?;
        let mut missing = vec![];
        for path in SECRETS {
            let mut value = old.pointer(path).and_then(Value::as_str).map(str::to_owned);
            let same = if path == SECRETS[0] {
                value = value.or_else(|| password_in(old["link"].as_str()?));
                server_of(&old) == server_of(&to)
            } else {
                gate_of(&old) == gate_of(&to) && (path != SECRETS[2] || key_of(&old) == key_of(&to))
            };
            if path == SECRETS[0] && in_link {
                continue;
            }
            if let Some(slot) = to.pointer_mut(path)
                && slot.as_str().is_none_or(str::is_empty)
                && let Some(value) = value
            {
                if same {
                    *slot = value.into();
                } else {
                    missing.push(path);
                }
            }
        }
        Ok((to, missing))
    }

    async fn in_vault<T: Send + 'static>(
        &self,
        id: &str,
        work: impl FnOnce(&dyn Vault, &str) -> Result<T, String> + Send + 'static,
    ) -> Result<T> {
        // The computer may stop to ask the person, so this must not hold up the rest.
        let (vault, id) = (self.vault.clone(), id.to_owned());
        let done = tokio::task::spawn_blocking(move || work(&*vault, &id)).await.map_err(problem)?;
        done.map_err(|e| problem(format!("the keychain can't be used: {e}")))
    }

    fn write(&self, saved: &[Saved]) -> Result<()> {
        write_list(&self.dir, saved)
    }
}

/// The saved connections. A damaged list is kept aside instead of stopping
/// the app, and what can still be read of it is used.
fn saved_list(dir: &Path) -> Result<(Vec<Saved>, Option<String>)> {
    let file = dir.join("connections.json");
    let text = match fs::read(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((vec![], None)),
        Err(e) => return Err(problem(format!("the list of connections can't be opened: {e}"))),
    };
    let list: Option<Vec<Value>> = serde_json::from_slice(&text).ok();
    let whole = list.as_ref().map(Vec::len);
    let saved: Vec<Saved> =
        list.unwrap_or_default().into_iter().filter_map(|s| serde_json::from_value(s).ok()).collect();
    if whole == Some(saved.len()) {
        return Ok((saved, None));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = dir.join(format!("connections-damaged-{now}.json"));
    fs::rename(&file, &aside)?;
    write_list(dir, &saved)?;
    let what =
        if saved.is_empty() { "The list of your connections is" } else { "Some of your connections are" };
    Ok((
        saved,
        Some(format!("{what} damaged and can't be read. The old file is kept as {}.", aside.display())),
    ))
}

fn write_list(dir: &Path, saved: &[Saved]) -> Result<()> {
    let tmp = dir.join("connections.tmp");
    let mut file = private(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(saved).map_err(problem)?)?;
    file.sync_all()?;
    Ok(fs::rename(tmp, dir.join("connections.json"))?)
}

/// What came of saving, if the database ever said.
fn finished<T>(work: Result<Result<T, Error>, tokio::time::error::Elapsed>, open: &mut Open) -> Result<T> {
    open.used = Instant::now();
    open.lost = work.is_err();
    match work {
        Ok(done) => Ok(done?),
        Err(_) => Err(Problem {
            kind: "unclear",
            ..problem(
                "the database stopped answering while saving, so check the table to see whether this went through",
            )
        }),
    }
}

/// Says why the saved password didn't help.
fn not_sent(e: impl Into<Problem>, missing: &[&str]) -> Problem {
    let mut problem = e.into();
    if !missing.is_empty() && problem.kind == "error" {
        problem.message +=
            ". The server or user changed, so the saved password wasn't sent there. Type it again";
    }
    problem
}

/// Who gets the database password: the server and user, and the way there.
fn server_of(to: &Value) -> (String, Option<String>) {
    let link = strip_of(to);
    let (scheme, rest) = link.split_once("://").unwrap_or(("", &link));
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (user, host) = rest[..end].rsplit_once('@').unwrap_or(("", &rest[..end]));
    let (scheme, port) = match scheme {
        "postgres" | "postgresql" => ("postgres", ":5432"),
        "mysql" | "mariadb" => ("mysql", ":3306"),
        "mongodb" => (scheme, ":27017"),
        _ => (scheme, ""),
    };
    let host = host.to_lowercase();
    // These can name another server or user than the one in front.
    let (_, options) = rest.split_once('?').unwrap_or_default();
    let mut more: Vec<_> = options
        .split('&')
        .filter(|o| matches!(o.split('=').next(), Some("host" | "hostaddr" | "port" | "user" | "authSource")))
        .collect();
    more.sort_unstable();
    let user = decoded(user).unwrap_or_else(|| user.into());
    (
        format!("{scheme}://{user}@{}?{}", host.strip_suffix(port).unwrap_or(&host), more.join("&")),
        gate_of(to),
    )
}

/// Who gets the SSH password: the SSH server and the one before it.
fn gate_of(to: &Value) -> Option<String> {
    let server = to.pointer("/place/ssh/server")?;
    let text = |name: &str| server[name].as_str().unwrap_or_default();
    let plain = |address: &str| address.strip_suffix(":22").unwrap_or(address).to_lowercase();
    Some(format!("{} {}", plain(text("server")), plain(text("jump"))))
}

fn key_of(to: &Value) -> Option<&Value> {
    to.pointer("/place/ssh/server/sign_in/key/file")
}

fn strip_of(to: &Value) -> String {
    strip(to["link"].as_str().unwrap_or_default())
}

fn out(value: impl Serialize) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

/// Never repeats the value in the error, since it may hold a password.
fn parse(to: &Value) -> Result<Connection> {
    let mut to = to.clone();
    // `null` marks a password that is still missing.
    if to.pointer("/place/ssh/server/sign_in/password").is_some_and(Value::is_null) {
        to["place"]["ssh"]["server"]["sign_in"]["password"] = "".into();
    }
    serde_json::from_value(to).map_err(|_| in_form("the connection details are incomplete"))
}

const SECRETS: [&str; 3] =
    ["/password", "/place/ssh/server/sign_in/password", "/place/ssh/server/sign_in/key/passphrase"];

/// The passwords a connection needs. `without_secrets` leaves an empty
/// password in place, and that marks the ones to ask for.
fn asks(to: &Value) -> Vec<(&'static str, Option<&str>)> {
    let names = ["password", "ssh", "phrase"];
    let found = SECRETS.iter().zip(names).filter_map(|(path, name)| {
        let text = to.pointer(path)?.as_str()?;
        Some((name, Some(text).filter(|t| !t.is_empty())))
    });
    let mut found: Vec<_> = found.collect();
    let link = to["link"].as_str().unwrap_or_default();
    if !found.iter().any(|(name, _)| *name == "password") && password_in(link).is_some() {
        found.push(("password", Some("")));
    }
    found
}

fn without_secrets(to: &Value) -> Result<Value> {
    let mut shown = to.clone();
    let link = to["link"].as_str().unwrap_or_default();
    let in_link = has_password(link)?;
    shown["link"] = strip(link).into();
    for path in SECRETS {
        if let Some(slot) = shown.pointer_mut(path)
            && !slot.is_null()
        {
            *slot = "".into();
        }
    }
    if in_link {
        shown["password"] = "".into();
    }
    // Approved servers are in `known_hosts` by now.
    if let Some(server) = shown.pointer_mut("/place/ssh/server").and_then(Value::as_object_mut) {
        server.remove("trust");
    }
    Ok(shown)
}

/// The parts of `scheme://user:password@rest`.
fn parts(link: &str) -> Option<(&str, &str, &str)> {
    let start = link.find("://")? + 3;
    let end = link[start..].find(['/', '?', '#']).map_or(link.len(), |i| start + i);
    let at = start + link[start..end].rfind('@')?;
    let user = &link[start..at];
    let colon = start + user.find(':')?;
    Some((&link[..colon], &link[colon + 1..at], &link[at..]))
}

fn is_secret(setting: &str) -> bool {
    let setting = setting.to_lowercase();
    setting.split('=').next().is_some_and(|name| name.contains("password")) || setting.contains("token")
}

/// Refuses links where it isn't clear what the password is, because then it
/// could end up on disk.
fn has_password(link: &str) -> Result<bool> {
    let after = parts(link).map_or(link, |p| &p.2[1..]);
    let clear = match after.find("://") {
        // Without a password: only `user@` may be there.
        Some(i) => after[i + 3..].find(['/', '?', '#']).is_none_or(|end| !after[i + 3 + end..].contains('@')),
        None => !after.contains('@'),
    };
    if !clear || link.split(['?', '&', '#']).skip(1).any(is_secret) {
        return Err(in_form("put the password in the Password box instead of the link"));
    }
    Ok(parts(link).is_some())
}

fn password_in(link: &str) -> Option<String> {
    decoded(parts(link)?.1)
}

/// Text from a link, with codes like `%40` put back.
fn decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut text = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()).filter(|_| bytes[i] == b'%') {
            Some(byte) => {
                text.push(byte);
                i += 3;
            }
            None => {
                text.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(text).ok()
}

fn strip(link: &str) -> String {
    parts(link).map_or(link.to_owned(), |(before, _, after)| format!("{before}{after}"))
}

/// The key `ssh` would try first, if there is one.
fn default_key() -> Option<String> {
    let home = std::env::home_dir()?;
    let names = ["id_ed25519", "id_ecdsa", "id_rsa"];
    names.iter().find(|n| home.join(".ssh").join(n).is_file()).map(|n| format!("~/.ssh/{n}"))
}

fn summary(entry: &Entry) -> Value {
    json!({
        "id": entry.id, "at": entry.at, "source": entry.source, "via": entry.via, "by": entry.by, "state": entry.state,
        "schema": entry.change.schema, "table": entry.change.table, "action": out(&entry.change)["action"],
        "count": entry.rows.len(), "also_changed": entry.also_changed,
    })
}

fn rows(rows: &[RowChange]) -> Result<Value> {
    let side = |image: &Option<Image>| image.as_ref().map(Image::cells).transpose();
    rows.iter()
        .map(|r| Ok(json!({ "key": r.key, "before": side(&r.before)?, "after": side(&r.after)? })))
        .collect()
}

fn as_json(cell: &Cell) -> Value {
    match &cell.text {
        None => Value::Null,
        Some(text) if cell.json => serde_json::from_str(text).unwrap_or_else(|_| text.clone().into()),
        Some(text) => text.clone().into(),
    }
}

/// Always in quotes, so that text like `1,5` stays one value.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// A new file that only this user may read, since it holds their data.
pub fn private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(test)]
mod tests;
