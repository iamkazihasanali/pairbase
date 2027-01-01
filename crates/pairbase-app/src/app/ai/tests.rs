use std::sync::atomic::{AtomicUsize, Ordering};

use pairbase_core::{MapColumn, MapLink};

use super::*;
use crate::app::tests::{Memory, ask, test_db};

const WHO: &str = "Claude Code";

fn asked(request: Value) -> Result<Ask> {
    serde_json::from_value(request).map_err(problem)
}

async fn ai(app: &Arc<App>, request: Value) -> Result<Value> {
    app.ai(WHO, asked(request)?, &Notify::new()).await
}

fn facts() -> Facts {
    Facts {
        who: WHO.into(),
        connection: "one".into(),
        schema: "public".into(),
        table: "orders".into(),
        action: Kind::Update,
        columns: ["status".to_owned()].into(),
        count: 3,
        total: None,
        whole: false,
        clears: false,
    }
}

#[test]
fn ai_tools_cannot_say_what_the_window_can() {
    let id = Uuid::new_v4();
    for request in [
        json!({"do": "ai_approve", "change": id, "rows": null, "lasts": "always"}),
        json!({"do": "ai_level", "id": "one", "level": "suggest"}),
        json!({"do": "apply", "preview": id, "rows": [0]}),
        json!({"do": "list"}),
        json!({"do": "query", "id": "one", "sql": "SELECT 1"}),
        json!({"do": "undo", "entry": id}),
        json!({"do": "erase", "entry": null}),
        // A misspelled part of a change must not be ignored.
        json!({"do": "suggest_change", "connection": "x", "table": "t", "action": "delete", "all_rows": true,
               "wehre": [], "why": "x"}),
        json!({"do": "suggest_change", "connection": "x", "table": "t", "action": "delete", "why": "x",
               "where": [{"column": "a", "is": "equal", "valeu": 1}]}),
        json!({"do": "read_rows", "connection": "x", "table": "t", "filter": []}),
    ] {
        assert!(asked(request.clone()).is_err(), "{request}");
    }
}

#[test]
fn reads_only_clear_wishes() {
    let wish = |more: Value| {
        let mut all = json!({"connection": "x", "table": "t", "why": "x"});
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value::<Wish>(all).unwrap().read()
    };
    let cond = json!([{"column": "a", "is": "equal", "value": 1}]);
    assert!(wish(json!({"action": "delete", "where": cond})).is_ok());
    assert!(wish(json!({"action": "delete", "all_rows": true})).is_ok());
    for bad in [
        json!({"action": "delete"}),
        json!({"action": "delete", "where": []}),
        json!({"action": "update", "set": {"a": 1}}),
        json!({"action": "delete", "where": cond, "all_rows": true}),
        json!({"action": "delete", "where": cond, "set": {"a": 1}}),
        json!({"action": "insert", "rows": [{"a": 1}], "where": cond}),
        // Without a value it would be unclear what is meant.
        json!({"action": "delete", "where": [{"column": "a", "is": "equal"}]}),
        json!({"action": "delete", "where": [{"column": "a", "is": "empty", "value": 1}]}),
        json!({"action": "delete", "where": [{"column": "a", "is": "contains", "value": 1}]}),
        json!({"action": "delete", "where": [{"column": "a", "is": "like", "value": "x"}]}),
    ] {
        assert!(wish(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn a_permission_covers_only_what_was_approved() {
    let grant = facts().grant(None).unwrap();
    assert!(grant.covers(&facts()));
    assert!(grant.covers(&Facts { count: 10, ..facts() }), "small changes count as alike");
    for other in [
        Facts { count: 11, ..facts() },
        Facts { who: "Codex".into(), ..facts() },
        Facts { connection: "two".into(), ..facts() },
        Facts { schema: "private".into(), ..facts() },
        Facts { table: "customers".into(), ..facts() },
        Facts { action: Kind::Delete, columns: BTreeSet::new(), ..facts() },
        Facts { columns: ["status".to_owned(), "price".to_owned()].into(), ..facts() },
        Facts { clears: true, ..facts() },
        Facts { whole: true, ..facts() },
    ] {
        assert!(!grant.covers(&other), "{other:?}");
    }
    assert!(Facts { whole: true, ..facts() }.grant(None).is_none());
    assert_eq!(Facts { count: 500, ..facts() }.grant(None).unwrap().rows, 500);
    assert!(facts().grant(Some(now() + 60)).unwrap().covers(&facts()));
    assert!(!facts().grant(Some(now())).unwrap().covers(&facts()), "today is over");

    // Many small changes don't add up to a huge one.
    let ai = Ai::default();
    assert!((0..PER_HOUR).all(|_| ai.has_room(&grant, 10)));
    assert!(!ai.has_room(&grant, 1));
}

#[test]
fn describes_a_whole_database_by_name() {
    let column = |name: &str, key| MapColumn { name: name.into(), kind: "int".into(), key };
    let table = |schema: &str, name: &str, columns| MapTable {
        schema: Some(schema.into()),
        name: name.into(),
        view: false,
        columns,
    };
    let map = Schema {
        tables: vec![
            table("public", "orders", vec![column("id", true), column("who", false), column("total", false)]),
            table("crm", "people", vec![column("id", true), column("age", false)]),
        ],
        links: vec![MapLink {
            name: None,
            from: 0,
            to: 1,
            columns: vec!["who".into()],
            theirs: vec!["id".into()],
        }],
    };
    let link = json!([{"from": "orders", "columns": ["who"], "to": "crm.people", "to_columns": ["id"]}]);
    let names = |answer: &Value, i: usize| {
        let columns = answer["tables"][i]["columns"].as_array().unwrap().clone();
        columns.iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    let whole = as_schema(&map, TEXT).unwrap();
    assert_eq!((&whole["links"], &whole["note"]), (&link, &Value::Null));
    assert_eq!(names(&whole, 0), ["id", "who", "total"]);
    assert_eq!(whole["tables"][1]["schema"], "crm");
    // Too much for one answer: the links are what matters.
    let map = Schema {
        tables: vec![
            MapTable {
                columns: (0..99)
                    .map(|n| column(&format!("c{n}"), false))
                    .chain(map.tables[0].columns.clone())
                    .collect(),
                ..map.tables[0].clone()
            },
            map.tables[1].clone(),
        ],
        ..map
    };
    let less = as_schema(&map, 1000).unwrap();
    assert_eq!((names(&less, 0), names(&less, 1)), (vec!["id".into(), "who".into()], vec!["id".into()]));
    assert!(less["links"] == link && less["note"].is_string());
    assert!(as_schema(&map, 100).is_err());
}

#[test]
fn warns_about_risky_changes() {
    assert!(!facts().risky());
    for risky in [
        Facts { action: Kind::Delete, count: 1, ..facts() },
        Facts { count: 11, ..facts() },
        Facts { whole: true, ..facts() },
        Facts { clears: true, ..facts() },
    ] {
        assert!(risky.risky(), "{risky:?}");
    }
}

#[test]
fn names_and_reasons_stay_on_one_line() {
    assert_eq!(line("  a\n\n b\u{202e}c\t\u{7}d ", 40), "a bc d");
    assert_eq!(line(&"x".repeat(99), 40).len(), 40);
}

#[tokio::test]
async fn nothing_is_shared_at_first_or_when_the_rules_are_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Memory::default();
    let list = json!([{"id": "one", "name": "Shop", "to": {"link": "postgres://db/x", "password": null, "place": "local"},
                       "keep": true, "source": "here"}]);
    fs::write(dir.path().join("connections.json"), list.to_string()).unwrap();
    for rules in [None, Some("{ damaged")] {
        if let Some(rules) = rules {
            vault.set(RULES, rules).unwrap();
        }
        let app = App::new(dir.path().into(), vault.clone()).unwrap();
        let shared = ai(&app, json!({"do": "list_connections"})).await.unwrap();
        assert_eq!(shared["connections"], json!([]));
        let hidden = ai(&app, json!({"do": "list_tables", "connection": "Shop"})).await.unwrap_err();
        let missing = ai(&app, json!({"do": "list_tables", "connection": "Nope"})).await.unwrap_err();
        assert_eq!(hidden.message.replace("Shop", ""), missing.message.replace("Nope", ""));
    }
    // Shared, without giving away where it is.
    let app = App::new(dir.path().into(), vault.clone()).unwrap();
    ask(&app, json!({"do": "ai_level", "id": "one", "level": "look"})).await.unwrap();
    let shared = ai(&app, json!({"do": "list_connections"})).await.unwrap();
    assert_eq!(
        shared["connections"],
        json!([{"connection": "Shop", "type": "PostgreSQL", "may_suggest_changes": false, "may_suggest_designs": false}])
    );
    // It is kept, and goes away with the connection.
    let app = App::new(dir.path().into(), vault.clone()).unwrap();
    assert_eq!(ask(&app, json!({"do": "ai_rules"})).await.unwrap()["access"], json!({"one": "look"}));
    ask(&app, json!({"do": "forget", "id": "one"})).await.unwrap();
    assert_eq!(ask(&app, json!({"do": "ai_rules"})).await.unwrap()["access"], json!({}));
}

#[tokio::test]
async fn access_ends_when_the_connection_leads_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let to = |port: u16| json!({"link": format!("postgres://me@127.0.0.1:{port}/shop"), "password": null, "place": "local"});
    let list = json!([{"id": "one", "name": "Shop", "to": to(1), "keep": true, "source": "here"}]);
    fs::write(dir.path().join("connections.json"), list.to_string()).unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    ask(&app, json!({"do": "ai_level", "id": "one", "level": "suggest"})).await.unwrap();
    let access = async || ask(&app, json!({"do": "ai_rules"})).await.unwrap()["access"].clone();
    let save =
        |name: &str, port| json!({"do": "save", "id": "one", "name": name, "to": to(port), "keep": true});
    ask(&app, save("New name", 1)).await.unwrap();
    assert_eq!(access().await, json!({"one": "suggest"}));
    ask(&app, save("New name", 2)).await.unwrap();
    assert_eq!(access().await, json!({}));
}

#[tokio::test]
async fn each_database_can_have_its_own_access() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Memory::default();
    let to = |link: &str| json!({"link": link, "password": null, "place": "local"});
    let list = json!([
        {"id": "one", "name": "Shop", "to": to("postgres://db/my%20shop"), "keep": true, "all": true, "source": "here"},
        {"id": "two", "name": "Single", "to": to("postgres://db/x"), "keep": true, "source": "there"},
        {"id": "new", "name": "New", "to": to("postgres://db"), "keep": true, "all": true, "source": ""},
    ]);
    fs::write(dir.path().join("connections.json"), list.to_string()).unwrap();
    // As an older version kept it: only for the database it starts with.
    vault.set(RULES, r#"{"access":{"one":"look"},"allow":[]}"#).unwrap();
    let app = App::new(dir.path().into(), vault).unwrap();
    let level = async |id: &str, level: Value, every: bool| {
        ask(&app, json!({"do": "ai_level", "id": id, "level": level, "every": every})).await
    };
    let look = async |name: &str| app.shared(name, Level::Look).await.ok();
    let change = async |name: &str| app.shared(name, Level::Suggest).await.is_ok();
    assert_eq!(look("Shop").await.unwrap(), "one");
    assert_eq!(look("Shop / my shop").await.unwrap(), "one");
    assert_eq!(look("Shop / other").await, None);
    let shared = ai(&app, json!({"do": "list_connections"})).await.unwrap();
    assert_eq!(
        shared["connections"],
        json!([{"connection": "Shop / my shop", "type": "PostgreSQL", "may_suggest_changes": false, "may_suggest_designs": false}])
    );

    // All of them, then some differently.
    level("one", json!("look"), true).await.unwrap();
    assert_eq!(look("Shop / a/b").await.unwrap(), "one/a/b");
    level("one/other", json!("suggest"), false).await.unwrap();
    level("one/my shop", Value::Null, false).await.unwrap();
    assert!(change("Shop / other").await && !change("Shop / third").await);
    assert_eq!((look("Shop").await, look("Shop / my shop").await), (None, None));
    let rules = ask(&app, json!({"do": "ai_rules"})).await.unwrap();
    assert_eq!(rules["starts"], json!({"one": "my shop", "two": "x", "new": null}));
    assert_eq!((&rules["every"], &rules["access"]["one"]), (&json!({"one": "look"}), &Value::Null));
    // The same as the others is no exception any more.
    level("one/other", json!("look"), false).await.unwrap();
    level("one", json!("look"), false).await.unwrap();
    assert_eq!(ask(&app, json!({"do": "ai_rules"})).await.unwrap()["access"], json!({}));

    // Permissions go with the access they need.
    level("one/other", json!("suggest"), false).await.unwrap();
    level("one/third", json!("suggest"), false).await.unwrap();
    app.change_rules(|rules| {
        for id in ["one/other", "one/third"] {
            rules.allow.push(Grant { connection: id.into(), ..facts().grant(None).unwrap() });
        }
    })
    .await
    .unwrap();
    let rules = level("one/other", json!("look"), false).await.unwrap();
    assert_eq!(rules["allow"].as_array().unwrap().len(), 1);
    assert_eq!(rules["allow"][0]["connection"], "one/third");
    // Setting all of them replaces the exceptions.
    let rules = level("one", Value::Null, true).await.unwrap();
    assert_eq!((&rules["every"], &rules["access"], &rules["allow"]), (&json!({}), &json!({}), &json!([])));

    // One that shows a single database never leads to another.
    level("two", json!("suggest"), true).await.unwrap();
    assert!(change("Single").await && look("Single / other").await.is_none());
    assert!(level("two/other", json!("look"), false).await.is_err());
    // Until it is known where one starts, that could be a database that is off.
    level("new", json!("look"), true).await.unwrap();
    assert_eq!(look("New").await, None);
}

#[tokio::test]
#[ignore = "needs a database"]
async fn reaches_only_the_shared_databases_of_a_server() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    let new = json!({"do": "connect", "name": "All", "to": test_db("pairbase"), "keep": true, "all": true});
    let id = ask(&app, new).await.unwrap()["id"].as_str().unwrap().to_owned();
    let level = async |id: &str, level: Value, every: bool| {
        ask(&app, json!({"do": "ai_level", "id": id, "level": level, "every": every})).await.unwrap()
    };
    let names = async || {
        let list = ai(&app, json!({"do": "list_connections"})).await.unwrap();
        let list = list["connections"].as_array().unwrap().clone();
        list.iter().map(|c| c["connection"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    let tables = async |name: &str| ai(&app, json!({"do": "list_tables", "connection": name})).await;
    let other = format!("{id}/other/one");
    level(&other, json!("look"), false).await;
    assert_eq!(names().await, ["All / other/one"]);
    assert_eq!(tables("All / other/one").await.unwrap()["tables"][0]["name"], "only_here");
    assert!(tables("All").await.is_err());
    level(&id, json!("look"), true).await;
    let all = names().await;
    assert!(all.contains(&"All / other/one".into()) && all.contains(&"All / postgres".into()), "{all:?}");
    // The server's own are never listed, so they can't be reached either.
    assert!(!all.contains(&"All / template1".into()));
    assert!(tables("All / template1").await.unwrap_err().message.contains("is shared"));
    level(&other, Value::Null, false).await;
    assert!(tables("All / other/one").await.is_err());
    assert!(tables("All").await.is_ok() && !names().await.contains(&"All / other/one".into()));
}

/// An app with the test database, shared under the name "Shop".
async fn shop(level: &str) -> (tempfile::TempDir, Arc<App>, Value) {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    let to = test_db("pairbase");
    let saved = ask(&app, json!({"do": "connect", "name": "Shop", "to": to, "keep": true})).await.unwrap();
    ask(&app, json!({"do": "ai_level", "id": saved["id"], "level": level})).await.unwrap();
    (dir, app, saved["id"].clone())
}

fn suggest(table: &str, action: &str, ids: std::ops::Range<i32>, more: Value) -> Value {
    let mut wish = json!({
        "do": "suggest_change", "connection": "Shop", "table": table, "action": action, "why": "A test",
        "where": [{"column": "id", "is": "greater_or_equal", "value": ids.start},
                  {"column": "id", "is": "less", "value": ids.end}],
    });
    wish.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    wish
}

async fn count(app: &Arc<App>, table: &str, name: &str) -> Value {
    let request = json!({"do": "count_rows", "connection": "Shop", "table": table,
                         "where": [{"column": "name", "is": "equal", "value": name}]});
    ai(app, request).await.unwrap()["rows"].clone()
}

#[tokio::test]
#[ignore = "needs a database"]
async fn reads_what_is_shared() {
    let (_dir, app, id) = shop("look").await;
    let tables = ai(&app, json!({"do": "list_tables", "connection": "Shop"})).await.unwrap();
    assert!(tables["tables"].as_array().unwrap().iter().any(|t| t["name"] == "app_ai_read"));
    let whole = ai(&app, json!({"do": "describe_database", "connection": "Shop"})).await.unwrap();
    let found = whole["tables"].as_array().unwrap().iter().find(|t| t["table"] == "app_ai_read").unwrap();
    assert_eq!(found["columns"][0], json!({"name": "id", "type": "integer", "key": true}));
    assert!(ai(&app, json!({"do": "describe_database", "connection": "Nope"})).await.is_err());
    let about = ai(&app, json!({"do": "describe_table", "connection": "Shop", "table": "app_ai_read"}))
        .await
        .unwrap();
    assert_eq!((&about["columns"][0]["name"], &about["columns"][0]["key"]), (&json!("id"), &json!(true)));
    let read = |more: Value| {
        let mut all = json!({"do": "read_rows", "connection": "Shop", "table": "app_ai_read"});
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        all
    };
    let page =
        ai(&app, read(json!({"limit": 2, "columns": ["name"], "sort": [{"field": "id"}]}))).await.unwrap();
    assert_eq!(page, json!({"rows": [{"name": "Row 1"}, {"name": "Row 2"}], "more": true, "next_offset": 2}));
    let page = ai(&app, read(json!({"limit": 9999}))).await.unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), ROWS);
    // Large values are shortened, and an answer never gets out of hand.
    let page = ai(&app, read(json!({"columns": ["big"], "limit": 1}))).await.unwrap();
    assert!(page["rows"][0]["big"].as_str().unwrap().ends_with('…') && page["note"].is_string());
    let page = ai(&app, read(json!({"full": true, "limit": 10}))).await.unwrap();
    assert!(page["rows"].as_array().unwrap().len() < 10 && page["more"] == true);
    assert!(ai(&app, read(json!({"columns": ["nope"]}))).await.is_err());
    // Reading is all it may do.
    let change = suggest("app_ai_read", "delete", 1..2, json!({}));
    assert!(ai(&app, change).await.unwrap_err().message.contains("not suggest"));
    ask(&app, json!({"do": "ai_level", "id": id, "level": null})).await.unwrap();
    assert!(ai(&app, read(json!({}))).await.is_err());
}

#[tokio::test]
#[ignore = "needs a database"]
async fn saves_only_what_the_person_allows() {
    const T: &str = "app_ai_ask";
    let (_dir, app, id) = shop("suggest").await;
    // As if it was only saved, and an AI tool is the first to connect.
    app.saved.lock().await[0].source.clear();
    let rings = Arc::new(AtomicUsize::new(0));
    let heard = rings.clone();
    let told = Arc::new(AtomicUsize::new(0));
    let tells = told.clone();
    app.on_ai(move |person, saved| {
        heard.fetch_add(usize::from(person), Ordering::Relaxed);
        tells.fetch_add(usize::from(saved.is_some()), Ordering::Relaxed);
    });
    let waiting = async || ask(&app, json!({"do": "ai_waiting"})).await.unwrap().as_array().unwrap().clone();
    let approve = async |change: &Value, rows: Value, lasts: Value| {
        ask(&app, json!({"do": "ai_approve", "change": change["change"], "rows": rows, "lasts": lasts})).await
    };
    let set = |name: &str| json!({"set": {"name": name}});

    // It waits, and nothing happens meanwhile. Asked again, it is the same one.
    let first = ai(&app, suggest(T, "update", 0..3, set("One"))).await.unwrap();
    assert_eq!(first["status"], "waiting");
    assert_eq!(ai(&app, suggest(T, "update", 0..3, set("One"))).await.unwrap()["change"], first["change"]);
    assert_eq!((count(&app, T, "One").await, rings.load(Ordering::Relaxed)), (json!(0), 1));
    let shown = ask(&app, json!({"do": "ai_look", "change": first["change"]})).await.unwrap();
    assert_eq!((&shown["who"], &shown["count"], &shown["risky"]), (&json!(WHO), &json!(3), &json!(false)));
    assert_eq!((&shown["total"]["rows"], shown["list"].as_array().unwrap().len()), (&json!(100), 3));

    // Approved in part, while the AI tool is waiting for the answer.
    let check = ai(&app, json!({"do": "check_change", "change": first["change"]}));
    let answer = async {
        sleep(Duration::from_millis(200)).await;
        approve(&first, json!([0, 2]), json!("once")).await.unwrap()
    };
    let started = Instant::now();
    let (_, entry) = tokio::join!(check, answer);
    assert!(started.elapsed() < Duration::from_secs(5));
    let done = ai(&app, json!({"do": "check_change", "change": first["change"]})).await.unwrap();
    assert_eq!((&done["status"], &done["saved"]), (&json!("applied"), &json!(2)));
    assert_eq!(count(&app, T, "One").await, 2);
    assert_eq!(entry["by"], json!({"who": WHO, "why": "A test", "unasked": false}));
    assert!(approve(&first, Value::Null, json!("once")).await.is_err(), "only once");

    // Once means once. Then for good, and it no longer asks.
    let again = ai(&app, suggest(T, "update", 3..5, set("Two"))).await.unwrap();
    assert_eq!(again["status"], "waiting");
    assert!(approve(&again, json!([0]), json!("always")).await.is_err(), "not with rows left out");
    approve(&again, Value::Null, json!("always")).await.unwrap();
    let before = rings.load(Ordering::Relaxed);
    let quiet = ai(&app, suggest(T, "update", 5..9, set("Two"))).await.unwrap();
    assert_eq!((&quiet["status"], rings.load(Ordering::Relaxed)), (&json!("applied"), before));
    assert_eq!(count(&app, T, "Two").await, 6);
    assert_eq!(told.load(Ordering::Relaxed), 1, "the person hears of it");
    let history = ask(&app, json!({"do": "history"})).await.unwrap();
    let quiet = history["entries"].as_array().unwrap().iter().find(|e| e["by"]["unasked"] == true).unwrap();
    ask(&app, json!({"do": "undo", "entry": quiet["id"]})).await.unwrap();
    assert_eq!(count(&app, T, "Two").await, 2);

    // But anything larger or different does.
    let mut open = vec![];
    for other in [
        suggest(T, "update", 10..30, set("Two")),
        suggest(T, "update", 10..12, json!({"set": {"name": null}})),
        suggest(T, "delete", 10..12, json!({})),
        suggest(T, "update", 0..1000, set("Two")),
    ] {
        open.push(ai(&app, other).await.unwrap());
    }
    assert!(open.iter().all(|s| s["status"] == "waiting"));
    let list = waiting().await;
    assert!(list.iter().all(|s| s["risky"] == true));
    // All rows, even if it wasn't said that way: never for good.
    assert_eq!((&list[3]["whole"], &list[3]["up_to"]), (&json!(true), &Value::Null));
    assert!(approve(&open[3], Value::Null, json!("always")).await.is_err());
    assert_eq!(waiting().await.len(), 4);

    // For today, and over.
    approve(&open[2], Value::Null, json!({"until": now() + 2})).await.unwrap();
    let delete = |ids| ai(&app, suggest(T, "delete", ids, json!({})));
    assert_eq!(delete(12..13).await.unwrap()["status"], "applied");
    sleep(Duration::from_millis(2100)).await;
    assert_eq!(delete(13..14).await.unwrap()["status"], "waiting");

    // Someone else was faster: nothing is saved, and it says so.
    let entry = json!({"table": T, "action": "edit", "rows": [{"key": ["15"], "set": {"name": "Mine"}}]});
    let mine = ask(&app, json!({"do": "preview", "id": id, "change": entry})).await.unwrap();
    ask(&app, json!({"do": "apply", "preview": mine["id"], "rows": [0]})).await.unwrap();
    assert!(approve(&open[0], Value::Null, json!("always")).await.is_err());
    let failed = ai(&app, json!({"do": "check_change", "change": open[0]["change"]})).await.unwrap();
    assert_eq!(failed["status"], "failed");
    let rules = ask(&app, json!({"do": "ai_rules"})).await.unwrap();
    assert_eq!(rules["allow"].as_array().unwrap().len(), 1, "no permission came of it");

    // Taken back.
    ask(&app, json!({"do": "ai_revoke", "rule": rules["allow"][0]["id"]})).await.unwrap();
    let asks = ai(&app, suggest(T, "update", 40..42, set("Two"))).await.unwrap();
    assert_eq!(asks["status"], "waiting");
    ask(&app, json!({"do": "ai_reject", "change": asks["change"]})).await.unwrap();
    assert!(approve(&asks, Value::Null, json!("once")).await.is_err());

    // Turning it off answers everything that is still waiting.
    ask(&app, json!({"do": "ai_level", "id": id, "level": "look"})).await.unwrap();
    assert!(waiting().await.is_empty());
    let told = ai(&app, json!({"do": "check_change", "change": open[3]["change"]})).await.unwrap();
    assert_eq!(told["status"], "rejected");
    let asks = asked(json!({"do": "check_change", "change": open[3]["change"]})).unwrap();
    assert!(app.ai("Codex", asks, &Notify::new()).await.is_err(), "nobody else's business");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn suggestions_do_not_pile_up_or_wait_forever() {
    let (_dir, app, _) = shop("suggest").await;
    let one = |n: i32| ai(&app, suggest("app_ai_pile", "delete", n..n + 1, json!({})));
    let mut first = Value::Null;
    for n in 0..WAITING as i32 {
        let new = one(n).await.unwrap();
        first = if n == 0 { new } else { first };
    }
    assert!(one(50).await.unwrap_err().message.contains("too many"));
    hold(&app.ai.suggestions)[0].at -= PATIENCE;
    assert!(ask(&app, json!({"do": "ai_look", "change": first["change"]})).await.is_err());
    let old = ai(&app, json!({"do": "check_change", "change": first["change"]})).await.unwrap();
    assert_eq!(old["status"], "expired");
    let late = json!({"do": "ai_approve", "change": first["change"], "rows": null, "lasts": "once"});
    assert!(ask(&app, late).await.is_err());
    assert_eq!(one(50).await.unwrap()["status"], "waiting");
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "needs a database"]
async fn answers_through_the_socket() {
    use std::os::unix::fs::PermissionsExt;

    use crate::socket;

    let (dir, app, _) = shop("look").await;
    let folder = dir.path().to_owned();
    let served = tokio::spawn(socket::serve(app.clone(), folder.clone()));
    let list = async || socket::ask(&folder, WHO, json!({"do": "list_connections"})).await;
    while list().await.is_err() {
        sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(list().await.unwrap().unwrap()["connections"][0]["connection"], "Shop");
    let mode = fs::metadata(folder.join("ai")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "nobody else gets in");
    let wrong = socket::ask(&folder, WHO, json!({"do": "ai_approve"})).await.unwrap();
    assert!(wrong.unwrap_err().contains("can't be understood"));
    assert!(ask(&app, json!({"do": "ai_rules"})).await.unwrap()["seen"][WHO].is_u64());

    // A second app leaves the first one alone.
    let second = App::new(folder.join("second"), Memory::default()).unwrap();
    socket::serve(second.clone(), folder.clone()).await;
    let trouble = ask(&second, json!({"do": "ai_rules"})).await.unwrap()["trouble"].clone();
    assert!(trouble.as_str().unwrap().contains("Another"));
    assert!(list().await.is_ok());
    // After the first one is gone, its old socket is no problem.
    served.abort();
    let _ = served.await;
    assert!(list().await.is_err());
    let next = tokio::spawn(socket::serve(app, folder.clone()));
    sleep(Duration::from_millis(100)).await;
    assert!(list().await.is_ok());
    next.abort();
}
