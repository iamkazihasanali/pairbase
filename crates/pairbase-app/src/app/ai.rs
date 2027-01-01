//! What AI tools may do. They can read what the person shared and suggest
//! changes. Only the person saves one, or a permission they gave earlier.
//!
//! [`Ask`] is all an AI tool can say. It is a separate list from
//! [`Request`](super::Request) on purpose, so nothing the window can do is
//! ever within reach by accident.

use std::{collections::BTreeSet, sync::OnceLock};

use pairbase_core::{Action, By, Condition, Count, Filter, MAX_ROWS, Map as Schema, MapTable, Sort, Test};
use tokio::sync::watch;

use super::*;

mod design;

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
/// How long a server may take to list its databases.
const LISTING: Duration = Duration::from_secs(12);
/// Between the names of a connection and of a database on its server.
const WITHIN: &str = " / ";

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
    /// Every table with its columns, and how they link.
    DescribeDatabase {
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
    /// New tables, or changes to how tables are built.
    SuggestDesign {
        connection: String,
        changes: Vec<Step>,
        why: String,
    },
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
    /// By connection: for every database on its server, also later ones.
    #[serde(default)]
    every: HashMap<String, Level>,
    /// For one database, whatever `every` says. The id of a connection stands
    /// for the database it starts with, `connection/name` for another one.
    /// `None` is off. Without an entry in either, it is off too.
    #[serde(default)]
    access: HashMap<String, Option<Level>>,
    #[serde(default)]
    allow: Vec<Grant>,
    /// Connections where AI tools may also design tables. Counts for those of
    /// its databases they may suggest changes to.
    #[serde(default)]
    design: BTreeSet<String>,
}

impl Rules {
    /// Whether changes may be suggested to any database of a connection.
    fn suggests(&self, id: &str) -> bool {
        let single = self.access.iter().any(|(k, l)| split_id(k).0 == id && *l == Some(Level::Suggest));
        single || self.every.get(id) == Some(&Level::Suggest)
    }

    /// What AI tools may do with a database of this connection.
    fn level(&self, saved: &Saved, name: Option<&str>) -> Option<Level> {
        let start = start_of(&saved.to);
        let own = if name.is_none() || name == start.as_deref() {
            if saved.all && start.is_none() {
                // Nobody can say yet which one it is, so it could be one that is off.
                return None;
            }
            let named = || self.access.get(&format!("{}/{}", saved.id, start.as_deref()?));
            self.access.get(&saved.id).or_else(named)
        } else if saved.all {
            self.access.get(&key_for(saved, name))
        } else {
            return None;
        };
        own.copied().unwrap_or_else(|| self.every.get(&saved.id).copied())
    }

    /// The same for an id such as `connection/name`.
    fn level_of(&self, saved: &[Saved], id: &str) -> Option<Level> {
        let (id, name) = split_id(id);
        self.level(saved.iter().find(|s| s.id == id)?, name)
    }

    fn forget(&mut self, id: &str) {
        self.every.remove(id);
        self.access.retain(|key, _| split_id(key).0 != id);
    }
}

/// The id of a database of this connection. The one it starts with has only one.
fn key_for(saved: &Saved, name: Option<&str>) -> String {
    match name {
        Some(name) if start_of(&saved.to).as_deref() != Some(name) => format!("{}/{name}", saved.id),
        _ => saved.id.clone(),
    }
}

/// The database a connection starts with, if its link names one.
fn start_of(to: &Value) -> Option<String> {
    let link = to["link"].as_str()?;
    let (rest, options) = link.split_once('?').unwrap_or((link, ""));
    let rest = rest.split('#').next()?;
    let path = rest.split_once("://")?.1.split_once('/').map_or("", |(_, path)| path);
    let option = || options.split('&').find_map(|o| o.strip_prefix("dbname="));
    let name = if path.is_empty() { option()? } else { path };
    Some(decoded(name).unwrap_or_else(|| name.into())).filter(|n| !n.is_empty())
}

/// The same answer whether it exists or not.
fn not_shared(name: &str) -> Problem {
    problem(format!(
        "no database called “{}” is shared with AI tools; list_connections shows the ones that are",
        line(name, 80)
    ))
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
    designs: Lock<Vec<design::Design>>,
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
            designs: Lock::default(),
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

    /// Closes the AI tools' connections to these databases and answers what is
    /// waiting for them.
    async fn cut_off(&self, ends: impl Fn(&str) -> bool, why: &'static str) {
        self.open.lock().await.retain(|id, _| !ends(id));
        for s in self.list().iter_mut().filter(|s| ends(&s.facts.connection) && s.asks()) {
            s.settle(Outcome::Rejected(why));
        }
        self.reject_designs(|_, id| ends(id), why);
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
        let rows: Vec<_> = self.ai.list().iter().filter(|s| s.asks()).map(Suggestion::shown).collect();
        rows.into_iter().chain(self.ai.designs_waiting()).collect()
    }

    pub(super) async fn ai_rules(&self) -> Result<Value> {
        let rules = self.rules().await?;
        let allow: Vec<_> = rules.allow.iter().filter(|g| g.lasts()).collect();
        let (seen, trouble) = (hold(&self.ai.seen).clone(), hold(&self.ai.trouble).clone());
        let saved = self.saved.lock().await;
        let starts: HashMap<_, _> = saved.iter().map(|s| (&s.id, start_of(&s.to))).collect();
        Ok(json!({
            "every": rules.every, "access": rules.access, "starts": starts,
            "allow": allow, "design": rules.design, "seen": seen, "trouble": trouble,
        }))
    }

    /// Shares one database, or with `every` all of a connection. That replaces
    /// what was set for single ones.
    pub(super) async fn ai_level(&self, id: String, level: Option<Level>, every: bool) -> Result<Value> {
        let saved = self.saved.lock().await.clone();
        let (one, name) = split_id(&id);
        let found = saved.iter().find(|s| s.id == one).ok_or_else(|| problem("this connection is gone"))?;
        if name.is_some() && !found.all {
            return Err(problem("this connection only shows one database"));
        }
        self.change_rules(|rules| {
            if every || !found.all {
                rules.forget(one);
                match level {
                    Some(level) if found.all => drop(rules.every.insert(one.into(), level)),
                    Some(level) => drop(rules.access.insert(one.into(), Some(level))),
                    None => {}
                }
            } else {
                let key = key_for(found, name);
                if key == one
                    && let Some(start) = start_of(&found.to)
                {
                    rules.access.remove(&format!("{one}/{start}"));
                }
                if level == rules.every.get(one).copied() {
                    rules.access.remove(&key);
                } else {
                    rules.access.insert(key, level);
                }
            }
            let kept = |g: &Grant| {
                split_id(&g.connection).0 != one
                    || rules.level_of(&saved, &g.connection) == Some(Level::Suggest)
            };
            let allow = rules.allow.iter().filter(|g| kept(g)).cloned().collect();
            rules.allow = allow;
            if !rules.suggests(one) {
                rules.design.remove(one);
            }
        })
        .await?;
        let rules = self.rules().await?;
        let ends = |id: &str| split_id(id).0 == one && rules.level_of(&saved, id) != Some(Level::Suggest);
        self.ai.cut_off(ends, "The person no longer allows changes to this database.").await;
        self.ai_rules().await
    }

    pub(super) async fn ai_revoke(&self, rule: Uuid) -> Result<Value> {
        self.change_rules(|rules| rules.allow.retain(|g| g.id != rule)).await?;
        self.ai_rules().await
    }

    /// One suggestion with its rows, or the first of them.
    pub(super) fn ai_look(&self, change: Uuid) -> Result<Value> {
        if let Some(design) = self.ai.design_shown(change) {
            return Ok(design);
        }
        let list = self.ai.list();
        let found = list.iter().find(|s| s.id == change && s.asks());
        let found = found.ok_or_else(|| problem("this suggestion is no longer waiting"))?;
        let all = found.preview.as_ref().map(Preview::rows).unwrap_or_default();
        let mut shown = found.shown();
        shown["list"] = rows(&all[..all.len().min(SHOWN)])?;
        Ok(shown)
    }

    pub(super) fn ai_reject(&self, change: Uuid) -> Value {
        let why = "The person said no. Ask them what they want before trying again.";
        for s in self.ai.list().iter_mut().filter(|s| s.id == change && s.asks()) {
            s.settle(Outcome::Rejected(why));
        }
        self.ai.reject_designs(|id, _| id == change, why);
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
            rules.forget(id);
            rules.design.remove(id);
            rules.allow.retain(|g| split_id(&g.connection).0 != id);
        })
        .await?;
        self.ai.cut_off(|other| split_id(other).0 == id, "The connection was changed or removed.").await;
        Ok(())
    }

    /// Lets go of the AI tools' own connection, so that the next request
    /// opens it with the new settings.
    pub(super) async fn ai_reconnect(&self, id: &str) {
        self.ai.open.lock().await.retain(|other, _| split_id(other).0 != id);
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
            Ask::ListConnections {} => self.ai_list(stop).await,
            Ask::ListTables { connection } => {
                let tables = self.ai_read(&connection, stop, async |db| db.tables().await).await?;
                Ok(json!({ "tables": tables }))
            }
            Ask::DescribeDatabase { connection } => {
                as_schema(&self.ai_read(&connection, stop, async |db| db.map().await).await?, TEXT)
            }
            Ask::DescribeTable { connection, schema, table } => {
                let look = Look { schema, table, limit: 1, ..Default::default() };
                let read = async move |db: &mut Database| {
                    let page = db.browse(&look).await?;
                    Ok((page, db.about(Some((look.schema.as_deref(), &look.table))).await?.indexes))
                };
                let (page, indexes) = self.ai_read(&connection, stop, read).await?;
                Ok(
                    json!({ "columns": page.fields, "indexes": indexes, "cannot_be_changed_because": page.locked }),
                )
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
            Ask::SuggestDesign { connection, changes, why } => {
                self.ai_suggest_design(who, &connection, changes, &why, stop).await
            }
            Ask::CheckChange { change } => self.ai_check(who, change, CHECK).await,
        }
    }

    /// The databases that are shared. A server is only asked for its list if
    /// everything on it is.
    async fn ai_list(&self, stop: &Notify) -> Result<Value> {
        let rules = self.rules().await?;
        let saved = self.saved.lock().await.clone();
        let (mut shared, mut unsure) = (vec![], vec![]);
        for s in &saved {
            let mut add = |name: String, level: Level| {
                shared.push(json!({
                    "connection": name, "type": type_of(&s.to), "may_suggest_changes": level == Level::Suggest,
                    "may_suggest_designs": level == Level::Suggest && rules.design.contains(&s.id),
                }));
            };
            if !s.all {
                if let Some(level) = rules.level(s, None) {
                    add(s.name.clone(), level);
                }
                continue;
            }
            let own = rules.access.iter().filter(|(_, level)| level.is_some());
            let own = own.map(|(key, _)| split_id(key)).filter(|(id, _)| *id == s.id);
            let mut names: BTreeSet<String> = own.filter_map(|(_, name)| name.map(Into::into)).collect();
            let start = start_of(&s.to);
            if rules.every.contains_key(&s.id) {
                let list = async { timeout(LISTING, self.ai_databases(&s.id, LISTING / 2, stop)).await };
                match if start.is_some() { list.await.ok().and_then(Result::ok) } else { None } {
                    Some(list) => names.extend(list),
                    None => unsure.push(s.name.as_str()),
                }
            }
            names.extend(start);
            for name in names {
                if let Some(level) = rules.level(s, Some(&name)) {
                    add(format!("{}{WITHIN}{name}", s.name), level);
                }
            }
        }
        let mut shown = json!({ "connections": shared });
        if !unsure.is_empty() {
            shown["message"] = format!(
                "Not every database of {} could be listed. Ask the person to open it in Pairbase, then try again.",
                unsure.join(", ")
            )
            .into();
        } else if shared.is_empty() {
            shown["message"] =
                "No database is shared with AI tools. The person can change that in Pairbase, under AI access."
                    .into();
        }
        Ok(shown)
    }

    /// The databases on the server of a connection.
    async fn ai_databases(&self, id: &str, limit: Duration, stop: &Notify) -> Result<Vec<String>> {
        let slot = Box::pin(self.ai_slot(id, stop)).await?;
        Self::read_in(slot, limit, stop, async |db| db.databases().await).await
    }

    /// The id of the database with this name, if it is shared for this.
    async fn shared(&self, name: &str, need: Level) -> Result<String> {
        let saved = self.saved.lock().await.clone();
        let inside =
            |s: &'_ Saved| Some(name.strip_prefix(s.name.as_str())?.strip_prefix(WITHIN)?.to_owned());
        let found = saved.iter().find(|s| s.name == name).map(|s| (s, None)).or_else(|| {
            let ways = saved.iter().filter(|s| s.all).filter_map(|s| Some((s, Some(inside(s)?))));
            ways.max_by_key(|(s, _)| s.name.len())
        });
        let Some((saved, inner)) = found else { return Err(not_shared(name)) };
        match self.rules().await?.level(saved, inner.as_deref()) {
            Some(Level::Look) if need == Level::Suggest => {
                Err(problem("the person lets AI tools read this database, but not suggest changes to it"))
            }
            Some(_) => Ok(key_for(saved, inner.as_deref())),
            None => Err(not_shared(name)),
        }
    }

    async fn ai_slot(&self, id: &str, stop: &Notify) -> Result<Slot> {
        if let Some(slot) = self.ai.open.lock().await.get(id).cloned() {
            return Ok(slot);
        }
        let (one, name) = split_id(id);
        // Only what the server lists, so never its own databases with the
        // passwords of its users, and no other spelling of one that is off.
        if let Some(name) = name
            && !self.ai_databases(one, SOON / 2, stop).await?.iter().any(|n| n == name)
        {
            return Err(not_shared(name));
        }
        let settings = async || self.saved.lock().await.iter().find(|s| s.id == one).map(|s| s.to.clone());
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
        if name.is_some() {
            // Going through many databases shouldn't use up the server's connections.
            open.retain(|other, slot| {
                let (other, name) = split_id(other);
                other != one || name.is_none() || slot.open.try_lock().is_err()
            });
        }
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
            let (answer, open) = if let Some(found) = self.ai.design_answer(who, change) {
                found
            } else {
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
            let saved = self.saved.lock().await.clone();
            if self.rules().await?.level_of(&saved, &id) != Some(Level::Suggest) {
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

fn type_of(to: &Value) -> &'static str {
    match to["link"].as_str().and_then(|l| l.split(':').next()).unwrap_or_default() {
        "mysql" => "MySQL",
        "mariadb" => "MariaDB",
        "sqlite" => "SQLite",
        "mongodb" | "mongodb+srv" => "MongoDB",
        _ => "PostgreSQL",
    }
}

fn room(list: &[Suggestion]) -> Result<()> {
    if list.iter().filter(|s| s.asks()).count() < WAITING {
        return Ok(());
    }
    Err(problem("too many suggestions are waiting for the person already; wait until they have answered"))
}

/// The whole structure for an AI tool, with names instead of positions. If it
/// is too much for one answer, only the columns that link tables stay.
fn as_schema(map: &Schema, most: usize) -> Result<Value> {
    let name = |t: &MapTable| match t.schema.as_deref() {
        Some(schema) if !matches!(schema, "" | "public") => format!("{schema}.{}", t.name),
        _ => t.name.clone(),
    };
    let mut linked = vec![BTreeSet::new(); map.tables.len()];
    for link in &map.links {
        linked[link.from].extend(&link.columns);
        linked[link.to].extend(&link.theirs);
    }
    let links: Vec<_> = map
        .links
        .iter()
        .map(|l| {
            let mut link = json!({ "from": name(&map.tables[l.from]), "columns": l.columns,
                                   "to": name(&map.tables[l.to]), "to_columns": l.theirs });
            // What a design needs to remove it.
            if let Some(name) = &l.name {
                link["name"] = json!(name);
            }
            link
        })
        .collect();
    for all in [true, false] {
        let tables: Vec<_> = map
            .tables
            .iter()
            .zip(&linked)
            .map(|(t, linked)| {
                let columns: Vec<_> = t
                    .columns
                    .iter()
                    .filter(|c| all || c.key || linked.contains(&c.name))
                    .map(|c| json!({ "name": c.name, "type": c.kind, "key": c.key }))
                    .collect();
                json!({ "schema": t.schema, "table": t.name, "view": t.view, "columns": columns })
            })
            .collect();
        let mut answer = json!({ "tables": tables, "links": links });
        if !all {
            answer["note"] = json!(
                "There are too many columns for one answer, so only keys and linked columns are here. \
                 Use describe_table for the rest of a table."
            );
        }
        if answer.to_string().len() <= most {
            return Ok(answer);
        }
    }
    Err(problem("this database is too large to describe at once; use list_tables and describe_table"))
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
