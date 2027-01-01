//! Needs no server: every test makes a file of its own.

use pairbase_core::*;
use rusqlite::Connection as File;
use serde_json::{Value, json};

struct Setup {
    db: Database,
    /// Another program with the same file open: the outside world.
    sql: File,
    journal: Journal,
    link: String,
    dir: tempfile::TempDir,
}

async fn setup(schema: &str) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    // A name that a link can't hold as it is.
    let path = dir.path().join("my shop%?#ü.db");
    let sql = File::open(&path).unwrap();
    sql.execute_batch(schema).unwrap();
    let link = link(&path);
    Setup {
        db: Database::connect(&link).await.unwrap(),
        sql,
        journal: Journal::open(dir.path().join("journal")).unwrap(),
        link,
        dir,
    }
}

fn link(path: &std::path::Path) -> String {
    let path = path.display().to_string();
    let safe = path.replace('%', "%25").replace(' ', "%20").replace('?', "%3F").replace('#', "%23");
    format!("sqlite://{safe}")
}

fn change(v: Value) -> Change {
    serde_json::from_value(v).unwrap()
}

fn look(v: Value) -> Look {
    serde_json::from_value(v).unwrap()
}

impl Setup {
    /// Everything in a table, with the type of each value.
    fn dump(&self, table: &str) -> Vec<String> {
        let mut query = self.sql.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let n = query.column_count();
        let rows = query.query_map([], |r| {
            Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
        });
        let mut rows: Vec<String> = rows.unwrap().map(Result::unwrap).collect();
        rows.sort();
        rows
    }
    async fn apply(&mut self, c: Value) -> Result<Entry> {
        let preview = self.db.preview(change(c)).await?;
        self.db.apply(&self.journal, &preview, &Approved::All).await
    }
    async fn there_and_back(&mut self, table: &str, c: Value) -> Entry {
        let start = self.dump(table);
        let entry = self.apply(c).await.unwrap();
        assert_ne!(self.dump(table), start);
        let undone = self.db.undo(&self.journal, entry.id).await.unwrap();
        assert_eq!(undone.state, State::Undone);
        assert_eq!(self.dump(table), start);
        entry
    }
}

const CUSTOMERS: &str = "
    CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, country TEXT, visits INT DEFAULT 0);
    INSERT INTO customers (name, country) VALUES ('Ana', 'uk'), ('Ben', 'UK'), ('Cy', NULL), ('Di', 'uk');";

fn fix_country() -> Value {
    json!({"table": "customers", "action": "update",
           "filter": {"where": [{"field": "country", "is": {"equal": "uk"}}]}, "set": {"country": "UK"}})
}

#[tokio::test]
async fn update_preview_apply_undo() {
    let mut s = setup(CUSTOMERS).await;
    let start = s.dump("customers");
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    assert_eq!(preview.rows().len(), 2);
    assert_eq!(s.dump("customers"), start, "a preview must not write");
    let entry = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    assert_ne!(s.dump("customers"), start);
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump("customers"), start);
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::AlreadyUndone)));
}

#[tokio::test]
async fn never_overwrites_work_of_others() {
    let mut s = setup(CUSTOMERS).await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    s.sql.execute_batch("UPDATE customers SET visits = 7 WHERE id = 4").unwrap();
    let start = s.dump("customers");
    match s.db.apply(&s.journal, &preview, &Approved::All).await {
        Err(Error::Conflict(keys)) => assert_eq!(keys, [["4"]]),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.dump("customers"), start);
    assert!(s.journal.list().unwrap().0.is_empty());
    let entry = s.db.apply(&s.journal, &preview, &Approved::Only(vec![0])).await.unwrap();
    s.sql.execute_batch("UPDATE customers SET country = 'FR' WHERE id = 1").unwrap();
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::Conflict(_))));
}

#[tokio::test]
async fn deletes_inserts_and_edits() {
    let mut s = setup(CUSTOMERS).await;
    let t = "customers";
    s.there_and_back(t, json!({"table": t, "action": "delete", "filter": {"keys": [["1"], ["3"]]}})).await;
    s.there_and_back(t, json!({"table": t, "action": "delete", "filter": "all_rows"})).await;
    let rows = json!([{"name": "Eve"}, {"name": "O'\"Neil ünï 🎉", "visits": "5", "country": null}]);
    let entry = s.there_and_back(t, json!({"table": t, "action": "insert", "rows": rows})).await;
    assert_eq!(entry.rows[0].key, ["5"]);
    let rows = json!([{"key": ["1"], "set": {"name": "Anna", "visits": 3}}, {"key": ["2"], "set": {"country": null}}]);
    s.there_and_back(t, json!({"table": t, "action": "edit", "rows": rows})).await;
}

/// SQLite lets any value into almost any column. All of them have to survive.
#[tokio::test]
async fn mixed_values_keep_their_types() {
    let mut s = setup(
        "CREATE TABLE mixed (k PRIMARY KEY, i INTEGER, r REAL, n NUMERIC, t TEXT, b BLOB, x, d DATETIME) WITHOUT ROWID;
         INSERT INTO mixed VALUES (1, 'word', 1, '12abc', 5, 'text', 1.0, '2024-01-01'),
             ('1a', 9223372036854775807, 1e300, 0.1, x'00ff', x'', '0xff', 5),
             (x'ff', NULL, 9e999, -0.0, '', NULL, x'0102', NULL), (2.5, 1, 0.1, 1e20, 'ü', 3, 7, 1.5);
         CREATE TABLE strict (id INTEGER PRIMARY KEY, n INT, a ANY) STRICT;
         INSERT INTO strict VALUES (1, 1, '1'), (2, NULL, 1);",
    )
    .await;
    s.there_and_back("mixed", json!({"table": "mixed", "action": "delete", "filter": "all_rows"})).await;
    let set = json!({"i": "5", "r": "2", "n": "1.50", "t": 7, "b": "0xAB", "x": "9", "d": "2023-05-05"});
    let c = json!({"table": "mixed", "action": "update", "filter": "all_rows", "set": set});
    let entry = s.there_and_back("mixed", c).await;
    let Some(Image::Stored(after)) = &entry.rows[0].after else { panic!() };
    assert_eq!((&after["i"], &after["r"]), (&Stored::Int(5), &Stored::Real("2.0".into())));
    assert_eq!((&after["n"], &after["t"]), (&Stored::Real("1.5".into()), &Stored::Text("7".into())));
    assert_eq!((&after["b"], &after["x"]), (&Stored::Blob("ab".into()), &Stored::Text("9".into())));

    for key in ["1", "1a", "0xff", "2.5"] {
        s.there_and_back("mixed", json!({"table": "mixed", "action": "delete", "filter": {"keys": [[key]]}}))
            .await;
        let page = s.db.browse(&look(json!({"table": "mixed", "keys": [[key]]}))).await.unwrap();
        assert_eq!(page.rows.len(), 1, "{key}");
    }
    let word = json!({"table": "mixed", "action": "update", "filter": "all_rows", "set": {"i": "abc"}});
    assert!(matches!(s.db.preview(change(word)).await, Err(Error::BadChange(_))));
    let word = json!({"table": "strict", "action": "update", "filter": "all_rows", "set": {"n": "abc"}});
    assert!(matches!(s.db.preview(change(word)).await, Err(Error::BadChange(_))));
    s.there_and_back(
        "strict",
        json!({"table": "strict", "action": "update", "filter": "all_rows", "set": {"a": "x"}}),
    )
    .await;

    // Two keys that read the same can't be told apart, so neither is touched.
    s.sql.execute_batch("INSERT INTO mixed (k) VALUES ('1')").unwrap();
    let c = json!({"table": "mixed", "action": "delete", "filter": {"keys": [["1"]]}});
    assert!(matches!(s.db.preview(change(c)).await, Err(Error::Unsupported(..))));
}

#[tokio::test]
async fn refuses_side_effects_but_allows_the_rows_own_triggers() {
    let mut s = setup(
        "CREATE TABLE a (id INTEGER PRIMARY KEY, n INT, at TEXT);
         CREATE TABLE b (id INTEGER PRIMARY KEY, a REFERENCES a (id) ON DELETE CASCADE);
         CREATE TABLE quiet (k TEXT PRIMARY KEY, a REFERENCES a (id) ON DELETE SET NULL) WITHOUT ROWID;
         CREATE TABLE d (id INTEGER PRIMARY KEY, a REFERENCES a (id));
         CREATE TABLE logged (id INTEGER PRIMARY KEY, n INT);
         CREATE TABLE log (n);
         INSERT INTO a VALUES (1, 1, 'x'), (2, 1, 'x'), (3, 1, 'x'), (4, 1, 'x');
         INSERT INTO b VALUES (1, 1); INSERT INTO quiet VALUES ('q', 2); INSERT INTO d VALUES (1, 3);
         INSERT INTO logged VALUES (1, 1);
         CREATE TRIGGER t1 AFTER UPDATE ON logged BEGIN INSERT INTO log VALUES (NEW.n); END;
         CREATE TRIGGER t2 AFTER UPDATE OF n ON a BEGIN UPDATE a SET at = 'now' WHERE id = NEW.id; END;",
    )
    .await;
    let delete = |id: &str| json!({"table": "a", "action": "delete", "filter": {"keys": [[id]]}});
    let n = json!({"table": "logged", "action": "update", "filter": "all_rows", "set": {"n": 2}});
    for c in [delete("1"), delete("2"), n] {
        let e = s.apply(c).await.unwrap_err();
        assert!(matches!(e, Error::SideEffects(_)), "{e:?}");
    }
    assert!(s.apply(delete("3")).await.unwrap_err().to_string().contains("FOREIGN KEY"));
    assert_eq!((s.dump("a").len(), s.dump("b").len(), s.dump("log").len()), (4, 1, 0));
    s.there_and_back("a", delete("4")).await;

    let entry = s
        .apply(json!({"table": "a", "action": "update", "filter": "all_rows", "set": {"n": 9}}))
        .await
        .unwrap();
    assert_eq!(entry.also_changed, ["at"]);
    let undone = s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(undone.also_changed, ["at"], "the trigger runs again");
}

#[tokio::test]
async fn conflicts_fail_whatever_the_table_says() {
    let mut s = setup(
        "CREATE TABLE u (id INTEGER PRIMARY KEY, code TEXT UNIQUE ON CONFLICT REPLACE);
         INSERT INTO u VALUES (1, 'a'), (2, 'b');",
    )
    .await;
    let start = s.dump("u");
    let update = json!({"table": "u", "action": "update", "filter": {"keys": [["1"]]}, "set": {"code": "b"}});
    let insert = json!({"table": "u", "action": "insert", "rows": [{"code": "b"}]});
    for c in [update, insert] {
        assert!(s.apply(c).await.unwrap_err().to_string().contains("UNIQUE"));
        assert_eq!(s.dump("u"), start);
    }
}

#[tokio::test]
async fn refuses_what_it_cannot_undo() {
    let mut s = setup(
        "CREATE TABLE no_key (n); CREATE VIEW seen AS SELECT 1 AS one;
         CREATE VIRTUAL TABLE words USING fts5(t); INSERT INTO words VALUES ('hello');
         CREATE TABLE code (k TEXT PRIMARY KEY, n INT, twice AS (n * 2)); INSERT INTO code VALUES (NULL, 1), ('a', 1);",
    )
    .await;
    for table in ["no_key", "seen", "words"] {
        let e = s.db.preview(change(json!({"table": table, "action": "delete", "filter": "all_rows"}))).await;
        assert!(matches!(e, Err(Error::Unsupported(..))), "{table}");
        assert!(s.db.browse(&look(json!({"table": table}))).await.unwrap().locked.is_some());
    }
    for c in [
        json!({"table": "code", "action": "delete", "filter": "all_rows"}),
        json!({"table": "code", "action": "insert", "rows": [{"n": 1}]}),
        json!({"table": "code", "action": "update", "filter": {"keys": [["a"]]}, "set": {"twice": 1}}),
    ] {
        assert!(matches!(s.db.preview(change(c)).await, Err(Error::Unsupported(..) | Error::BadChange(_))));
    }
    let c = json!({"table": "code", "action": "update", "filter": {"keys": [["a"]]}, "set": {"n": 4}});
    assert_eq!(s.there_and_back("code", c).await.also_changed, ["twice"]);
}

#[tokio::test]
async fn lists_and_describes_tables() {
    let mut s = setup(
        "CREATE TABLE kinds (code TEXT PRIMARY KEY);
         CREATE TABLE things (id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL REFERENCES kinds,
                              size VARCHAR(5) DEFAULT 'm', big INT AS (id + 1));
         CREATE VIEW seen AS SELECT 1 AS one;",
    )
    .await;
    let names: Vec<_> =
        s.db.tables().await.unwrap().into_iter().map(|t| (t.schema, t.name, t.view)).collect();
    assert_eq!(
        names,
        [(None, "kinds".into(), false), (None, "seen".into(), true), (None, "things".into(), false)]
    );
    let page = s.db.browse(&look(json!({"table": "things"}))).await.unwrap();
    assert_eq!(page.locked, None);
    let f = &page.fields;
    assert!(f[0].key && f[0].has_default && !f[0].can_be_empty && !f[0].text);
    let target = f[1].points_to.as_ref().unwrap();
    assert!(f[1].text && (target.table.as_str(), target.field.as_str()) == ("kinds", "code"));
    assert!(f[2].has_default && f[2].kind == "varchar(5)" && f[3].generated);
}

#[tokio::test]
async fn sorts_filters_searches_and_pages() {
    let mut s = setup(
        "CREATE TABLE p (id INTEGER PRIMARY KEY, name TEXT, price NUMERIC, x);
         INSERT INTO p VALUES (1, 'Red_Hat', 1, 5), (2, 'red%hat', 1.01, '5'), (3, 'ÜBER', NULL, x'0aff'), (4, NULL, 100.5, 40);",
    )
    .await;
    let mut ids = async |v: Value| -> Vec<String> {
        let mut all = json!({"table": "p", "limit": 10});
        all.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
        let page = s.db.browse(&look(all.clone())).await.unwrap();
        let ids: Vec<_> = page.rows.iter().map(|r| r.key[0].clone()).collect();
        if all.get("offset").is_none() {
            assert_eq!(s.db.count(&look(all)).await.unwrap().rows as usize, ids.len());
        }
        ids
    };
    let test = |field: &str, is: Value| json!({"conditions": [{"field": field, "is": is}]});
    assert_eq!(ids(json!({"sort": [{"field": "price", "down": true}]})).await, ["4", "2", "1", "3"]);
    assert_eq!(ids(json!({"limit": 2, "offset": 1})).await, ["2", "3"]);
    assert_eq!(ids(json!({"search": "D_h"})).await, ["1"]);
    assert_eq!(ids(json!({"search": "über"})).await, ["3"]);
    assert_eq!(ids(json!({"search": "0x0A"})).await, ["3"]);
    assert_eq!(ids(test("price", json!({"less": "1.005"}))).await, ["1"]);
    assert_eq!(ids(test("name", json!({"not_equal": "ÜBER"}))).await, ["1", "2", "4"]);
    assert_eq!(ids(test("name", json!("empty"))).await, ["4"]);
    // What someone types is text, but the column may hold numbers.
    assert_eq!(ids(test("x", json!({"equal": "5"}))).await, ["1", "2"]);
    assert_eq!(ids(test("x", json!({"not_equal": "5"}))).await, ["3", "4"]);
    let keys: Vec<_> = (1..=9_000).map(|i| json!([i.to_string()])).collect();
    assert_eq!(ids(json!({"keys": keys})).await.len(), 4);
}

#[tokio::test]
async fn queries_only_read() {
    let mut s = setup(CUSTOMERS).await;
    let start = s.dump("customers");
    let page =
        s.db.query("SELECT id, id, name AS n, 1.5, NULL, x'ff' FROM customers ORDER BY 1;", false)
            .await
            .unwrap();
    let first: Vec<_> = page.rows[0].cells.iter().map(|c| c.text.as_deref()).collect();
    assert_eq!(first, [Some("1"), Some("1"), Some("Ana"), Some("1.5"), None, Some("0xff")]);
    assert!(!s.db.query("EXPLAIN QUERY PLAN SELECT * FROM customers", false).await.unwrap().rows.is_empty());
    for bad in [
        "DELETE FROM customers",
        "SELECT 1; DELETE FROM customers",
        "WITH x AS (SELECT 1) DELETE FROM customers",
        "WITH x AS (SELECT 1) DELETE FROM customers RETURNING id",
        "PRAGMA query_only = OFF",
        "ATTACH 'other.db' AS other",
        "SELECT load_extension('x')",
        "VACUUM",
        "",
    ] {
        assert!(s.db.query(bad, false).await.is_err(), "{bad}");
        assert_eq!(s.dump("customers"), start, "{bad}");
    }
    let many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000) SELECT i, printf('%.900c', 'x') FROM n";
    let page = s.db.query(many, false).await.unwrap();
    assert_eq!((page.rows.len(), page.more, page.rows[0].cells[1].cut), (500, true, true));
    assert_eq!(s.db.query_value(many, 700, 0).await.unwrap().as_deref(), Some("701"));
    assert!(matches!(s.db.query_value("SELECT 1", 5, 0).await, Err(Error::NotFound(_))));
}

#[tokio::test]
async fn a_busy_query_can_be_stopped() {
    let mut s = setup("").await;
    let stopper = s.db.stopper().unwrap();
    let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
    let start = std::time::Instant::now();
    let (done, _) = tokio::join!(s.db.query(endless, false), async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        stopper.stop().await
    });
    assert!(matches!(done, Err(Error::Stopped)), "{done:?}");
    assert!(start.elapsed().as_secs() < 3);
    assert_eq!(s.db.query("SELECT 1", false).await.unwrap().rows.len(), 1);
}

#[tokio::test]
async fn waits_for_other_programs_then_says_so() {
    let mut s = setup(CUSTOMERS).await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    s.sql.execute_batch("BEGIN IMMEDIATE").unwrap();
    let e = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap_err();
    assert!(e.to_string().contains("another program"), "{e}");
    s.sql.execute_batch("ROLLBACK").unwrap();
    s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
}

#[tokio::test]
async fn opens_only_real_database_files() {
    let s = setup(CUSTOMERS).await;
    let try_open = async |link: String| Database::connect(&link).await.map(drop).unwrap_err();
    let missing = s.dir.path().join("missing.db");
    assert!(matches!(try_open(link(&missing)).await, Error::BadFile(..)));
    assert!(!missing.exists(), "a wrong path must not make a new file");
    let other = s.dir.path().join("notes.txt");
    std::fs::write(&other, "just some notes, and long enough to be read as a header by mistake".repeat(20))
        .unwrap();
    assert!(try_open(link(&other)).await.to_string().contains("isn't a SQLite database"));
    assert!(matches!(try_open(link(s.dir.path())).await, Error::BadFile(..)));
    assert!(matches!(try_open("sqlite://".into()).await, Error::NoDatabaseName));
    assert!(matches!(try_open("sqlite://some/file.db".into()).await, Error::BadLink(_)));
    let far =
        Connection { link: s.link.as_str().into(), password: None, place: Place::Online(Ssl::default()) };
    assert!(matches!(Database::open(&far).await, Err(Error::BadLink(_))));

    let mut db = Database::connect(&s.link).await.unwrap();
    assert!(!db.is_closed() && db.answers().await);
    let path = std::fs::read_dir(s.dir.path()).unwrap().map(|f| f.unwrap().path());
    let path = path.into_iter().find(|p| p.extension().is_some_and(|e| e == "db")).unwrap();
    std::fs::rename(&path, s.dir.path().join("moved")).unwrap();
    assert!(db.is_closed() && db.tables().await.is_err());
}

#[tokio::test]
async fn handles_many_rows() {
    let mut s = setup(
        "CREATE TABLE many (a INT, b TEXT, v TEXT, PRIMARY KEY (a, b));
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10000)
         INSERT INTO many SELECT i, 'k' || (i % 7), 'old' || i FROM n;",
    )
    .await;
    s.there_and_back(
        "many",
        json!({"table": "many", "action": "update", "filter": "all_rows", "set": {"v": "new"}}),
    )
    .await;
    s.there_and_back("many", json!({"table": "many", "action": "delete", "filter": "all_rows"})).await;
    s.sql.execute_batch("INSERT INTO many VALUES (0, 'x', 'x')").unwrap();
    let c = change(json!({"table": "many", "action": "delete", "filter": "all_rows"}));
    assert!(matches!(s.db.preview(c).await, Err(Error::TooManyRows(_))));
}

/// Dumps to a file and returns what was written.
async fn dumped(db: &mut Database, table: Option<(Option<&str>, &str)>) -> (Dumped, String) {
    let file = tempfile::NamedTempFile::new().unwrap();
    let done = db.dump(table, Box::new(file.reopen().unwrap())).await.unwrap();
    (done, std::fs::read_to_string(file.path()).unwrap())
}

#[tokio::test]
async fn a_dump_makes_the_same_file_again() {
    let mut s = setup(
        "CREATE TABLE \"my \"\"t\" (id INTEGER PRIMARY KEY AUTOINCREMENT, v, twice AS (id * 2) -- the end
         );
         CREATE TABLE plain (k TEXT PRIMARY KEY, n REAL) WITHOUT ROWID; CREATE INDEX by_v ON \"my \"\"t\" (v);
         CREATE VIEW seen AS SELECT v FROM \"my \"\"t\"; CREATE VIRTUAL TABLE words USING fts5(w);
         CREATE TRIGGER t AFTER INSERT ON plain BEGIN DELETE FROM plain WHERE k = 'gone'; END;
         INSERT INTO \"my \"\"t\" (v) VALUES ('O''Neil' || char(10)), (x'00ff'), (0.1), (9e999), (NULL), (5),
            ('a' || char(0) || 'b'), ('last'); DELETE FROM \"my \"\"t\" WHERE v = 'last';
         INSERT INTO plain VALUES ('a', 1), ('b', 1.5); INSERT INTO words VALUES ('hello')",
    )
    .await;
    let (done, sql) = dumped(&mut s.db, None).await;
    assert_eq!((done.tables, done.rows), (2, 9));
    assert_eq!(done.left, ["words (a virtual table)"]);
    let mut copy = setup(&sql).await;
    let all = |file: &File, sql: &str| -> Vec<String> {
        let mut query = file.prepare(sql).unwrap();
        let rows = query.query_map([], |r| Ok(format!("{:?} {:?}", r.get_ref(0)?, r.get_ref(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    for sql in ["SELECT id, v FROM \"my \"\"t\"", "SELECT * FROM plain", "SELECT * FROM sqlite_sequence"] {
        assert_eq!(all(&s.sql, sql), all(&copy.sql, sql), "{sql}");
    }
    assert_eq!(dumped(&mut copy.db, None).await.1, sql);
    let (done, sql) = dumped(&mut s.db, Some((None, "plain"))).await;
    assert!(done.tables == 1 && sql.contains("CREATE TRIGGER") && !sql.contains("by_v"));

    let about = s.db.about(Some((None, "my \"t"))).await.unwrap();
    assert!(about.sql.unwrap().contains("CREATE INDEX by_v"));
    assert_eq!(s.db.about(None).await.unwrap().facts[0].0, "File");
}

#[tokio::test]
async fn tells_how_a_table_is_built() {
    let mut s = setup(
        "CREATE TABLE pair (a, b, PRIMARY KEY (b, a));
         CREATE TABLE node (id INTEGER PRIMARY KEY, up REFERENCES Node, a, b, name TEXT NOT NULL DEFAULT 'x',
            loud AS (upper(name)), FOREIGN KEY (b, a) REFERENCES pair);
         CREATE UNIQUE INDEX one_name ON node (lower(name), a) WHERE a > 0; CREATE VIEW seen AS SELECT id FROM node",
    )
    .await;
    let node = s.db.about(Some((None, "node"))).await.unwrap();
    let names = |l: &[&str]| l.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
    let column = |name: &str| node.columns.iter().find(|c| c.name == name).unwrap();
    assert!(column("id").key && column("id").counts);
    assert_eq!((column("name").default.as_deref(), column("name").can_be_empty), (Some("'x'"), false));
    assert!(column("loud").computed.is_some() && column("a").computed.is_none());
    assert_eq!(node.indexes.len(), 1);
    assert_eq!(node.indexes[0].columns, ["(calculated)", "a"]);
    assert!(node.indexes[0].unique && node.indexes[0].only.is_some());
    let links: Vec<_> = node
        .links
        .iter()
        .map(|l| (l.incoming, l.table.to_lowercase(), l.columns.clone(), l.theirs.clone()))
        .collect();
    assert_eq!(
        links,
        [
            (false, "node".into(), names(&["up"]), names(&["id"])),
            (false, "pair".into(), names(&["b", "a"]), names(&["b", "a"])),
            (true, "node".into(), names(&["id"]), names(&["up"])),
        ]
    );
    assert!(s.db.about(Some((None, "pair"))).await.unwrap().indexes[0].primary);
    let seen = s.db.about(Some((None, "seen"))).await.unwrap();
    assert!(seen.columns.len() == 1 && seen.indexes.is_empty() && seen.links.is_empty());

    // A view of a table that is gone doesn't get in the way.
    s.sql
        .execute_batch("CREATE TABLE gone (a); CREATE VIEW lost AS SELECT a FROM gone; DROP TABLE gone")
        .unwrap();
    let map = s.db.map().await.unwrap();
    let (tables, mut links) = drawn(&map);
    links.sort();
    assert_eq!(tables, ["lost ", "node id*,up,a,b,name,loud", "pair a*,b*", "seen id"]);
    assert_eq!(links, ["node.b,a pair.b,a", "node.up node.id"]);
}

/// Tables with their columns, a star after those of the key, and links.
fn drawn(map: &pairbase_core::Map) -> (Vec<String>, Vec<String>) {
    let columns = |t: &pairbase_core::MapTable| -> Vec<_> {
        t.columns.iter().map(|c| format!("{}{}", c.name, if c.key { "*" } else { "" })).collect()
    };
    let name = |i: usize| map.tables[i].name.to_lowercase();
    (
        map.tables.iter().map(|t| format!("{} {}", t.name, columns(t).join(","))).collect(),
        map.links
            .iter()
            .map(|l| {
                format!("{}.{} {}.{}", name(l.from), l.columns.join(","), name(l.to), l.theirs.join(","))
            })
            .collect(),
    )
}

fn alter(v: Value) -> Alter {
    serde_json::from_value(v).unwrap()
}

impl Setup {
    /// Works out the SQL, checks that this alone did nothing, and then runs it.
    async fn build(&mut self, table: &str, change: Value) -> Result<String> {
        let (at, change) = ((None, table), alter(change));
        let before = self.db.about(Some(at)).await?;
        let sql = self.db.alter(at, &change, None).await?;
        assert_eq!(self.db.about(Some(at)).await?, before);
        self.db.alter(at, &change, Some(&sql)).await?;
        Ok(sql.join("; "))
    }
}

#[tokio::test]
async fn changes_how_a_table_is_built() {
    let mut s = setup(
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT, age INT); INSERT INTO people VALUES (1, 'Ann', 5);
         CREATE VIEW seen AS SELECT id FROM people",
    )
    .await;
    let sql = s.build(
        "people",
        json!({"do": "add_column", "name": "we\"ird", "kind": "TEXT", "required": true, "default": "'new'"}),
    );
    assert_eq!(
        sql.await.unwrap(),
        r#"ALTER TABLE "people" ADD COLUMN "we""ird" TEXT DEFAULT 'new' NOT NULL"#
    );
    s.build("people", json!({"do": "drop_column", "column": "we\"ird"})).await.unwrap();
    s.build("people", json!({"do": "change_column", "column": "name", "name": "title"})).await.unwrap();
    assert!(
        s.build("people", json!({"do": "change_column", "column": "title", "kind": "INT"})).await.is_err()
    );
    s.build("people", json!({"do": "add_index", "name": "by_age", "columns": ["age"], "unique": false}))
        .await
        .unwrap();
    // SQLite refuses this while an index needs it.
    assert!(s.build("people", json!({"do": "drop_column", "column": "age"})).await.is_err());
    // Only an index of this table, and none that a rule needs.
    s.db.execute_change("CREATE TABLE other (id int, code text UNIQUE)").await.unwrap();
    assert!(s.build("other", json!({"do": "drop_index", "name": "by_age"})).await.is_err());
    assert!(s.build("other", json!({"do": "drop_index", "name": "sqlite_autoindex_other_1"})).await.is_err());
    s.build("people", json!({"do": "drop_index", "name": "by_age"})).await.unwrap();
    s.build("people", json!({"do": "drop_column", "column": "age"})).await.unwrap();
    let drop = alter(json!({"do": "drop_column", "column": "title"}));
    let other = vec!["DROP TABLE people".to_owned()];
    assert!(s.db.alter((None, "people"), &drop, Some(&other)).await.is_err());
    assert!(s.db.alter((None, "seen"), &drop, None).await.is_err());
    s.build("people", json!({"do": "rename_table", "to": "persons"})).await.unwrap();
    assert_eq!(s.dump("persons"), ["Integer(1)|Text([65, 110, 110])"]);
}

#[tokio::test]
async fn makes_tables_and_links() {
    let mut s = setup("").await;
    let id = json!({"name": "id", "kind": "INTEGER", "key": true, "counts": true});
    let make = async |s: &mut Setup, table: &str, columns: Value| {
        let (at, change) = ((None, table), alter(json!({"do": "create_table", "columns": columns})));
        let sql = s.db.alter(at, &change, None).await?;
        assert!(s.db.about(Some(at)).await.is_err(), "looking made nothing");
        assert!(s.db.alter(at, &change, Some(&["DROP TABLE x".to_owned()])).await.is_err());
        s.db.alter(at, &change, Some(&sql)).await?;
        Ok::<_, Error>(sql.join("; "))
    };
    let people = json!([id, {"name": "na\"me", "kind": "varchar(20)", "required": true, "default": "'new'"}]);
    make(&mut s, "people", people.clone()).await.unwrap();
    let to = json!({"table": "people", "columns": ["id"]});
    let orders =
        json!([id, {"name": "who", "kind": "INTEGER", "to": to}, {"name": "helper", "kind": "INTEGER"}]);
    let sql = make(&mut s, "orders", orders).await.unwrap();
    assert!(sql.contains("FOREIGN KEY (\"who\") REFERENCES"), "{sql}");

    let about = s.db.about(Some((None, "people"))).await.unwrap();
    assert!(about.columns[0].key && about.columns[0].counts && !about.columns[1].can_be_empty);
    assert_eq!(s.db.about(Some((None, "orders"))).await.unwrap().links.len(), 1);
    // The name is taken, or the change makes no sense.
    assert!(make(&mut s, "people", people).await.unwrap_err().to_string().contains("already"));
    for bad in [
        json!([]),
        json!([{"name": "", "kind": "int"}]),
        json!([{"name": "a", "kind": "int, b int"}]),
        json!([{"name": "a", "kind": "INTEGER", "counts": true}]),
        json!([{"name": "a", "kind": "int", "to": {"table": "people", "columns": []}}]),
    ] {
        assert!(make(&mut s, "bad", bad.clone()).await.is_err(), "{bad}");
    }

    // A column that is there already can't be linked, but a new one can.
    let link = json!({"do": "add_link", "columns": ["helper"], "to": to});
    assert!(s.build("orders", link).await.unwrap_err().to_string().contains("when it is added"));
    let helped = json!({"table": "people", "columns": ["id"], "on_delete": "empty"});
    s.build("orders", json!({"do": "add_column", "name": "second", "kind": "INTEGER", "to": helped}))
        .await
        .unwrap();
    let links = s.db.map().await.unwrap().links;
    assert_eq!(links.len(), 2);
    assert!(s.build("orders", json!({"do": "drop_link", "name": "x"})).await.is_err());

    // The database numbers the rows and watches the links.
    s.db.execute_change("INSERT INTO people DEFAULT VALUES").await.unwrap();
    s.db.execute_change("INSERT INTO orders (who) VALUES (1)").await.unwrap();
    assert!(s.db.execute_change("INSERT INTO orders (who) VALUES (9)").await.is_err());
    assert!(s.db.execute_change("DELETE FROM people").await.is_err());
}

fn steps(v: Value) -> Vec<Step> {
    serde_json::from_value(v).unwrap()
}

#[tokio::test]
async fn applies_a_whole_design() {
    let mut s = setup(
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name varchar(20), old int);
         INSERT INTO people VALUES (1, 'Ann', 5)",
    )
    .await;
    let all = steps(json!([
        {"table": "people", "change": {"do": "drop_column", "column": "old"}},
        {"table": "people", "change": {"do": "change_column", "column": "name", "name": "title"}},
        {"table": "pets", "change": {"do": "create_table", "columns": [
            {"name": "id", "kind": "INTEGER", "key": true, "counts": true},
            {"name": "owner", "kind": "bigint", "to": {"table": "people", "columns": ["id"]}}]}},
        {"table": "people", "change": {"do": "rename_table", "to": "persons"}}
    ]));
    let before = s.db.map().await.unwrap();
    let plan = s.db.alter_all(&all, None).await.unwrap();
    assert!(plan.done == 0 && plan.sql.len() == all.len());
    // Only all of what was approved runs.
    assert!(s.db.alter_all(&all, Some(&plan.sql[1..])).await.is_err());
    assert!(s.db.alter_all(&[], None).await.is_err());
    let twice = [all[2].clone(), all[2].clone()];
    assert!(s.db.alter_all(&twice, None).await.unwrap_err().to_string().contains("already"));
    assert_eq!(s.db.map().await.unwrap(), before);

    let built = s.db.alter_all(&all, Some(&plan.sql)).await.unwrap();
    assert!(built.done == all.len() && built.why.is_none());
    let map = s.db.map().await.unwrap();
    assert_eq!(map.tables.iter().map(|t| &*t.name).collect::<Vec<_>>(), ["persons", "pets"]);
    assert_eq!(map.tables[0].columns.iter().map(|c| &*c.name).collect::<Vec<_>>(), ["id", "title"]);
    assert_eq!((map.links[0].from, map.links[0].to, map.links[0].name.is_some()), (1, 0, false));
    assert_eq!(s.dump("persons").len(), 1);
}

#[tokio::test]
async fn undoes_a_design_that_fails_halfway() {
    let mut s = setup(
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name varchar(20), old int);
         INSERT INTO people VALUES (1, 'Ann', 5)",
    )
    .await;
    let all = steps(json!([
        {"table": "pets", "change": {"do": "create_table", "columns": [{"name": "id", "kind": "int"}]}},
        {"table": "people", "change": {"do": "add_index", "name": "no", "columns": ["missing"]}},
        {"table": "people", "change": {"do": "drop_column", "column": "old"}}
    ]));
    let plan = s.db.alter_all(&all, None).await.unwrap();
    let before = s.db.map().await.unwrap();
    assert!(s.db.alter_all(&all, Some(&plan.sql)).await.is_err());
    assert_eq!(s.db.map().await.unwrap(), before);
}

#[tokio::test]
async fn desktop_changes_execute_once() {
    let mut s = setup("CREATE TABLE seed (id INTEGER)").await;
    let db = &mut s.db;
    assert_eq!(db.editor_change("-- note\nUPDATE t SET n = 2;").unwrap().as_deref(), Some("UPDATE"));
    assert!(db.editor_change("SELECT 1").unwrap().is_none());
    db.execute_change("CREATE TABLE manual_sql (n INTEGER)").await.unwrap();
    assert_eq!(db.execute_change("INSERT INTO manual_sql VALUES (1)").await.unwrap(), 1);
    assert!(db.execute_change("DELETE FROM manual_sql; DROP TABLE manual_sql").await.is_err());
    assert_eq!(db.execute_change("UPDATE manual_sql SET n = 2").await.unwrap(), 1);
    db.execute_change("ALTER TABLE manual_sql ADD COLUMN label TEXT").await.unwrap();
    let page = db.query("SELECT n, label FROM manual_sql", false).await.unwrap();
    assert_eq!(page.rows[0].cells[0].text.as_deref(), Some("2"));
    assert_eq!(db.execute_change("DELETE FROM manual_sql").await.unwrap(), 1);
    db.execute_change("DROP TABLE manual_sql").await.unwrap();
}
