//! What AI tools may do. They can read what the person shared and suggest
//! changes. Only the person saves one, or a permission they gave earlier.
//!
//! [`Ask`] is all an AI tool can say. It is a separate list from
//! [`Request`](super::Request) on purpose, so nothing the window can do is
//! ever within reach by accident.

use std::{collections::BTreeSet, sync::OnceLock};

use pairbase_core::{Action, By, Condition, Count, Filter, MAX_ROWS, Sort, Test};
use tokio::sync::watch;

use super::*;

/// Where the access and permissions are kept in the vault. Not in a file,
/// because another program could write itself a permission there.
const RULES: &str = "ai-access";
/// Changes to more rows than this are bulk changes.
const BULK: usize = 10;
/// How many suggestions can wait for the person at once.
const WAITING: usize = 10;
/// How long a suggestion waits, in seconds.
const PATIENCE: u64 = 60 * 60;
/// How long the answer to a suggestion can be asked for, in seconds.
const REMEMBERED: u64 = 24 * 60 * 60;
/// A standing permission covers this many times its rows in an hour, so that
/// a huge change can't slip through in small pieces.
const PER_HOUR: usize = 10;
const HOUR: Duration = Duration::from_secs(60 * 60);
/// The most rows and characters in one answer to an AI tool.
const ROWS: usize = 200;
const TEXT: usize = 200_000;
/// How many rows of a suggestion the window shows.
const SHOWN: usize = 200;
/// AI tools give up after a minute, so everything has to answer before that.
const SOON: Duration = Duration::from_secs(45);
const CHECK: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// It can read, but not suggest changes.
    Look,
    Suggest,
}

/// What an AI tool can ask for.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    ListConnections {},
    ListTables {
        connection: String,
    },
    DescribeTable {
        connection: String,
        #[serde(default)]
        schema: Option<String>,
        table: String,
    },
    ReadRows {
        connection: String,
        #[serde(default)]
        schema: Option<String>,
        table: String,
        #[serde(default)]
        columns: Vec<String>,
        #[serde(default, rename = "where")]
        conditions: Vec<Cond>,
        #[serde(default)]
        any: bool,
        #[serde(default)]
        search: String,
        #[serde(default)]
        sort: Vec<Sort>,
        #[serde(default)]
        offset: usize,
        #[serde(default)]
        limit: Option<usize>,
        /// Whole values instead of their start.
        #[serde(default)]
        full: bool,
    },
    CountRows {
        connection: String,
        #[serde(default)]
        schema: Option<String>,
        table: String,
        #[serde(default, rename = "where")]
        conditions: Vec<Cond>,
        #[serde(default)]
        any: bool,
        #[serde(default)]
        search: String,
    },
    SuggestChange(Box<Wish>),
    CheckChange {
        change: Uuid,
    },
}

/// A change as an AI tool describes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wish {
    connection: String,
    #[serde(default)]
    schema: Option<String>,
    table: String,
    action: Kind,
    #[serde(default, rename = "where")]
    conditions: Vec<Cond>,
    #[serde(default)]
    all_rows: bool,
    #[serde(default)]
    set: BTreeMap<String, Value>,
    #[serde(default)]
    rows: Vec<BTreeMap<String, Value>>,
    why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Update,
    Delete,
    Insert,
}

/// A condition in a form that is easy to get right.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cond {
    column: String,
    is: String,
    #[serde(default)]
    value: Value,
}

impl Cond {
    fn read(self) -> Result<Condition> {
        let none = self.value.is_null();
        let is: Test = match (self.is.as_str(), none) {
            ("empty", true) => Test::Empty,
            ("not_empty", true) => Test::NotEmpty,
            ("empty" | "not_empty", false) => {
                return Err(problem(format!("the condition on {} takes no value", self.column)));
            }
            (_, true) => {
                return Err(problem(format!(
                    "the condition on {} needs a value; use empty or not_empty to look for missing ones",
                    self.column
                )));
            }
            (is, false) => serde_json::from_value(json!({ is: self.value })).map_err(|_| {
                problem(format!(
                    "the condition on {} can't be used; choose equal, not_equal, less, less_or_equal, greater, \
                     greater_or_equal, contains (with text), empty or not_empty",
                    self.column
                ))
            })?,
        };
        Ok(Condition { field: self.column, is })
    }
}

fn conditions(list: Vec<Cond>) -> Result<Vec<Condition>> {
    list.into_iter().map(Cond::read).collect()
}

impl Wish {
    fn read(self) -> Result<Change> {
        let filter = |conditions: Vec<Cond>, all| match (conditions.is_empty(), all) {
            (true, true) => Ok(Filter::AllRows),
            (true, false) => Err(Error::NoFilter.into()),
            (false, true) => Err(problem("where and all_rows can't be used together")),
            (false, false) => Ok(Filter::Where(self::conditions(conditions)?)),
        };
        let extra = match self.action {
            Kind::Update => !self.rows.is_empty(),
            Kind::Delete => !self.rows.is_empty() || !self.set.is_empty(),
            Kind::Insert => !self.set.is_empty() || !self.conditions.is_empty() || self.all_rows,
        };
        if extra {
            return Err(problem(
                "update takes set and where, delete takes only where, and insert takes only rows",
            ));
        }
        let action = match self.action {
            Kind::Update => Action::Update { filter: filter(self.conditions, self.all_rows)?, set: self.set },
            Kind::Delete => Action::Delete { filter: filter(self.conditions, self.all_rows)? },
            Kind::Insert => Action::Insert { rows: self.rows },
        };
        Ok(Change { schema: self.schema, table: self.table, action })
    }
}

/// What a change is about, to judge it by.
#[derive(Debug, Clone, Serialize)]
struct Facts {
    who: String,
    connection: String,
    schema: String,
    table: String,
    action: Kind,
    /// The columns that get new values. Only for an update.
    columns: BTreeSet<String>,
    count: usize,
    /// How many rows the table has, if that could be counted.
    total: Option<Count>,
    /// It touches every row there is.
    whole: bool,
    /// It takes values away without putting new ones there.
    clears: bool,
}

impl Facts {
    fn new(
        who: &str,
        connection: &str,
        preview: &Preview,
        matched: Option<Count>,
        total: Option<Count>,
    ) -> Self {
        let change = preview.change();
        let count = preview.rows().len();
        let (action, filter, set) = match &change.action {
            Action::Update { filter, set } => (Kind::Update, Some(filter), Some(set)),
            Action::Delete { filter } => (Kind::Delete, Some(filter), None),
            // `Wish` never makes an `Edit`.
            Action::Insert { .. } | Action::Edit { .. } => (Kind::Insert, None, None),
        };
        // Rows that have the new value already aren't in the preview, but the
        // change is about them too.
        let reach = matched.map_or(count as i64, |m| m.rows.max(count as i64));
        let every = total.is_some_and(|t| !t.more && t.rows > 1 && reach >= t.rows);
        Self {
            who: who.into(),
            connection: connection.into(),
            schema: change.schema.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "public".into()),
            table: change.table.clone(),
            action,
            columns: set.into_iter().flat_map(|s| s.keys().cloned()).collect(),
            count,
            total,
            whole: filter.is_some_and(|f| *f == Filter::AllRows || every),
            clears: set.is_some_and(|s| s.values().any(Value::is_null)),
        }
    }

    fn bulk(&self) -> bool {
        self.count > BULK
    }

    /// Whether it deserves a warning on top of the question.
    fn risky(&self) -> bool {
        self.action == Kind::Delete || self.bulk() || self.whole || self.clears
    }

    /// The permission that would cover this and others like it. Changes to a
    /// whole table are always asked about.
    fn grant(&self, until: Option<u64>) -> Option<Grant> {
        (!self.whole).then(|| Grant {
            id: Uuid::new_v4(),
            who: self.who.clone(),
            connection: self.connection.clone(),
            schema: self.schema.clone(),
            table: self.table.clone(),
            action: self.action,
            columns: self.columns.clone(),
            clears: self.clears,
            rows: self.count.max(BULK),
            until,
        })
    }
}

/// A permission the person gave to save changes without asking again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Grant {
    id: Uuid,
    who: String,
    connection: String,
    schema: String,
    table: String,
    action: Kind,
    columns: BTreeSet<String>,
    clears: bool,
    /// The most rows at a time.
    rows: usize,
    /// Seconds since 1970. `None` for always.
    until: Option<u64>,
}

impl Grant {
    fn lasts(&self) -> bool {
        self.until.is_none_or(|until| now() < until)
    }

    fn covers(&self, facts: &Facts) -> bool {
        self.lasts()
            && !facts.whole
            && facts.count <= self.rows
            && (self.clears || !facts.clears)
            && self.action == facts.action
            && facts.columns.is_subset(&self.columns)
            && (&self.who, &self.connection, &self.schema, &self.table)
                == (&facts.who, &facts.connection, &facts.schema, &facts.table)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Rules {
    /// By connection. One that isn't here is off.
    #[serde(default)]
    access: HashMap<String, Level>,
    #[serde(default)]
    allow: Vec<Grant>,
}

/// How long an approval counts.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lasts {
    Once,
    /// Until this time, in seconds since 1970.
    Until(u64),
    Always,
}

#[derive(Debug, Clone, PartialEq)]
enum Outcome {
    Waiting,
    Saving,
    /// With the number of rows saved.
    Applied(usize),
    Rejected(&'static str),
    Expired,
    Failed(String),
}

struct Suggestion {
    id: Uuid,
    at: u64,
    why: String,
    facts: Facts,
    /// Gone once it is settled, since it holds rows.
    preview: Option<Preview>,
    /// A standing permission covers it, so the person isn't asked.
    unasked: bool,
    outcome: Outcome,
}

impl Suggestion {
    fn asks(&self) -> bool {
        self.outcome == Outcome::Waiting && !self.unasked
    }

    fn settle(&mut self, outcome: Outcome) {
        self.preview = None;
        self.outcome = outcome;
    }

    /// For the AI tool.
    fn answer(&self) -> Value {
        let (status, message) = match &self.outcome {
            Outcome::Waiting => (
                "waiting",
                "The person has to approve this in Pairbase. Nothing has changed yet. Call check_change to \
                 learn the answer, and don't suggest it again."
                    .into(),
            ),
            Outcome::Saving => {
                ("saving", "It was approved and is being saved. Call check_change again.".into())
            }
            Outcome::Applied(n) if *n < self.facts.count => (
                "applied",
                format!("The person approved {n} of the {} rows, and those were saved.", self.facts.count),
            ),
            Outcome::Applied(_) => ("applied", "It was saved. The person can undo it in Pairbase.".into()),
            Outcome::Rejected(why) => ("rejected", format!("{why} Nothing was changed.")),
            Outcome::Expired => ("expired", "Nobody answered in time. Nothing was changed.".into()),
            Outcome::Failed(why) => ("failed", format!("Saving it failed: {why}")),
        };
        let saved = if let Outcome::Applied(n) = self.outcome { n } else { 0 };
        json!({ "change": self.id, "status": status, "message": message, "rows": self.facts.count, "saved": saved })
    }

    /// For the window.
    fn shown(&self) -> Value {
        let mut shown = out(&self.facts);
        shown["id"] = json!(self.id);
        shown["at"] = json!(self.at);
        shown["why"] = json!(self.why);
        shown["risky"] = json!(self.facts.risky());
        shown["bulk"] = json!(self.facts.bulk());
        // How far a standing permission would go. `null` if there can't be one.
        shown["up_to"] = json!(self.facts.grant(None).map(|g| g.rows));
        shown
    }
}

/// Called when something changed. `true` if the person is needed. The value is
/// a change that was just saved without asking, so that it doesn't go unseen.
type Bell = Box<dyn Fn(bool, Option<Value>) + Send + Sync>;

pub(super) struct Ai {
    /// Read from the vault when first needed.
    rules: Mutex<Option<Rules>>,
    /// Connections of their own, so that a slow request never holds up the window.
    open: Mutex<HashMap<String, Slot>>,
    suggestions: Lock<Vec<Suggestion>>,
    /// Rows saved lately under each standing permission.
    used: Lock<HashMap<Uuid, Vec<(Instant, usize)>>>,
    /// When each AI tool was last heard of.
    seen: Lock<HashMap<String, u64>>,
    /// Moves whenever a suggestion does.
    moved: watch::Sender<u64>,
    bell: OnceLock<Bell>,
    /// Why AI tools can't reach the app, if they can't.
    trouble: Lock<Option<String>>,
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            rules: Mutex::default(),
            open: Mutex::default(),
            suggestions: Lock::default(),
            used: Lock::default(),
            seen: Lock::default(),
            moved: watch::Sender::new(0),
            bell: OnceLock::new(),
            trouble: Lock::default(),
        }
    }
}

impl Ai {
    /// The suggestions, after letting go of those that are too old.
    fn list(&self) -> std::sync::MutexGuard<'_, Vec<Suggestion>> {
        let mut list = hold(&self.suggestions);
        let now = now();
        for s in list.iter_mut().filter(|s| s.asks() && s.at + PATIENCE <= now) {
            s.settle(Outcome::Expired);
        }
        list.retain(|s| s.preview.is_some() || s.at + REMEMBERED > now);
        list
    }

    fn ring(&self, person: bool, saved: Option<Value>) {
        self.moved.send_modify(|n| *n += 1);
        if let Some(bell) = self.bell.get() {
            bell(person, saved);
        }
    }

    /// Closes an AI tool's connection and answers what is waiting for it.
    async fn cut_off(&self, connection: &str, why: &'static str) {
        self.open.lock().await.remove(connection);
        for s in self.list().iter_mut().filter(|s| s.facts.connection == connection && s.asks()) {
            s.settle(Outcome::Rejected(why));
        }
        self.ring(false, None);
    }

    /// Whether this permission still has room for so many rows this hour.
    /// If so, they are counted.
    fn has_room(&self, grant: &Grant, rows: usize) -> bool {
        let mut used = hold(&self.used);
        let used = used.entry(grant.id).or_default();
        used.retain(|(at, _)| at.elapsed() < HOUR);
        let room = used.iter().map(|(_, n)| n).sum::<usize>() + rows <= grant.rows * PER_HOUR;
        if room {
            used.push((Instant::now(), rows));
        }
        room
    }
}

fn hold<T>(lock: &Lock<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Text from an AI tool, as one short line.
fn line(text: &str, most: usize) -> String {
    let text = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty());
    text.collect::<Vec<_>>().join(" ").chars().filter(|c| !is_hidden(*c)).take(most).collect()
}

/// Characters that can make text look different from what it is.
fn is_hidden(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

impl App {
    // ---- For the window ----

    pub fn on_ai(&self, bell: impl Fn(bool, Option<Value>) + Send + Sync + 'static) {
        let _ = self.ai.bell.set(Box::new(bell));
    }

    pub fn ai_trouble(&self, why: String) {
        *hold(&self.ai.trouble) = Some(why);
        self.ai.ring(false, None);
    }

    /// What waits for the person. Doesn't need the vault, so that the
    /// computer isn't asked for it before AI access is used.
    pub(super) fn ai_waiting(&self) -> Value {
        self.ai.list().iter().filter(|s| s.asks()).map(Suggestion::shown).collect()
    }

    pub(super) async fn ai_rules(&self) -> Result<Value> {
        let rules = self.rules().await?;
        let allow: Vec<_> = rules.allow.iter().filter(|g| g.lasts()).collect();
        let (seen, trouble) = (hold(&self.ai.seen).clone(), hold(&self.ai.trouble).clone());
        Ok(json!({ "access": rules.access, "allow": allow, "seen": seen, "trouble": trouble }))
    }

    pub(super) async fn ai_level(&self, id: String, level: Option<Level>) -> Result<Value> {
        if level.is_some() && !self.saved.lock().await.iter().any(|s| s.id == id) {
            return Err(problem("this connection is gone"));
        }
        self.change_rules(|rules| {
            match level {
                Some(level) => rules.access.insert(id.clone(), level),
                None => rules.access.remove(&id),
            };
            if level != Some(Level::Suggest) {
                rules.allow.retain(|g| g.connection != id);
            }
        })
        .await?;
        if level != Some(Level::Suggest) {
            self.ai.cut_off(&id, "The person no longer allows changes to this database.").await;
        }
        self.ai_rules().await
    }

    pub(super) async fn ai_revoke(&self, rule: Uuid) -> Result<Value> {
        self.change_rules(|rules| rules.allow.retain(|g| g.id != rule)).await?;
        self.ai_rules().await
    }

    /// One suggestion with its rows, or the first of them.
    pub(super) fn ai_look(&self, change: Uuid) -> Result<Value> {
        let list = self.ai.list();
        let found = list.iter().find(|s| s.id == change && s.asks());
        let found = found.ok_or_else(|| problem("this suggestion is no longer waiting"))?;
        let all = found.preview.as_ref().map(Preview::rows).unwrap_or_default();
        let mut shown = found.shown();
        shown["list"] = rows(&all[..all.len().min(SHOWN)])?;
        Ok(shown)
    }

    pub(super) fn ai_reject(&self, change: Uuid) -> Value {
        for s in self.ai.list().iter_mut().filter(|s| s.id == change && s.asks()) {
            s.settle(Outcome::Rejected("The person said no. Ask them what they want before trying again."));
        }
        self.ai.ring(false, None);
        Value::Null
    }

    /// Saves a suggestion the person approved. `rows` are the approved ones by
    /// position, or all of them. A standing permission starts once it worked.
    pub(super) async fn ai_approve(
        self: &Arc<Self>,
        change: Uuid,
        rows: Option<Vec<usize>>,
        lasts: Lasts,
    ) -> Result<Value> {
        if rows.is_some() && lasts != Lasts::Once {
            // Leaving rows out means it wasn't quite right.
            return Err(problem("some of the rows can only be approved once"));
        }
        let until = match lasts {
            Lasts::Until(at) => Some(at),
            _ => None,
        };
        let grant = {
            let list = self.ai.list();
            let found = list.iter().find(|s| s.id == change && s.asks());
            let found = found.ok_or_else(|| problem("this suggestion is no longer waiting"))?;
            let grant = if lasts == Lasts::Once { None } else { found.facts.grant(until) };
            if lasts != Lasts::Once && grant.is_none() {
                return Err(problem("a change to a whole table can only be approved once"));
            }
            grant
        };
        let entry = self.save_apart(change, rows).await?;
        let mut done = summary(&entry);
        if let Some(grant) = grant {
            let kept = self.change_rules(|rules| {
                // The new one replaces those it makes pointless.
                rules.allow.retain(|old| {
                    !(Grant { id: grant.id, rows: grant.rows, until: grant.until, ..old.clone() } == grant
                        && old.rows <= grant.rows
                        && grant.until.is_none_or(|new| old.until.is_some_and(|old| old <= new)))
                });
                rules.allow.push(grant);
            });
            if let Err(e) = kept.await {
                done["note"] =
                    format!("the permission could not be kept, so you'll be asked again: {}", e.message)
                        .into();
            }
        }
        Ok(done)
    }

    /// Forgets everything about a connection that is gone or leads elsewhere.
    pub(super) async fn ai_forget(&self, id: &str) -> Result<()> {
        self.change_rules(|rules| {
            rules.access.remove(id);
            rules.allow.retain(|g| g.connection != id);
        })
        .await?;
        self.ai.cut_off(id, "The connection was changed or removed.").await;
        Ok(())
    }

    /// Lets go of the AI tools' own connection, so that the next request
    /// opens it with the new settings.
    pub(super) async fn ai_reconnect(&self, id: &str) {
        self.ai.open.lock().await.remove(id);
    }

    // ---- Rules ----

    async fn rules(&self) -> Result<Rules> {
        let mut rules = self.ai.rules.lock().await;
        self.load(&mut rules).await.cloned()
    }

    async fn load<'a>(&self, rules: &'a mut Option<Rules>) -> Result<&'a mut Rules> {
        if rules.is_none() {
            let text = self.in_vault(RULES, |vault, id| vault.get(id)).await?;
            // If it can't be read, nothing is allowed.
            *rules = Some(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
        }
        Ok(rules.get_or_insert_default())
    }

    async fn change_rules(&self, change: impl FnOnce(&mut Rules)) -> Result<()> {
        let mut held = self.ai.rules.lock().await;
        let rules = self.load(&mut held).await?;
        let mut new = rules.clone();
        change(&mut new);
        new.allow.retain(Grant::lasts);
        if new != *rules {
            let text = serde_json::to_string(&new).map_err(problem)?;
            self.in_vault(RULES, move |vault, id| vault.set(id, &text)).await?;
            *rules = new;
        }
        Ok(())
    }

    // ---- For AI tools ----

    /// Answers an AI tool. `who` is what it calls itself.
    pub async fn ai(self: &Arc<Self>, who: &str, ask: Ask, stop: &Notify) -> Result<Value> {
        let who = Some(line(who, 40)).filter(|w| !w.is_empty()).unwrap_or_else(|| "An AI tool".into());
        hold(&self.ai.seen).insert(who.clone(), now());
        let done = Box::pin(self.ai_answer(&who, ask, stop)).await;
        done.map_err(|e| match e.kind {
            "asks" => problem(
                "the password for this database isn't remembered; ask the person to open it in Pairbase first",
            ),
            "fingerprint" => {
                problem("the SSH server isn't approved yet; ask the person to open this database in Pairbase first")
            }
            _ => e,
        })
    }

    async fn ai_answer(self: &Arc<Self>, who: &str, ask: Ask, stop: &Notify) -> Result<Value> {
        match ask {
            Ask::ListConnections {} => {
                let rules = self.rules().await?;
                let saved = self.saved.lock().await;
                let shared = saved.iter().filter_map(|s| {
                    let level = rules.access.get(&s.id)?;
                    let scheme = s.to["link"].as_str().and_then(|l| l.split(':').next()).unwrap_or_default();
                    let kind = match scheme {
                        "mysql" => "MySQL",
                        "mariadb" => "MariaDB",
                        "sqlite" => "SQLite",
                        "mongodb" | "mongodb+srv" => "MongoDB",
                        _ => "PostgreSQL",
                    };
                    Some(json!({
                        "connection": s.name, "type": kind,
                        "may_suggest_changes": *level == Level::Suggest,
                    }))
                });
                let shared: Vec<_> = shared.collect();
                let mut shown = json!({ "connections": shared });
                if shared.is_empty() {
                    shown["message"] =
                        "No database is shared with AI tools. The person can change that in Pairbase, under AI access."
                            .into();
                }
                Ok(shown)
            }
            Ask::ListTables { connection } => {
                let tables = self.ai_read(&connection, stop, async |db| db.tables().await).await?;
                Ok(json!({ "tables": tables }))
            }
            Ask::DescribeTable { connection, schema, table } => {
                let look = Look { schema, table, limit: 1, ..Default::default() };
                let page = self.ai_read(&connection, stop, async move |db| db.browse(&look).await).await?;
                Ok(json!({ "columns": page.fields, "cannot_be_changed_because": page.locked }))
            }
            Ask::ReadRows {
                connection,
                schema,
                table,
                columns,
                conditions,
                any,
                search,
                sort,
                offset,
                limit,
                full,
            } => {
                let look = Look {
                    schema,
                    table,
                    conditions: self::conditions(conditions)?,
                    any,
                    search,
                    sort,
                    keys: None,
                    offset,
                    limit: limit.unwrap_or(50).clamp(1, if full { 10 } else { ROWS }),
                    full,
                };
                let page = self.ai_read(&connection, stop, async move |db| db.browse(&look).await).await?;
                as_answer(page, &columns, offset)
            }
            Ask::CountRows { connection, schema, table, conditions, any, search } => {
                let conditions = self::conditions(conditions)?;
                let look = Look { schema, table, conditions, any, search, ..Default::default() };
                let count = self.ai_read(&connection, stop, async move |db| db.count(&look).await).await?;
                Ok(json!({ "rows": count.rows, "at_least": count.more }))
            }
            Ask::SuggestChange(wish) => self.ai_suggest(who, *wish, stop).await,
            Ask::CheckChange { change } => self.ai_check(who, change, CHECK).await,
        }
    }

    /// The connection with this name, if it is shared for this.
    async fn shared(&self, name: &str, need: Level) -> Result<String> {
        let id = self.saved.lock().await.iter().find(|s| s.name == name).map(|s| s.id.clone());
        let level = match &id {
            Some(id) => self.rules().await?.access.get(id).copied(),
            None => None,
        };
        match (id, level) {
            (Some(_), Some(Level::Look)) if need == Level::Suggest => {
                Err(problem("the person lets AI tools read this database, but not suggest changes to it"))
            }
            (Some(id), Some(_)) => Ok(id),
            // The same answer whether it exists or not.
            _ => Err(problem(format!(
                "no database called “{}” is shared with AI tools; list_connections shows the ones that are",
                line(name, 80)
            ))),
        }
    }

    async fn ai_slot(&self, id: &str, stop: &Notify) -> Result<Slot> {
        if let Some(slot) = self.ai.open.lock().await.get(id).cloned() {
            return Ok(slot);
        }
        let settings = async || self.saved.lock().await.iter().find(|s| s.id == id).map(|s| s.to.clone());
        let before = settings().await;
        // The window's own connection knows passwords that aren't remembered.
        let slot = self.open.lock().await.get(id).cloned();
        let to = match slot {
            Some(slot) => (*slot.to).clone(),
            None => self.stored(id).await?,
        };
        if asks(&to).iter().any(|(_, value)| value.is_none()) {
            return Err(Problem { kind: "asks", ..problem("the password is needed") });
        }
        let ready = parse(&to)?;
        let db = until(stop, Box::pin(Database::open(&ready))).await??;
        let source = db.source().to_owned();
        let slot = Slot::new(db, to);
        let mut open = self.ai.open.lock().await;
        if before.is_none() || settings().await != before {
            return Err(problem("the connection was changed just now; try again"));
        }
        // One that was only saved so far doesn't say where it leads, and
        // without that, undo can't find the way back.
        let mut saved = self.saved.lock().await;
        if saved.iter().any(|s| s.id == id && s.source.is_empty()) {
            let mut all = saved.clone();
            all.iter_mut().filter(|s| s.id == id).for_each(|s| s.source.clone_from(&source));
            self.write(&all)?;
            *saved = all;
        }
        drop(saved);
        Ok(open.entry(id.to_owned()).or_insert(slot).clone())
    }

    async fn ai_read<T>(
        &self,
        connection: &str,
        stop: &Notify,
        work: impl AsyncFnOnce(&mut Database) -> Result<T, Error>,
    ) -> Result<T> {
        let id = self.shared(connection, Level::Look).await?;
        let slot = self.ai_slot(&id, stop).await?;
        let done = Self::read_in(slot, SOON, stop, work).await?;
        // Access may have been turned off while the database was busy.
        self.shared(connection, Level::Look).await?;
        Ok(done)
    }

    async fn ai_suggest(self: &Arc<Self>, who: &str, wish: Wish, stop: &Notify) -> Result<Value> {
        let id = self.shared(&wish.connection, Level::Suggest).await?;
        let connection = wish.connection.clone();
        let why = line(&wish.why, 500);
        if why.is_empty() {
            return Err(problem("say why in a sentence; the person sees it when they decide"));
        }
        let change = wish.read()?;
        {
            let list = self.ai.list();
            // Tools repeat themselves when an answer takes long.
            let same = |s: &&Suggestion| {
                s.asks()
                    && (s.facts.who.as_str(), &s.facts.connection) == (who, &id)
                    && s.preview.as_ref().is_some_and(|p| *p.change() == change)
            };
            if let Some(old) = list.iter().find(same) {
                return Ok(old.answer());
            }
            room(&list)?;
        }
        let slot = self.ai_slot(&id, stop).await?;
        let table = Look { schema: change.schema.clone(), table: change.table.clone(), ..Default::default() };
        let matching = match &change.action {
            Action::Update { filter: Filter::Where(conditions), .. }
            | Action::Delete { filter: Filter::Where(conditions) } => {
                Some(Look { conditions: conditions.clone(), ..table.clone() })
            }
            _ => None,
        };
        let inserts = matches!(change.action, Action::Insert { .. });
        let (preview, matched, total) = Self::read_in(slot, SOON, stop, async move |db| {
            let preview = db.preview(change).await?;
            // Without it, only a change to exactly all rows is recognized.
            let total = if inserts { None } else { db.count(&table).await.ok() };
            let matched = match &matching {
                Some(look) => db.count(look).await.ok(),
                None => None,
            };
            Ok((preview, matched, total))
        })
        .await?;
        self.shared(&connection, Level::Suggest).await?;

        let facts = Facts::new(who, &id, &preview, matched, total);
        let rules = self.rules().await?;
        let unasked = rules.allow.iter().any(|g| g.covers(&facts) && self.ai.has_room(g, facts.count));
        let by = By { who: who.into(), why: why.clone(), unasked };
        let preview = Some(preview.via(id).by(by));
        let new = Suggestion {
            id: Uuid::new_v4(),
            at: now(),
            why,
            facts,
            preview,
            unasked,
            outcome: Outcome::Waiting,
        };
        let change = new.id;
        {
            let mut list = self.ai.list();
            room(&list)?;
            list.push(new);
        }
        if !unasked {
            self.ai.ring(true, None);
            return self.ai_check(who, change, Duration::ZERO).await;
        }
        // It goes on by itself, even if the AI tool hangs up.
        let app = self.clone();
        tokio::spawn(async move { app.save_apart(change, None).await });
        self.ai_check(who, change, Duration::from_secs(8)).await
    }

    /// Where a suggestion stands. Waits a little for an answer, so that AI
    /// tools don't have to ask all the time.
    async fn ai_check(&self, who: &str, change: Uuid, wait: Duration) -> Result<Value> {
        let mut moved = self.ai.moved.subscribe();
        let end = Instant::now() + wait;
        loop {
            moved.borrow_and_update();
            let (answer, open) = {
                let list = self.ai.list();
                let found = list.iter().find(|s| s.id == change && s.facts.who == who);
                let found = found.ok_or_else(|| {
                    problem("this suggestion isn't known any more, for example because Pairbase was restarted; look at the rows to see where they stand")
                })?;
                (found.answer(), matches!(found.outcome, Outcome::Waiting | Outcome::Saving))
            };
            let left = end.saturating_duration_since(Instant::now());
            if !open || left.is_zero() || timeout(left, moved.changed()).await.is_err() {
                return Ok(answer);
            }
        }
    }

    /// Saves a suggestion in a task of its own, so that closing a page or a
    /// connection can't leave it half done.
    async fn save_apart(self: &Arc<Self>, change: Uuid, rows: Option<Vec<usize>>) -> Result<Entry> {
        let app = self.clone();
        tokio::spawn(async move { Box::pin(app.save_suggestion(change, rows)).await })
            .await
            .map_err(problem)?
    }

    async fn save_suggestion(&self, change: Uuid, rows: Option<Vec<usize>>) -> Result<Entry> {
        let (id, preview) = {
            let mut list = self.ai.list();
            let found = list.iter_mut().find(|s| s.id == change && s.outcome == Outcome::Waiting);
            let found = found.ok_or_else(|| problem("this suggestion is no longer waiting"))?;
            let preview = found.preview.clone().ok_or_else(|| problem("this suggestion is gone"))?;
            // From here on nobody else can save it too.
            found.outcome = Outcome::Saving;
            (found.facts.connection.clone(), preview)
        };
        self.ai.ring(false, None);
        let work = async {
            if self.rules().await?.access.get(&id) != Some(&Level::Suggest) {
                return Err(problem("AI tools may no longer change this database"));
            }
            let never = Notify::new();
            let journal = self.journal().await?;
            let slot = self.ai_slot(&id, &never).await?;
            let mut open = Self::awake(slot, Duration::ZERO, &never).await?;
            let approved = rows.map_or(Approved::All, Approved::Only);
            finished(timeout(WRITE, open.db.apply(journal, &preview, &approved)).await, &mut open)
        };
        let done = work.await;
        let outcome = match &done {
            Ok(entry) => Outcome::Applied(entry.rows.len()),
            Err(e) => Outcome::Failed(e.message.clone()),
        };
        if let Some(s) = self.ai.list().iter_mut().find(|s| s.id == change) {
            s.settle(outcome);
        }
        let saved = done.as_ref().ok().filter(|e| e.by.as_ref().is_some_and(|by| by.unasked)).map(summary);
        self.ai.ring(false, saved);
        done
    }
}

fn room(list: &[Suggestion]) -> Result<()> {
    if list.iter().filter(|s| s.asks()).count() < WAITING {
        return Ok(());
    }
    Err(problem("too many suggestions are waiting for the person already; wait until they have answered"))
}

/// Rows as an AI tool gets them, no more than it can take.
fn as_answer(page: Page, columns: &[String], offset: usize) -> Result<Value> {
    if let Some(wrong) = columns.iter().find(|c| !page.fields.iter().any(|f| f.name == **c)) {
        return Err(problem(format!("there is no column called {wrong}")));
    }
    let wanted = |name: &String| columns.is_empty() || columns.contains(name);
    let mut size = 0;
    let mut rows: Vec<Value> = vec![];
    let mut cut = false;
    let mut more = page.more;
    for row in &page.rows {
        let cells = page.fields.iter().zip(&row.cells).filter(|(f, _)| wanted(&f.name));
        let mut shown = Map::new();
        for (field, cell) in cells {
            cut |= cell.cut;
            let value =
                if cell.cut { cell.text.as_ref().map(|t| format!("{t}…")).into() } else { as_json(cell) };
            shown.insert(field.name.clone(), value);
        }
        let shown = Value::Object(shown);
        size += shown.to_string().len();
        if size > TEXT {
            more = true;
            break;
        }
        rows.push(shown);
    }
    if rows.is_empty() && !page.rows.is_empty() {
        return Err(problem("this row is too large; name only the columns you need"));
    }
    let next = (more && offset + rows.len() < MAX_ROWS).then_some(offset + rows.len());
    let mut answer = json!({ "rows": rows, "more": more, "next_offset": next });
    if cut {
        answer["note"] =
            "Values ending in … were shortened. Use full with a small limit to get all of them.".into();
    }
    Ok(answer)
}

#[cfg(test)]
mod tests;
