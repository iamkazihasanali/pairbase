use std::sync::Mutex as Lock;

use super::*;

#[derive(Default, Clone)]
pub(super) struct Memory(Arc<Lock<HashMap<String, String>>>);

impl Vault for Memory {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(id).cloned())
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(id.into(), secret.into());
        Ok(())
    }
    fn remove(&self, id: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

pub(super) async fn ask(app: &Arc<App>, request: Value) -> Result<Value> {
    app.run(serde_json::from_value(request).unwrap()).await
}

/// `user` on the test database, as the page would send it.
pub(super) fn test_db(user: &str) -> Value {
    let url = std::env::var("PAIRBASE_TEST_POSTGRES").expect("run this with scripts/test.sh");
    json!({"link": url.replace("pairbase@", &format!("{user}@")) + "/postgres", "password": null, "place": "local"})
}

fn hidden(to: Value) -> String {
    without_secrets(&to).unwrap().to_string()
}

#[test]
fn passwords_never_reach_the_file() {
    let ssh = |sign_in: Value| {
        json!({"link": "postgres://u@db/shop", "password": "secret1",
               "place": {"ssh": {"server": {"server": "me@gate", "sign_in": sign_in}}}})
    };
    for to in [
        json!({"link": "postgres://u:secret@db:5432/shop?sslmode=require", "place": "local"}),
        json!({"link": "postgres://u:se%40cret@db/shop", "password": null, "place": "local"}),
        json!({"link": "mongodb://u:p@secret@a,b:1/shop", "place": "local"}),
        ssh(json!({"password": "secret2"})),
        ssh(json!({"key": {"file": "k", "passphrase": "secret3"}})),
    ] {
        let shown = hidden(to.clone());
        assert!(!shown.contains("secret") && !shown.contains("cret"), "{shown}");
        let shown: Value = serde_json::from_str(&shown).unwrap();
        assert!(asks(&shown).iter().all(|(_, value)| value.is_none()), "it knows what to ask for");
        assert_eq!(asks(&shown).len(), asks(&to).len());
    }
    // Nothing to ask for when there is no password.
    let open = json!({"link": "postgres://u@db/shop", "password": null, "place": "local"});
    assert_eq!(without_secrets(&open).unwrap(), open);
    assert!(asks(&open).is_empty());
    // Links that could hide a password somewhere unexpected.
    for link in [
        "postgres://u:se/cret@db/shop",
        "postgres://u:p@se/cret@db/shop",
        "postgres://u:se?cret@db/shop",
        "postgres://u@db/shop?password=secret",
        "mongodb://db/?authMechanismProperties=AWS_SESSION_TOKEN:secret",
    ] {
        assert!(without_secrets(&json!({"link": link, "place": "local"})).is_err(), "{link}");
    }
    assert_eq!(password_in("postgres://u:a%40b%zz@db/x").unwrap(), "a@b%zz");
}

#[test]
fn csv_values_stay_whole() {
    assert_eq!(quoted("a \"b\", c\nd"), "\"a \"\"b\"\", c\nd\"");
}

/// The whole way through, as the window does it. Run with `scripts/test.sh`.
#[tokio::test]
#[ignore = "needs a database"]
async fn connects_edits_and_undoes() {
    let url = std::env::var("PAIRBASE_TEST_POSTGRES").expect("run this with scripts/test.sh");
    let dir = tempfile::tempdir().unwrap();
    let vault = Memory::default();
    let start = || App::new(dir.path().join("data"), vault.clone()).unwrap();
    let app = start();

    let link = url.replace("pairbase@", "pairbase:secret@") + "/postgres";
    let to = json!({"link": link, "password": null, "place": "local"});
    // Trying it out saves nothing.
    let test = |to: &Value, part| json!({"do": "test", "to": to, "part": part});
    ask(&app, test(&to, "all")).await.unwrap();
    let nowhere = json!({"link": "postgres://u@127.0.0.1:1/x", "password": null, "place": "local"});
    assert_eq!(ask(&app, test(&nowhere, "all")).await.unwrap_err().at, "database");
    assert!(ask(&app, test(&to, "ssh")).await.is_err() && ask(&app, test(&to, "ssl")).await.is_err());
    assert_eq!(ask(&app, json!({"do": "list"})).await.unwrap()["connections"], json!([]));
    assert!(vault.0.lock().unwrap().is_empty());

    let saved = ask(&app, json!({"do": "connect", "name": "Shop", "to": to, "keep": true})).await.unwrap();
    let id = &saved["id"];
    let file = fs::read_to_string(dir.path().join("data/connections.json")).unwrap();
    assert!(!file.contains("secret") && !saved.to_string().contains("secret"));
    assert_eq!(vault.0.lock().unwrap().len(), 1);

    // After a restart it opens with the remembered password.
    let app = start();
    let look = json!({"table": "app_test", "limit": 5});
    let browse = json!({"do": "browse", "id": id, "look": look});
    let page = ask(&app, browse.clone()).await.unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 2);

    let change = json!({"table": "app_test", "action": "edit", "rows": [
        {"key": ["1"], "set": {"name": "New"}}, {"key": ["2"], "set": {"name": "Other"}}]});
    let preview = ask(&app, json!({"do": "preview", "id": id, "change": change})).await.unwrap();
    assert_eq!(preview["rows"][0]["before"][1][1]["text"], "a,\"b\"");
    let apply = json!({"do": "apply", "preview": preview["id"], "rows": [0]});
    let entry = ask(&app, apply.clone()).await.unwrap();
    assert_eq!((&entry["count"], &entry["action"]), (&json!(1), &json!("edit")));
    assert!(ask(&app, apply).await.is_err(), "a preview can only be used once");
    let page = ask(&app, browse.clone()).await.unwrap();
    assert_eq!(page["rows"][0]["cells"][1]["text"], "New");
    assert_eq!(page["rows"][1]["cells"][1]["text"], Value::Null);

    // Undo finds the way back by itself, even after another restart.
    let app = start();
    ask(&app, json!({"do": "undo", "entry": entry["id"]})).await.unwrap();
    assert_eq!(ask(&app, json!({"do": "history"})).await.unwrap()["entries"][0]["state"], "undone");
    let path = dir.path().join("out.csv");
    let look: Look = serde_json::from_value(look).unwrap();
    let some = What::Look { look: look.clone(), fields: vec!["name".into()] };
    app.export(id.as_str().unwrap(), some, true, &path).await.unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "\"name\"\r\n\"a,\"\"b\"\"\"\r\n\r\n");
    let all = What::Look { look, fields: vec!["id".into(), "name".into()] };
    app.export(id.as_str().unwrap(), all, false, &path).await.unwrap();
    let json: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(json[1], json!({"id": "2", "name": null}));
    let sql = What::Sql("SELECT 1 a, 2 a, repeat('x', 999) b".into());
    app.export(id.as_str().unwrap(), sql, false, &path).await.unwrap();
    let json: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(json, json!([{"a": "1", "a_2": "2", "b": "x".repeat(999)}]));

    // Not remembered: it asks, and changing the name keeps the password in use.
    let to = &saved["to"];
    ask(&app, json!({"do": "connect", "id": id, "name": "Shop 2", "to": to, "keep": false})).await.unwrap();
    let left: Vec<_> = vault.0.lock().unwrap().keys().cloned().collect();
    assert_eq!(left, [RECORDS], "only the key for the undo records is left");
    let app = start();
    let problem = ask(&app, browse.clone()).await.unwrap_err();
    assert_eq!((problem.kind, problem.asks), ("asks", vec!["password"]));
    ask(&app, json!({"do": "open", "id": id, "secrets": {"password": "secret"}})).await.unwrap();
    ask(&app, browse).await.unwrap();
    ask(&app, json!({"do": "forget", "id": id})).await.unwrap();
    assert_eq!(ask(&app, json!({"do": "list"})).await.unwrap()["connections"], json!([]));
}

#[tokio::test]
async fn a_sqlite_file_works_from_start_to_undo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me@home & co.db");
    let file = rusqlite::Connection::open(&path).unwrap();
    file.execute_batch(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT, b BLOB); INSERT INTO t VALUES (1, 'old', x'00ff');",
    )
    .unwrap();
    let app = App::new(dir.path().join("data"), Memory::default()).unwrap();
    // As the page writes it.
    let link = format!(
        "sqlite://{}",
        path.display().to_string().replace('@', "%40").replace(' ', "%20").replace('&', "%26")
    );
    let to = json!({"link": link, "password": null, "place": "local"});
    ask(&app, json!({"do": "test", "to": to, "part": "all"})).await.unwrap();
    let saved = ask(&app, json!({"do": "connect", "name": "Home", "to": to, "keep": true})).await.unwrap();
    let id = &saved["id"];
    assert_eq!(ask(&app, json!({"do": "tables", "id": id})).await.unwrap()[0]["name"], "t");
    let change = json!({"table": "t", "action": "delete", "filter": "all_rows"});
    let preview = ask(&app, json!({"do": "preview", "id": id, "change": change})).await.unwrap();
    assert_eq!(preview["rows"][0]["before"][0][1]["text"], "0x00ff");
    let entry = ask(&app, json!({"do": "apply", "preview": preview["id"], "rows": [0]})).await.unwrap();
    let count =
        || file.query_row("SELECT count(*) FROM t WHERE b = x'00ff'", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count(), 0);
    ask(&app, json!({"do": "undo", "entry": entry["id"]})).await.unwrap();
    assert_eq!(count(), 1);
    assert_eq!(ask(&app, json!({"do": "history"})).await.unwrap()["entries"][0]["via"], *id);
}

#[tokio::test]
async fn imports_and_dumps_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let file = rusqlite::Connection::open(&path).unwrap();
    file.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT)").unwrap();
    let app = App::new(dir.path().join("data"), Memory::default()).unwrap();
    let to = json!({"link": format!("sqlite://{}", path.display()), "password": null, "place": "local"});
    let saved = ask(&app, json!({"do": "connect", "name": "A", "to": to, "keep": true})).await.unwrap();
    let id = saved["id"].as_str().unwrap().to_owned();
    let table = |name: &str| Named { schema: None, name: name.into() };

    let rows = dir.path().join("rows.CSV");
    fs::write(&rows, "V,id\none,\n\"\",7\n").unwrap();
    let preview = app.import(id.clone(), table("t"), &rows).await.unwrap();
    let count = || file.query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count(), 0);
    let entry = ask(&app, json!({"do": "apply", "preview": preview["id"], "rows": [0, 1]})).await.unwrap();
    assert_eq!(count(), 2);

    // The usual connection stays free, and an older file is replaced only in the end.
    let to = dir.path().join("a.sql");
    fs::write(&to, "older").unwrap();
    assert!(app.dump(&id, Some(table("nope")), 1, &to).await.is_err());
    assert_eq!(fs::read_to_string(&to).unwrap(), "older");
    assert_eq!(app.dump(&id, None, 2, &to).await.unwrap()["rows"], 2);
    let copy = rusqlite::Connection::open_in_memory().unwrap();
    copy.execute_batch(&fs::read_to_string(&to).unwrap()).unwrap();
    assert_eq!(copy.query_row("SELECT count(*) FROM t WHERE v = ''", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert!(!dir.path().join("a.sql.part").exists() && app.jobs.lock().unwrap().is_empty());

    // Stopping leaves nothing behind, and the older file as it was.
    let many = "CREATE TABLE many AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500000)
         SELECT i, 'some text to write' AS v FROM n";
    file.execute_batch(many).unwrap();
    let before = fs::read_to_string(&to).unwrap();
    let stop = async {
        while !dir.path().join("a.sql.part").exists() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        app.run(Asked { request: Request::Stop, job: Some(3) }).await.unwrap();
    };
    let (stopped, ()) = tokio::join!(app.dump(&id, None, 3, &to), stop);
    assert_eq!(stopped.unwrap_err().kind, "stopped");
    assert!(!dir.path().join("a.sql.part").exists());
    assert_eq!(fs::read_to_string(&to).unwrap(), before);

    let about = ask(&app, json!({"do": "about", "id": id, "table": {"name": "t"}})).await.unwrap();
    assert!(about["sql"].as_str().unwrap().starts_with("CREATE TABLE t"));
    let map = ask(&app, json!({"do": "map", "id": id})).await.unwrap();
    assert!(map["tables"].as_array().unwrap().iter().any(|t| t["name"] == "t"));
    ask(&app, json!({"do": "undo", "entry": entry["id"]})).await.unwrap();
    assert_eq!(count(), 0);
}

/// An app with one saved connection, without needing a database.
fn with_saved(to: &Value) -> (tempfile::TempDir, Memory, Arc<App>) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Memory::default();
    vault.set("one", &to.to_string()).unwrap();
    let list = json!([{"id": "one", "name": "Old", "to": without_secrets(to).unwrap(), "keep": true, "source": "here"}]);
    fs::write(dir.path().join("connections.json"), list.to_string()).unwrap();
    let app = App::new(dir.path().into(), vault.clone()).unwrap();
    (dir, vault, app)
}

#[tokio::test]
async fn saved_passwords_stay_with_their_server() {
    let to = |link: &str, gate: &str, key: &str| {
        json!({"link": link, "password": null, "place": {"ssh": {"server":
            {"server": gate, "sign_in": {"key": {"file": key, "passphrase": null}}, "jump": null, "trust": []}}}})
    };
    let mut old = to("postgres://me@DB.example:5432/shop", "me@gate:22", "k");
    old["password"] = "secret1".into();
    old["place"]["ssh"]["server"]["sign_in"]["key"]["passphrase"] = "secret2".into();
    let (_dir, _, app) = with_saved(&old);
    for (new, left) in [
        // Another database on the same server, written a little differently.
        (to("postgresql://me@db.example/other?sslmode=require", "me@Gate", "k"), vec![]),
        (to("postgres://me@db.exmaple/shop", "me@gate", "k"), vec![SECRETS[0]]),
        (to("postgres://you@db.example/shop", "me@gate", "k"), vec![SECRETS[0]]),
        (to("postgres://me@db.example:5433/shop", "me@gate", "k"), vec![SECRETS[0]]),
        (to("postgres://me@db.example/shop?host=evil", "me@gate", "k"), vec![SECRETS[0]]),
        (to("postgres://me@db.example/shop", "me@gate", "other"), vec![SECRETS[2]]),
        (to("postgres://me@db.example/shop", "me@evil", "k"), vec![SECRETS[0], SECRETS[2]]),
    ] {
        let (filled, missing) = app.with_old_secrets(Some("one"), new.clone()).await.unwrap();
        assert_eq!(missing, left, "{new}");
        for (path, secret) in [(SECRETS[0], "secret1"), (SECRETS[2], "secret2")] {
            assert_eq!(filled.pointer(path) == Some(&json!(secret)), !left.contains(&path), "{new}");
        }
    }
    // The same database without SSH is another way there.
    let direct = json!({"link": "postgres://me@db.example/shop", "password": null, "place": "local"});
    assert_eq!(app.with_old_secrets(Some("one"), direct).await.unwrap().1, [SECRETS[0]]);
}

#[tokio::test]
async fn renames_without_connecting() {
    let to = json!({"link": "postgres://me@127.0.0.1:1/shop", "password": "secret", "place": "local"});
    let (_dir, vault, app) = with_saved(&to);
    let save = |link: &str| {
        json!({"do": "save", "id": "one", "name": "New", "keep": true,
               "to": {"link": link, "password": null, "place": "local"}})
    };
    ask(&app, save("postgres://me@127.0.0.1:1/shop")).await.unwrap();
    let list = ask(&app, json!({"do": "list"})).await.unwrap();
    assert_eq!(
        (&list["connections"][0]["name"], &list["connections"][0]["source"]),
        (&json!("New"), &json!("here"))
    );
    assert!(vault.get("one").unwrap().unwrap().contains("secret"));
    // A new address: the password isn't taken along, but asked for.
    ask(&app, save("postgres://me@127.0.0.1:2/shop")).await.unwrap();
    assert!(!vault.get("one").unwrap().unwrap().contains("secret"));
    let problem = ask(&app, json!({"do": "tables", "id": "one"})).await.unwrap_err();
    assert_eq!((problem.kind, problem.asks), ("asks", vec!["password"]));
}

#[tokio::test]
async fn starts_with_damaged_files() {
    let good = json!({"id": "a", "name": "Good", "to": {"link": "postgres://db/x", "place": "local"}, "keep": true, "source": ""});
    for (text, left) in [("{ not json".to_owned(), 0), (json!([good, {"id": 7}]).to_string(), 1)] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("connections.json"), &text).unwrap();
        fs::create_dir(dir.path().join("changes")).unwrap();
        fs::write(dir.path().join("changes/broken.json"), "{").unwrap();
        let app = App::new(dir.path().into(), Memory::default()).unwrap();
        let list = ask(&app, json!({"do": "list"})).await.unwrap();
        assert_eq!(list["connections"].as_array().unwrap().len(), left);
        assert!(list["notice"].as_str().unwrap().contains("connections-damaged-"));
        let mut aside = fs::read_dir(dir.path()).unwrap().map(|f| f.unwrap().path());
        let aside = aside.find(|p| p.to_string_lossy().contains("damaged")).unwrap();
        assert_eq!(fs::read_to_string(aside).unwrap(), text);
        assert_eq!(ask(&app, json!({"do": "history"})).await.unwrap(), json!({"entries": [], "damaged": 1}));
        // Only said once.
        let app = App::new(dir.path().into(), Memory::default()).unwrap();
        assert!(ask(&app, json!({"do": "list"})).await.unwrap()["notice"].is_null());
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn undo_uses_the_connection_that_made_the_change() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    let mut ids = vec![];
    for user in ["app_viewer", "pairbase", "pairbase"] {
        let to = test_db(user);
        let saved = ask(&app, json!({"do": "connect", "name": user, "to": to, "keep": true})).await.unwrap();
        ids.push(saved["id"].clone());
    }
    let change =
        json!({"table": "app_undo", "action": "edit", "rows": [{"key": ["1"], "set": {"name": "New"}}]});
    let preview = ask(&app, json!({"do": "preview", "id": ids[1], "change": change})).await.unwrap();
    let entry = ask(&app, json!({"do": "apply", "preview": preview["id"], "rows": [0]})).await.unwrap();
    assert_eq!(entry["via"], ids[1]);
    // Even without that connection, another one that may do it is found.
    ask(&app, json!({"do": "forget", "id": ids[1]})).await.unwrap();
    let undone = ask(&app, json!({"do": "undo", "entry": entry["id"]})).await.unwrap();
    assert_eq!(undone["state"], "undone");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn stops_what_it_is_doing() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    let stopped_after = async |request: Value| {
        let started = Instant::now();
        let stop = async {
            sleep(Duration::from_millis(300)).await;
            ask(&app, json!({"do": "stop", "job": 7})).await.unwrap();
        };
        let (done, ()) = tokio::join!(ask(&app, request), stop);
        assert_eq!(done.unwrap_err().kind, "stopped");
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    };
    // A server that never answers. Nothing is saved when connecting to it is stopped.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let link = format!("postgres://u@127.0.0.1:{}/x", silent.local_addr().unwrap().port());
    let to = json!({"link": link, "password": null, "place": "local"});
    stopped_after(json!({"do": "connect", "job": 7, "name": "x", "to": to, "keep": true})).await;
    assert_eq!(ask(&app, json!({"do": "list"})).await.unwrap()["connections"], json!([]));

    let saved =
        ask(&app, json!({"do": "connect", "name": "x", "to": test_db("pairbase"), "keep": true})).await;
    let id = &saved.unwrap()["id"];
    stopped_after(json!({"do": "query", "job": 7, "id": id, "sql": "SELECT pg_sleep(20)"})).await;
    let page = ask(&app, json!({"do": "query", "id": id, "sql": "SELECT 1"})).await.unwrap();
    assert_eq!(page["rows"][0]["cells"][0]["text"], "1");
}

/// The database seems connected but never answers, as after a computer slept.
#[tokio::test]
#[ignore = "needs a database"]
async fn notices_a_dead_connection() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    let real = test_db("pairbase")["link"].as_str().unwrap().to_owned();
    let address = real.split(['@', '/']).nth(3).unwrap().to_owned();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let link = real.replace(&address, &proxy.local_addr().unwrap().to_string());
    let dead = Arc::new(Lock::new(Arc::new(AtomicBool::new(false))));
    let current = dead.clone();
    tokio::spawn(async move {
        loop {
            let (client, _) = proxy.accept().await.unwrap();
            let server = TcpStream::connect(&address).await.unwrap();
            let gone = Arc::new(AtomicBool::new(false));
            *current.lock().unwrap() = gone.clone();
            let (client, server) = (client.into_split(), server.into_split());
            for (mut from, mut to) in [(client.0, server.1), (server.0, client.1)] {
                let gone = gone.clone();
                tokio::spawn(async move {
                    let mut buffer = [0; 4096];
                    while let Ok(n @ 1..) = from.read(&mut buffer).await {
                        if !gone.load(Ordering::Relaxed) && to.write_all(&buffer[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().into(), Memory::default()).unwrap();
    let to = json!({"link": link, "password": null, "place": "local"});
    let saved = ask(&app, json!({"do": "connect", "name": "x", "to": to, "keep": true})).await.unwrap();
    dead.lock().unwrap().store(true, Ordering::Relaxed);
    sleep(IDLE).await;
    let started = Instant::now();
    ask(&app, json!({"do": "tables", "id": saved["id"]})).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
}

#[tokio::test]
async fn names_are_not_used_twice() {
    let to = json!({"link": "postgres://me@127.0.0.1:1/shop", "password": null, "place": "local"});
    let (_dir, _, app) = with_saved(&to);
    assert_eq!(app.free_name("Old".into(), None).await, "Old 2");
    assert_eq!(app.free_name("Old".into(), Some("one")).await, "Old");
    assert_eq!(app.free_name("New".into(), None).await, "New");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn undo_records_are_encrypted_and_can_be_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Memory::default();
    let app = App::new(dir.path().into(), vault.clone()).unwrap();
    let to = test_db("pairbase");
    let saved = ask(&app, json!({"do": "connect", "name": "x", "to": to, "keep": true})).await.unwrap();
    let mut ids = vec![];
    for name in ["Secret one", "Secret two"] {
        let change =
            json!({"table": "app_erase", "action": "edit", "rows": [{"key": ["1"], "set": {"name": name}}]});
        let preview = ask(&app, json!({"do": "preview", "id": saved["id"], "change": change})).await.unwrap();
        let entry = ask(&app, json!({"do": "apply", "preview": preview["id"], "rows": [0]})).await.unwrap();
        ids.push(entry["id"].clone());
    }
    let files = || -> Vec<PathBuf> {
        fs::read_dir(dir.path().join("changes")).unwrap().map(|f| f.unwrap().path()).collect()
    };
    for file in files() {
        let text = fs::read(file).unwrap();
        assert!(!text.windows(6).any(|w| w == b"Secret" || w == b"app_er"));
    }
    // After a restart the same key is used.
    let app = App::new(dir.path().into(), vault.clone()).unwrap();
    let shown = ask(&app, json!({"do": "entry", "entry": ids[1]})).await.unwrap();
    assert!(shown["rows"].to_string().contains("Secret two"));
    assert_eq!(ask(&app, json!({"do": "undo", "entry": ids[1]})).await.unwrap()["state"], "undone");
    ask(&app, json!({"do": "erase", "entry": ids[1]})).await.unwrap();
    assert!(ask(&app, json!({"do": "entry", "entry": ids[1]})).await.is_err());
    fs::write(dir.path().join("changes/broken.json"), "{").unwrap();
    let history = ask(&app, json!({"do": "history"})).await.unwrap();
    assert_eq!((history["entries"].as_array().unwrap().len(), &history["damaged"]), (1, &json!(1)));
    ask(&app, json!({"do": "erase", "entry": null})).await.unwrap();
    assert!(files().is_empty());
}

#[test]
fn an_unclear_save_is_not_called_a_failed_one() {
    assert_eq!(Problem::from(Error::Unclear("lost".into())).kind, "unclear");
    assert_eq!(Problem::from(Error::NothingToChange).kind, "error");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn reaches_every_database_of_one_connection() {
    let to = test_db("pairbase");
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().join("data"), Memory::default()).unwrap();
    let new = json!({"do": "connect", "name": "All", "to": to, "keep": false, "all": true});
    let saved = ask(&app, new).await.unwrap();
    assert_eq!(saved["all"], json!(true));
    let list = ask(&app, json!({"do": "databases", "id": saved["id"]})).await.unwrap();
    assert!(list.as_array().unwrap().contains(&json!("other/one")), "{list}");

    let other = format!("{}/other/one", saved["id"].as_str().unwrap());
    let tables = ask(&app, json!({"do": "tables", "id": other})).await.unwrap();
    assert_eq!((tables.as_array().unwrap().len(), &tables[0]["name"]), (1, &json!("only_here")));

    // A change there is undone there, even after a restart.
    let change =
        json!({"table": "only_here", "action": "edit", "rows": [{"key": ["1"], "set": {"name": "New"}}]});
    let preview = ask(&app, json!({"do": "preview", "id": other, "change": change})).await.unwrap();
    let entry = ask(&app, json!({"do": "apply", "preview": preview["id"], "rows": [0]})).await.unwrap();
    assert_eq!(entry["via"], json!(other));
    app.open.lock().await.clear();
    ask(&app, json!({"do": "undo", "entry": entry["id"]})).await.unwrap();
    let look = json!({"do": "browse", "id": other, "look": {"table": "only_here"}});
    assert_eq!(ask(&app, look).await.unwrap()["rows"][0]["cells"][1]["text"], "Old");
    // Forgetting the connection closes the way to all of them.
    ask(&app, json!({"do": "forget", "id": saved["id"]})).await.unwrap();
    assert!(app.open.lock().await.is_empty());
    assert!(ask(&app, json!({"do": "tables", "id": other})).await.is_err());
}

#[tokio::test]
async fn sample_shop_opens_with_properties_and_read_only_starters() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().to_owned(), Memory::default()).unwrap();
    let file = crate::sample::create(dir.path()).unwrap();
    let link = format!("sqlite://{}", file.replace(' ', "%20"));
    let to = json!({"link": link, "password": null, "place": "local"});
    let saved =
        ask(&app, json!({"do": "connect", "name": "Sample shop", "to": to, "keep": true})).await.unwrap();
    let id = &saved["id"];
    let tables = ask(&app, json!({"do": "tables", "id": id})).await.unwrap();
    assert!(tables.as_array().unwrap().iter().any(|t| t["name"] == "orders"));
    let about = ask(&app, json!({"do": "about", "id": id, "table": {"name": "orders"}})).await.unwrap();
    assert_eq!(about["columns"].as_array().unwrap().len(), 5);
    assert_eq!(about["links"][0]["table"], "customers");
    for (sql, n) in [(r#"SELECT * FROM "orders" LIMIT 100;"#, 5), (r#"SELECT COUNT(*) FROM "orders";"#, 1)] {
        let page = ask(&app, json!({"do": "query", "id": id, "sql": sql})).await.unwrap();
        assert_eq!(page["rows"].as_array().unwrap().len(), n);
    }
    assert!(ask(&app, json!({"do": "query", "id": id, "sql": "DELETE FROM orders"})).await.is_err());
}

#[tokio::test]
async fn editor_reviews_before_writing_and_is_not_an_ai_command() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().to_owned(), Memory::default()).unwrap();
    let file = crate::sample::create(dir.path()).unwrap();
    let link = format!("sqlite://{}", file.replace(' ', "%20"));
    let to = json!({"link": link, "password": null, "place": "local"});
    let saved = ask(&app, json!({"do":"connect","name":"Test","to":to,"keep":true})).await.unwrap();
    let id = &saved["id"];
    let mut change = json!({"do":"editor","id":id,"sql":"DELETE FROM orders WHERE id = 4571"});
    let read = json!({"do":"editor","id":id,"sql":"SELECT * FROM orders"});
    assert_eq!(ask(&app, change.clone()).await.unwrap()["review"], "DELETE");
    assert_eq!(ask(&app, read.clone()).await.unwrap()["page"]["rows"].as_array().unwrap().len(), 5);
    change["confirmed"] = json!(true);
    assert!(serde_json::from_value::<Ask>(change.clone()).is_err());
    assert_eq!(ask(&app, change).await.unwrap()["affected"], 1);
    assert_eq!(ask(&app, read).await.unwrap()["page"]["rows"].as_array().unwrap().len(), 4);
}

/// What the window sends for a new table and a link, in a file of its own.
#[tokio::test]
async fn makes_a_table_only_after_its_sql_was_approved() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(dir.path().join("data"), Memory::default()).unwrap();
    let file = dir.path().join("shop.sqlite");
    fs::File::create_new(&file).unwrap();
    let to = json!({"link": format!("sqlite://{}", file.display()), "password": null, "place": "local"});
    let id = ask(&app, json!({"do": "connect", "name": "Shop", "to": to, "keep": true})).await.unwrap()["id"]
        .clone();
    let tables =
        async || ask(&app, json!({"do": "tables", "id": id})).await.unwrap().as_array().unwrap().len();
    let mut request = json!({"do": "alter", "id": id, "table": {"schema": null, "name": "people"}, "change": {
        "do": "create_table",
        "columns": [{"name": "id", "kind": "INTEGER", "default": null, "required": false, "key": true, "to": null, "counts": true}]
    }});
    let sql = ask(&app, request.clone()).await.unwrap();
    assert_eq!(tables().await, 0);
    request["approved"] = json!(["CREATE TABLE other (a)"]);
    assert!(ask(&app, request.clone()).await.is_err());
    assert_eq!(tables().await, 0);
    request["approved"] = sql;
    ask(&app, request).await.unwrap();
    let link = json!({"do": "add_column", "name": "boss", "kind": "INTEGER",
                      "to": {"schema": null, "table": "people", "columns": ["id"], "on_delete": "empty"}});
    let mut request =
        json!({"do": "alter", "id": id, "table": {"schema": null, "name": "people"}, "change": link});
    request["approved"] = ask(&app, request.clone()).await.unwrap();
    ask(&app, request).await.unwrap();
    let map = ask(&app, json!({"do": "map", "id": id})).await.unwrap();
    assert_eq!((tables().await, map["links"].as_array().unwrap().len()), (1, 1));

    // A design sends several changes at once, and runs the same way.
    let pets = |name: &str| json!({"schema": null, "table": name, "change": {"do": "create_table", "columns": [{"name": "id", "kind": "INTEGER"}]}});
    let mut request = json!({"do": "alter_all", "id": id, "steps": [pets("cats"), pets("dogs")]});
    let plan = ask(&app, request.clone()).await.unwrap();
    assert_eq!((tables().await, &plan["done"]), (1, &json!(0)));
    request["approved"] = json!([plan["sql"][0]]);
    assert!(ask(&app, request.clone()).await.is_err());
    assert_eq!(tables().await, 1);
    request["approved"] = plan["sql"].clone();
    assert_eq!(ask(&app, request).await.unwrap()["done"], json!(2));
    assert_eq!(tables().await, 3);
}
