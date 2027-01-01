//! Designs: new tables, and changes to how the ones there are built.
//!
//! New tables are made right away, because nothing that is there changes.
//! Everything else becomes a draft on the diagram. Only the window can apply
//! that one, with the SQL the person saw.

use pairbase_core::{Alter, Built, NewColumn, Step};

use super::*;

/// The most changes in one design.
const STEPS: usize = 100;
/// How many designs can wait for the person at once.
const OPEN: usize = 3;
/// How many tables AI tools can make in an hour without asking.
const TABLES: usize = 50;
/// How long a design can be, as text.
const LONG: usize = 100_000;

pub(super) struct Design {
    id: Uuid,
    at: u64,
    who: String,
    connection: String,
    why: String,
    steps: Vec<Step>,
    /// It only makes new tables, so the person isn't asked.
    unasked: bool,
    outcome: Outcome,
}

impl Design {
    fn asks(&self) -> bool {
        self.outcome == Outcome::Waiting && !self.unasked
    }

    fn tables(&self) -> Vec<&str> {
        let new = self.steps.iter().filter(|s| matches!(s.change, Alter::CreateTable { .. }));
        new.map(|s| s.table.as_str()).collect()
    }

    /// For the AI tool.
    fn answer(&self) -> Value {
        let (status, message) = match &self.outcome {
            Outcome::Waiting if self.unasked => ("saving", "It is about to be saved. Call check_change.".into()),
            Outcome::Waiting => (
                "waiting",
                "It changes something that is already there, so the person has to apply it on the diagram in \
                 Pairbase. Nothing has changed yet. Call check_change to learn the answer, and don't suggest it again."
                    .into(),
            ),
            Outcome::Saving => ("saving", "It is being saved. Call check_change again.".into()),
            Outcome::Applied(_) if self.unasked => ("applied", "The new tables were created.".into()),
            Outcome::Applied(_) => (
                "applied",
                "The person applied it, and may have edited it first. describe_database shows how it is now."
                    .into(),
            ),
            Outcome::Rejected(why) => ("rejected", format!("{why} Nothing was changed.")),
            Outcome::Expired => ("expired", "Nobody answered in time. Nothing was changed.".into()),
            Outcome::Failed(why) => ("failed", why.clone()),
        };
        json!({ "change": self.id, "status": status, "message": message })
    }

    /// For the window.
    fn shown(&self) -> Value {
        json!({ "design": true, "id": self.id, "at": self.at, "who": self.who, "connection": self.connection,
                "why": self.why, "count": self.steps.len() })
    }
}

fn outcome(built: &Built) -> Outcome {
    match &built.why {
        None => Outcome::Applied(built.done),
        Some(why) => Outcome::Failed(format!(
            "Only {} of {} statements were saved, then the database refused the next one: {why}. \
             describe_database shows how it is now.",
            built.done,
            built.sql.len()
        )),
    }
}

impl Ai {
    /// The designs, after letting go of those that are too old.
    fn designs(&self) -> std::sync::MutexGuard<'_, Vec<Design>> {
        let mut list = hold(&self.designs);
        let now = now();
        for d in list.iter_mut().filter(|d| d.asks() && d.at + PATIENCE <= now) {
            d.outcome = Outcome::Expired;
        }
        list.retain(|d| matches!(d.outcome, Outcome::Waiting | Outcome::Saving) || d.at + REMEMBERED > now);
        list
    }

    pub(super) fn designs_waiting(&self) -> Vec<Value> {
        self.designs().iter().filter(|d| d.asks()).map(Design::shown).collect()
    }

    pub(super) fn design_shown(&self, id: Uuid) -> Option<Value> {
        let list = self.designs();
        let found = list.iter().find(|d| d.id == id && d.asks())?;
        let mut shown = found.shown();
        shown["steps"] = out(&found.steps);
        Some(shown)
    }

    /// What an AI tool is told, and whether that can still change.
    pub(super) fn design_answer(&self, who: &str, id: Uuid) -> Option<(Value, bool)> {
        let list = self.designs();
        let found = list.iter().find(|d| d.id == id && d.who == who)?;
        Some((found.answer(), matches!(found.outcome, Outcome::Waiting | Outcome::Saving)))
    }

    pub(super) fn reject_designs(&self, which: impl Fn(Uuid, &str) -> bool, why: &'static str) {
        for d in self.designs().iter_mut().filter(|d| d.asks() && which(d.id, &d.connection)) {
            d.outcome = Outcome::Rejected(why);
        }
    }

    fn settle_design(&self, id: Uuid, outcome: Outcome) {
        if let Some(d) = self.designs().iter_mut().find(|d| d.id == id) {
            d.outcome = outcome;
        }
    }

    /// The person is applying this one in the window.
    pub(in crate::app) fn design_starts(&self, id: Uuid) {
        self.settle_design(id, Outcome::Saving);
    }

    pub(in crate::app) fn design_ends(&self, id: Uuid, done: &Result<Built>) {
        let outcome = match done {
            Ok(built) => outcome(built),
            Err(e) if e.kind == "unclear" => Outcome::Failed(
                "It isn't clear whether it was saved. describe_database shows how it is now.".into(),
            ),
            // The draft is still on the diagram, for another try.
            Err(_) => Outcome::Waiting,
        };
        self.settle_design(id, outcome);
        self.ring(false, None);
    }
}

impl App {
    /// Whether AI tools may design tables in the databases of a connection.
    pub(in crate::app) async fn ai_design(&self, id: String, on: bool) -> Result<Value> {
        let one = split_id(&id).0.to_owned();
        if !self.saved.lock().await.iter().any(|s| s.id == one) {
            return Err(problem("this connection is gone"));
        }
        self.change_rules(|rules| {
            if on && rules.suggests(&one) {
                rules.design.insert(one.clone());
            } else {
                rules.design.remove(&one);
            }
        })
        .await?;
        if !on {
            let ends = |_, id: &str| split_id(id).0 == one;
            self.ai.reject_designs(ends, "The person no longer allows designs for this database.");
            self.ai.ring(false, None);
        }
        self.ai_rules().await
    }

    async fn may_design(&self, name: &str) -> Result<String> {
        let id = self.shared(name, Level::Suggest).await?;
        if self.rules().await?.design.contains(split_id(&id).0) {
            return Ok(id);
        }
        Err(problem(
            "the person hasn't allowed AI tools to design tables in this database; they can turn that on in \
             Pairbase, under AI access",
        ))
    }

    pub(super) async fn ai_suggest_design(
        self: &Arc<Self>,
        who: &str,
        name: &str,
        steps: Vec<Step>,
        why: &str,
        stop: &Notify,
    ) -> Result<Value> {
        let connection = self.may_design(name).await?;
        let why = line(why, 500);
        if why.is_empty() {
            return Err(problem("say why in a sentence; the person sees it when they decide"));
        }
        check(&steps)?;
        let same = |d: &&Design| {
            matches!(d.outcome, Outcome::Waiting | Outcome::Saving)
                && (d.who.as_str(), &d.connection) == (who, &connection)
                && d.steps == steps
        };
        // Tools repeat themselves when an answer takes long.
        if let Some(old) = self.ai.designs().iter().find(same) {
            return Ok(old.answer());
        }
        let slot = self.ai_slot(&connection, stop).await?;
        let (plan, there) = Self::read_in(slot, SOON, stop, async |db| {
            Ok((db.alter_all(&steps, None).await?, db.tables().await?))
        })
        .await?;
        self.may_design(name).await?;

        // With the same name in another schema, programs could end up in the new one.
        let hides = |s: &Step| there.iter().any(|t| t.name.eq_ignore_ascii_case(&s.table));
        let harmless = only_new(&steps) && !steps.iter().any(hides);
        let id = Uuid::new_v4();
        let unasked = {
            let mut list = self.ai.designs();
            let mut new = Design {
                id,
                at: now(),
                who: who.into(),
                connection: connection.clone(),
                why,
                steps: steps.clone(),
                unasked: false,
                outcome: Outcome::Waiting,
            };
            let lately = list.iter().filter(|d| d.unasked && d.at + HOUR.as_secs() > now());
            new.unasked =
                harmless && lately.map(|d| d.tables().len()).sum::<usize>() + new.tables().len() <= TABLES;
            if !new.unasked && list.iter().filter(|d| d.asks()).count() >= OPEN {
                return Err(problem(
                    "too many designs are waiting for the person already; wait until they answered",
                ));
            }
            let unasked = new.unasked;
            list.push(new);
            unasked
        };
        if !unasked {
            self.ai.ring(true, None);
            return self.ai_check(who, id, Duration::ZERO).await;
        }
        // It goes on by itself, even if the AI tool hangs up.
        let (app, name) = (self.clone(), name.to_owned());
        tokio::spawn(
            async move { Box::pin(app.build_design(id, &name, &connection, &steps, &plan.sql)).await },
        );
        self.ai_check(who, id, Duration::from_secs(8)).await
    }

    /// Makes new tables that need no answer from the person.
    async fn build_design(&self, id: Uuid, name: &str, connection: &str, steps: &[Step], sql: &[String]) {
        self.ai.settle_design(id, Outcome::Saving);
        let work = async {
            self.may_design(name).await?;
            let never = Notify::new();
            let slot = self.ai_slot(connection, &never).await?;
            let mut open = Self::awake(slot, Duration::ZERO, &never).await?;
            finished(timeout(WRITE, open.db.alter_all(steps, Some(sql))).await, &mut open)
        };
        let end = match work.await {
            Ok(built) => outcome(&built),
            Err(e) => Outcome::Failed(format!("Creating the tables failed: {}", e.message)),
        };
        self.ai.settle_design(id, end);
        let made = self.ai.designs().iter().find(|d| d.id == id).and_then(|d| {
            let ok = matches!(d.outcome, Outcome::Applied(_));
            ok.then(
                || json!({ "design": true, "who": d.who, "connection": d.connection, "tables": d.tables() }),
            )
        });
        self.ai.ring(false, made);
    }
}

/// What a design may hold, whoever decides about it.
fn check(steps: &[Step]) -> Result<()> {
    if steps.is_empty() {
        return Err(problem("the design has no changes"));
    }
    if steps.len() > STEPS || out(steps).to_string().len() > LONG {
        return Err(problem("this design is too large; split it into smaller ones"));
    }
    if !clean(&out(steps)) {
        return Err(problem(
            "names, types and defaults can't have line breaks or invisible characters in them",
        ));
    }
    for step in steps {
        match &step.change {
            Alter::AddLink { columns, .. } if columns.len() != 1 => {
                return Err(problem("a link in a design can only have one column"));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The person has to be able to see all there is.
fn clean(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.chars().any(|c| c.is_control() || is_hidden(c)),
        Value::Array(list) => list.iter().all(clean),
        Value::Object(map) => map.values().all(clean),
        _ => true,
    }
}

/// Only new tables, and links and indexes of them, with nothing in them that could do
/// more than that. Anything unusual isn't refused, but the person is asked.
fn only_new(steps: &[Step]) -> bool {
    let column = |c: &NewColumn| plain_type(&c.kind) && c.default.as_deref().is_none_or(plain_default);
    steps.iter().enumerate().all(|(i, step)| match &step.change {
        Alter::CreateTable { columns } => columns.iter().all(column),
        Alter::AddLink { .. } | Alter::AddIndex { .. } => steps[..i].iter().any(|s| {
            matches!(s.change, Alter::CreateTable { .. })
                && (&s.schema, &s.table) == (&step.schema, &step.table)
        }),
        _ => false,
    })
}

/// A type such as `numeric(10, 2)`, without rules or expressions after it.
fn plain_type(kind: &str) -> bool {
    const MORE: [&str; 8] =
        ["varying", "precision", "unsigned", "zerofill", "with", "without", "time", "zone"];
    let (mut outside, mut inside, mut quoted) = (String::new(), false, false);
    for c in kind.trim().chars() {
        match c {
            '\'' if inside => quoted = !quoted,
            _ if quoted => {}
            '(' if !inside => {
                inside = true;
                outside.push(' ');
            }
            ')' if inside => inside = false,
            '0'..='9' | ',' | ' ' if inside => {}
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | ' ' | '[' | ']' if !inside => outside.push(c),
            _ => return false,
        }
    }
    let lower = outside.to_lowercase();
    let mut words = lower.split(' ').filter(|w| !w.is_empty() && *w != "[]");
    !inside && !quoted && words.next().is_some() && words.all(|w| MORE.contains(&w.trim_end_matches("[]")))
}

/// A value, or one of the few functions that only give the time or a new id.
fn plain_default(default: &str) -> bool {
    const KNOWN: [&str; 11] = [
        "",
        "true",
        "false",
        "null",
        "now()",
        "current_timestamp",
        "current_timestamp()",
        "current_date",
        "current_time",
        "gen_random_uuid()",
        "(uuid())",
    ];
    let text = default.trim();
    let number =
        |t: &str| t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-')) && t.parse::<f64>().is_ok();
    // `'a'` or `'a'::text`. A quote inside is written twice.
    let quoted = |t: &str| {
        let Some(rest) = t.strip_prefix('\'') else { return false };
        let Some((inner, cast)) = rest.rsplit_once('\'') else { return false };
        !inner.replace("''", "").contains('\'')
            && (cast.is_empty() || cast.strip_prefix("::").is_some_and(plain_type))
    };
    KNOWN.contains(&text.to_lowercase().as_str()) || number(text) || quoted(text)
}

#[cfg(test)]
mod tests;
