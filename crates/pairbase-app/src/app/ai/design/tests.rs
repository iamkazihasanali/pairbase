use super::*;
use crate::app::tests::{Memory, ask};

const WHO: &str = "Claude Code";

async fn ai(app: &Arc<App>, request: Value) -> Result<Value> {
    app.ai(WHO, serde_json::from_value(request).map_err(problem)?, &Notify::new()).await
}

/// An app with an empty SQLite file, where AI tools may suggest changes.
async fn shop() -> (tempfile::TempDir, Arc<App>, Value) {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().join("data"), Memory::default()).unwrap();
    let file = dir.path().join("shop.sqlite");
    fs::File::create_new(&file).unwrap();
    let to = json!({"link": format!("sqlite://{}", file.display()), "password": null, "place": "local"});
    let saved = ask(&app, json!({"do": "connect", "name": "Shop", "to": to, "keep": true})).await.unwrap();
    level(&app, &saved["id"], "suggest").await;
    (dir, app, saved["id"].clone())
}

async fn level(app: &Arc<App>, id: &Value, level: &str) -> Value {
    ask(app, json!({"do": "ai_level", "id": id, "level": level})).await.unwrap()
}

async fn allow(app: &Arc<App>, id: &Value, on: bool) -> Value {
    ask(app, json!({"do": "ai_design", "id": id, "on": on})).await.unwrap()["design"].clone()
}

fn table(name: &str) -> Value {
    json!({"table": name, "change": {"do": "create_table", "columns": [
        {"name": "id", "kind": "INTEGER", "key": true, "counts": true}, {"name": "name", "kind": "text"}]}})
}

fn design(changes: Value) -> Value {
    json!({"do": "suggest_design", "connection": "Shop", "changes": changes, "why": "A test"})
}

async fn tables(app: &Arc<App>) -> Vec<String> {
    let list = ai(app, json!({"do": "list_tables", "connection": "Shop"})).await.unwrap();
    list["tables"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}

async fn check(app: &Arc<App>, design: &Value) -> String {
    let found = ai(app, json!({"do": "check_change", "change": design["change"]})).await.unwrap();
    found["status"].as_str().unwrap().to_owned()
}

fn steps(changes: Value) -> Vec<Step> {
    serde_json::from_value(changes).unwrap()
}

#[test]
fn only_plain_new_tables_need_no_answer() {
    let with = |kind: &str, default: Value| {
        steps(json!([{"table": "t", "change": {"do": "create_table", "columns": [
            {"name": "a", "kind": kind, "default": default}]}}]))
    };
    for kind in [
        "INTEGER",
        "numeric(10, 2)",
        "character varying(20)",
        "double precision",
        "timestamp(3) with time zone",
        "int unsigned",
        "enum('a','b c')",
        "bigint[]",
        "mood",
    ] {
        assert!(only_new(&with(kind, Value::Null)), "{kind}");
    }
    for default in
        ["0", "-1.5", "'new'", "'it''s'", "'{}'::jsonb", "now()", "CURRENT_TIMESTAMP", "gen_random_uuid()"]
    {
        assert!(only_new(&with("text", json!(default))), "{default}");
    }
    for kind in [
        "int REFERENCES people(id) ON DELETE CASCADE",
        "int CHECK (wipe())",
        "int DEFAULT wipe()",
        "int GENERATED ALWAYS AS (wipe()) STORED",
        "text COLLATE x",
        "numeric(wipe())",
        "int PRIMARY KEY",
    ] {
        assert!(!only_new(&with(kind, Value::Null)), "{kind}");
    }
    for default in
        ["wipe()", "nextval('x')", "(SELECT 1)", "'a' || wipe()", "'a'::text || wipe('b')", "1 + 1", "x"]
    {
        assert!(!only_new(&with("text", json!(default))), "{default}");
    }
    let link = |table: &str| json!({"table": table, "change": {"do": "add_link", "columns": ["name"], "to": {"table": "b", "columns": ["id"]}}});
    assert!(only_new(&steps(json!([table("a"), table("b"), link("a")]))));
    assert!(!only_new(&steps(json!([table("a"), link("old")]))), "a link from a table that was there");
    assert!(!only_new(&steps(json!([link("a"), table("a")]))));
    let index = |table: &str| json!({"table": table, "change": {"do": "add_index", "name": "i", "columns": ["name"]}});
    assert!(only_new(&steps(json!([table("a"), index("a")]))));
    assert!(!only_new(&steps(json!([table("a"), index("old")]))), "an index on a table that was there");
    for change in [
        json!({"do": "add_column", "name": "x", "kind": "text"}),
        json!({"do": "drop_column", "column": "x"}),
        json!({"do": "drop_index", "name": "x"}),
        json!({"do": "rename_table", "to": "x"}),
    ] {
        assert!(!only_new(&steps(json!([table("a"), {"table": "old", "change": change}]))));
    }
}

#[test]
fn refuses_what_the_diagram_cannot_show() {
    let bad = |change: Value| check_steps(json!([{"table": "t", "change": change}])).is_err();
    assert!(check_steps(json!([])).is_err());
    assert!(check_steps(Value::Array(vec![table("a"); STEPS + 1])).is_err());
    assert!(bad(json!({"do": "add_index", "name": "i\u{202e}", "columns": ["a"]})));
    assert!(!bad(json!({"do": "add_index", "name": "i", "columns": ["a"]})));
    assert!(bad(json!({"do": "drop_column", "column": "a\u{202e}b"})));
    assert!(bad(json!({"do": "add_column", "name": "a", "kind": "text\n"})));
    assert!(bad(
        json!({"do": "add_link", "columns": ["a", "b"], "to": {"table": "x", "columns": ["a", "b"]}})
    ));
    assert!(!bad(json!({"do": "drop_column", "column": "a"})));
    // A misspelled part must not be ignored.
    let wrong =
        json!([{"table": "t", "change": {"do": "add_column", "name": "a", "kind": "int", "requird": true}}]);
    assert!(serde_json::from_value::<Vec<Step>>(wrong).is_err());
}

fn check_steps(changes: Value) -> Result<()> {
    super::check(&steps(changes))
}

#[tokio::test]
async fn needs_its_own_permission() {
    let (_dir, app, id) = shop().await;
    let refused = async || ai(&app, design(json!([table("a")]))).await.unwrap_err().message;
    assert!(refused().await.contains("under AI access"));
    assert_eq!(allow(&app, &id, true).await, json!([id]));
    let list = ai(&app, json!({"do": "list_connections"})).await.unwrap();
    assert_eq!(list["connections"][0]["may_suggest_designs"], true);
    // It goes away with the access it needs, and doesn't come back by itself.
    level(&app, &id, "look").await;
    assert_eq!(level(&app, &id, "suggest").await["design"], json!([]));
    assert!(refused().await.contains("under AI access"));
    level(&app, &id, "look").await;
    assert_eq!(allow(&app, &id, true).await, json!([]), "not for a database it can't change");
    assert!(tables(&app).await.is_empty());
}

#[tokio::test]
async fn new_tables_are_made_at_once_and_the_rest_waits() {
    let (_dir, app, id) = shop().await;
    allow(&app, &id, true).await;
    let heard = Arc::new(Lock::new(vec![]));
    let rings = heard.clone();
    app.on_ai(move |person, saved| rings.lock().unwrap().push((person, saved)));
    let made = ai(&app, design(json!([table("a"), table("b")]))).await.unwrap();
    assert_eq!((&made["status"], tables(&app).await.len()), (&json!("applied"), 2));
    let told = heard.lock().unwrap().iter().filter_map(|(_, s)| s.clone()).collect::<Vec<_>>();
    assert_eq!(told[0]["tables"], json!(["a", "b"]), "the person hears of it");
    assert!(heard.lock().unwrap().iter().all(|(person, _)| !person), "and isn't asked");
    assert!(ai(&app, design(json!([table("a")]))).await.is_err(), "there already");

    // A change to what is there waits, together with everything else in the design.
    let changes = json!([table("c"), {"table": "a", "change": {"do": "drop_column", "column": "name"}}]);
    let waits = ai(&app, design(changes.clone())).await.unwrap();
    assert_eq!((&waits["status"], tables(&app).await.len()), (&json!("waiting"), 2));
    assert_eq!(ai(&app, design(changes)).await.unwrap()["change"], waits["change"], "asked twice");
    assert!(heard.lock().unwrap().iter().any(|(person, _)| *person));
    let waiting = async || ask(&app, json!({"do": "ai_waiting"})).await.unwrap().as_array().unwrap().len();
    assert_eq!(waiting().await, 1);
    let shown = ask(&app, json!({"do": "ai_look", "change": waits["change"]})).await.unwrap();
    assert_eq!((&shown["design"], shown["steps"].as_array().unwrap().len()), (&json!(true), 2));
    // It can't be approved without its SQL.
    let approve = json!({"do": "ai_approve", "change": waits["change"], "rows": null, "lasts": "once"});
    assert!(ask(&app, approve).await.is_err());

    // What the page sends back is what it got. A failure keeps it waiting.
    let mut apply = json!({"do": "alter_all", "id": id, "steps": shown["steps"]});
    let sql = ask(&app, apply.clone()).await.unwrap()["sql"].clone();
    apply["design"] = waits["change"].clone();
    apply["approved"] = json!(["DROP TABLE a"]);
    assert!(ask(&app, apply.clone()).await.is_err());
    assert_eq!((waiting().await, tables(&app).await.len()), (1, 2));
    apply["approved"] = sql;
    ask(&app, apply).await.unwrap();
    assert_eq!((check(&app, &waits).await.as_str(), tables(&app).await.len()), ("applied", 3));

    // Rejected by the person, or by taking the permission back.
    let rename = |to: &str| design(json!([{"table": "b", "change": {"do": "rename_table", "to": to}}]));
    let first = ai(&app, rename("x")).await.unwrap();
    ask(&app, json!({"do": "ai_reject", "change": first["change"]})).await.unwrap();
    assert_eq!(check(&app, &first).await, "rejected");
    let second = ai(&app, rename("y")).await.unwrap();
    let other = serde_json::from_value(json!({"do": "check_change", "change": second["change"]})).unwrap();
    assert!(app.ai("Codex", other, &Notify::new()).await.is_err(), "nobody else's business");
    allow(&app, &id, false).await;
    assert_eq!((check(&app, &second).await.as_str(), waiting().await), ("rejected", 0));
    assert!(ai(&app, design(json!([table("d")]))).await.is_err());
    assert!(tables(&app).await.contains(&"b".into()));
}

#[tokio::test]
async fn indexes_are_seen_made_and_asked_about() {
    let (_dir, app, id) = shop().await;
    allow(&app, &id, true).await;
    let index =
        |name: &str| json!({"table": "a", "change": {"do": "add_index", "name": name, "columns": ["name"]}});
    let drop =
        |table: &str, name: &str| json!({"table": table, "change": {"do": "drop_index", "name": name}});
    let seen = async || {
        let told =
            ai(&app, json!({"do": "describe_table", "connection": "Shop", "table": "a"})).await.unwrap();
        told["indexes"].as_array().unwrap().iter().map(|i| i["name"].clone()).collect::<Vec<_>>()
    };
    // With its new table it is made at once.
    let made = ai(&app, design(json!([table("a"), table("b"), index("first")]))).await.unwrap();
    assert_eq!((&made["status"], seen().await), (&json!("applied"), vec![json!("first")]));
    // On a table that is there, the person decides.
    for change in [index("second"), drop("a", "first")] {
        assert_eq!(ai(&app, design(json!([change]))).await.unwrap()["status"], "waiting");
    }
    assert_eq!(seen().await, [json!("first")]);
    // One of another table would not be what the person sees.
    assert!(ai(&app, design(json!([drop("b", "first")]))).await.is_err());
}

#[tokio::test]
async fn designs_do_not_pile_up() {
    let (_dir, app, id) = shop().await;
    allow(&app, &id, true).await;
    ai(&app, design(json!([table("a")]))).await.unwrap();
    // After many new tables in an hour, it asks.
    let many: Vec<_> = (0..TABLES).map(|n| table(&format!("t{n}"))).collect();
    let many = ai(&app, design(many.into())).await.unwrap();
    assert_eq!((&many["status"], tables(&app).await.len()), (&json!("waiting"), 1));
    let rename = |to: &str| design(json!([{"table": "a", "change": {"do": "rename_table", "to": to}}]));
    for n in 1..OPEN {
        ai(&app, rename(&format!("x{n}"))).await.unwrap();
    }
    assert!(ai(&app, rename("more")).await.unwrap_err().message.contains("too many"));
    hold(&app.ai.designs)[1].at -= PATIENCE;
    assert_eq!(check(&app, &many).await, "expired");
    assert_eq!(ai(&app, rename("more")).await.unwrap()["status"], "waiting");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn asks_before_it_hides_a_table_of_another_schema() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    let to = crate::app::tests::test_db("pairbase");
    let saved = ask(&app, json!({"do": "connect", "name": "Shop", "to": to, "keep": true})).await.unwrap();
    let id = &saved["id"];
    for sql in ["CREATE SCHEMA app_design", "CREATE TABLE app_design.app_ai_twin (id int)"] {
        ask(&app, json!({"do": "editor", "id": id, "sql": sql, "confirmed": true})).await.unwrap();
    }
    level(&app, id, "suggest").await;
    allow(&app, id, true).await;
    let table = |name: &str| {
        design(json!([{"table": name, "change": {"do": "create_table", "columns": [
            {"name": "id", "kind": "bigint", "key": true, "counts": true}, {"name": "up", "kind": "bigint"}]}},
            {"table": name, "change": {"do": "add_link", "columns": ["up"], "to": {"table": name, "columns": ["id"]}}}]))
    };
    assert_eq!(ai(&app, table("app_ai_twin")).await.unwrap()["status"], "waiting");
    assert_eq!(ai(&app, table("app_ai_made")).await.unwrap()["status"], "applied");
}
