//! Run with `scripts/test.sh mysql` or `mariadb`, which start a throwaway server.

use mysql_async::{Conn, prelude::Queryable};
use pairbase_core::*;
use serde_json::{Value, json};

struct Setup {
    db: Database,
    /// A second, ordinary connection: the outside world.
    sql: Conn,
    journal: Journal,
    url: String,
    _dir: tempfile::TempDir,
}

/// Each test gets its own database, so tests can run side by side.
async fn setup(schema: &[&str]) -> Setup {
    let server = std::env::var("PAIRBASE_TEST_MYSQL").expect("run these tests with scripts/test.sh");
    let name = format!("t{}", uuid::Uuid::new_v4().simple());
    let mut sql = Conn::from_url(format!("{server}/mysql?prefer_socket=false")).await.unwrap();
    sql.query_drop(format!("CREATE DATABASE {name} CHARACTER SET utf8mb4")).await.unwrap();
    sql.query_drop(format!("USE {name}")).await.unwrap();
    // Pairbase shows moments in UTC, whatever the server's own clock says.
    sql.query_drop("SET SESSION time_zone = '+00:00'").await.unwrap();
    for statement in schema {
        sql.query_drop(*statement).await.unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{server}/{name}");
    Setup {
        db: Database::connect(&url).await.unwrap(),
        sql,
        journal: Journal::open(dir.path().join("journal")).unwrap(),
        url,
        _dir: dir,
    }
}

fn change(v: Value) -> Change {
    serde_json::from_value(v).unwrap()
}

fn look(v: Value) -> Look {
    serde_json::from_value(v).unwrap()
}

fn texts(page: &Page) -> Vec<Vec<Option<&str>>> {
    page.rows.iter().map(|r| r.cells.iter().map(|c| c.text.as_deref()).collect()).collect()
}

impl Setup {
    async fn run(&mut self, sql: &str) {
        self.sql.query_drop(sql).await.unwrap();
    }
    /// Everything in a table, in the server's own words.
    async fn dump(&mut self, table: &str) -> Vec<String> {
        let rows: Vec<mysql_async::Row> = self.sql.query(format!("SELECT * FROM {table}")).await.unwrap();
        let mut rows: Vec<_> = rows.into_iter().map(|r| format!("{:?}", r.unwrap())).collect();
        rows.sort();
        rows
    }
    async fn apply(&mut self, c: Value) -> Result<Entry> {
        let preview = self.db.preview(change(c)).await?;
        self.db.apply(&self.journal, &preview, &Approved::All).await
    }
    /// Applies, checks that something changed, undoes, and checks that everything is back.
    async fn there_and_back(&mut self, table: &str, c: Value) -> Entry {
        let start = self.dump(table).await;
        let entry = self.apply(c).await.unwrap();
        assert_ne!(self.dump(table).await, start);
        let undone = self.db.undo(&self.journal, entry.id).await.unwrap();
        assert_eq!(undone.state, State::Undone);
        assert_eq!(self.dump(table).await, start);
        entry
    }
}

const CUSTOMERS: [&str; 2] = [
    "CREATE TABLE customers (id int PRIMARY KEY AUTO_INCREMENT, name varchar(50) NOT NULL, country varchar(9),
                             visits int DEFAULT 0)",
    "INSERT INTO customers (name, country) VALUES ('Ana', 'uk'), ('Ben', 'GB'), ('Cy', NULL), ('Di', 'uk')",
];

fn fix_country() -> Value {
    json!({"table": "customers", "action": "update",
           "filter": {"where": [{"field": "country", "is": {"equal": "uk"}}]}, "set": {"country": "GB"}})
}

#[tokio::test]
async fn update_preview_apply_undo() {
    let mut s = setup(&CUSTOMERS).await;
    let start = s.dump("customers").await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    assert_eq!(preview.rows().len(), 2);
    assert_eq!(s.dump("customers").await, start, "a preview must not write");
    let entry = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    assert_eq!((entry.state, entry.also_changed.len()), (State::Applied, 0));
    assert_ne!(s.dump("customers").await, start);
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump("customers").await, start);
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::AlreadyUndone)));
}

#[tokio::test]
async fn never_overwrites_work_of_others() {
    let mut s = setup(&CUSTOMERS).await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    s.run("UPDATE customers SET visits = 7 WHERE id = 4").await;
    let start = s.dump("customers").await;
    match s.db.apply(&s.journal, &preview, &Approved::All).await {
        Err(Error::Conflict(keys)) => assert_eq!(keys, [["4"]]),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.dump("customers").await, start);
    assert!(s.journal.list().unwrap().0.is_empty());

    let entry = s.db.apply(&s.journal, &preview, &Approved::Only(vec![0])).await.unwrap();
    s.run("UPDATE customers SET country = 'FR' WHERE id = 1").await;
    let start = s.dump("customers").await;
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::Conflict(_))));
    assert_eq!(s.dump("customers").await, start);
}

#[tokio::test]
async fn a_locked_row_gives_a_clear_message() {
    let mut s = setup(&CUSTOMERS).await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    s.run("START TRANSACTION").await;
    s.run("UPDATE customers SET visits = 7 WHERE id = 4").await;
    let e = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap_err();
    assert!(e.to_string().contains("someone else"), "{e}");
    s.run("ROLLBACK").await;
    s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
}

#[tokio::test]
async fn deletes_inserts_and_edits() {
    let mut s = setup(&CUSTOMERS).await;
    s.there_and_back(
        "customers",
        json!({"table": "customers", "action": "delete", "filter": {"keys": [["1"], ["3"]]}}),
    )
    .await;
    s.there_and_back("customers", json!({"table": "customers", "action": "delete", "filter": "all_rows"}))
        .await;
    let entry = s
        .there_and_back(
            "customers",
            json!({"table": "customers", "action": "insert",
                   "rows": [{"name": "Eve"}, {"name": "O'\"Neil\\ ünï 🎉", "visits": "5", "country": null}, {"id": 0, "name": "Zero"}]}),
        )
        .await;
    assert_eq!(entry.rows[0].key.len(), 1);
    assert_eq!(entry.rows[2].key, ["0"], "0 is a value, not a request for the next number");
    s.there_and_back(
        "customers",
        json!({"table": "customers", "action": "edit", "rows": [
            {"key": ["1"], "set": {"name": "Anna", "visits": 3}}, {"key": ["2"], "set": {"country": null}},
            {"key": ["4"], "set": {"visits": null}}]}),
    )
    .await;
}

/// One value of every type goes there and back without changing.
#[tokio::test]
async fn every_type_survives() {
    let mut s = setup(&[
        "CREATE TABLE things (id bigint unsigned PRIMARY KEY, note varchar(20),
            i8 tinyint, u64 bigint unsigned, i64 bigint, d decimal(30,10), f float, g double, b1 bit(10), y year,
            da date, dt datetime(6), ts timestamp(3) NULL, tm time(2), c char(5), v varchar(200), t longtext,
            bi binary(4), vb varbinary(20), bl longblob, e enum('a','it''s'), st set('x','y','z'),
            j json, po point, l1 varchar(20) CHARACTER SET latin1, `we``ird name` int)",
        "INSERT INTO things VALUES (18446744073709551615, 'full', -128, 18446744073709551615, -9223372036854775808,
            -12345678901234567890.0123456789, 0.1, 1.7976931348623157e308, b'1000000001', 1999,
            '2024-02-29', '2024-02-29 23:59:59.123456', '2038-01-01 00:00:00.123', '-838:59:58.99', 'ab', ' sp ',
            'long', x'00ff', x'0001fe', x'deadbeef00', 'it''s', 'x,z', '{\"b\": [1, 2.50, null], \"a\": \"é\"}',
            ST_GeomFromText('POINT(1 2)', 4326), 'café', 5)",
        "INSERT INTO things (id, note) VALUES (2, 'empty')",
        "INSERT INTO things (id, note, f, g, tm, v, bl) VALUES (3, 'edge', 16777216.5, -0.1, '00:00:00', '', '')",
    ])
    .await;
    s.there_and_back("things", json!({"table": "things", "action": "delete", "filter": "all_rows"})).await;
    s.there_and_back(
        "things",
        json!({"table": "things", "action": "update", "filter": "all_rows", "set": {
            "i8": 127, "u64": "18446744073709551614", "i64": "-5", "d": "1.5", "f": "2.25", "g": 1e-7, "b1": "3",
            "y": "2024", "da": "2023-1-5", "dt": "2023-01-05T10:00", "ts": "2023-01-05 10:00:00", "tm": "10:00",
            "c": "xy ", "v": "0x41", "t": "tex't", "bi": "0x01", "vb": "0x", "bl": "0xABCD", "e": "A", "st": "z,x",
            "j": {"k": [true, 1]}, "po": null, "l1": "ü", "we`ird name": 9, "note": null}}),
    )
    .await;

    let page = s.db.browse(&look(json!({"table": "things", "limit": 5, "full": true}))).await.unwrap();
    let of = |row: usize, name: &str| {
        let i = page.fields.iter().position(|f| f.name == name).unwrap();
        page.rows[row].cells[i].text.clone()
    };
    for (name, value) in [
        ("d", "-12345678901234567890.0123456789"),
        ("f", "0.1"),
        ("g", "1.7976931348623157e308"),
        ("b1", "513"),
        ("dt", "2024-02-29 23:59:59.123456"),
        ("ts", "2038-01-01 00:00:00.123"),
        ("tm", "-838:59:58.99"),
        ("bi", "0x00ff0000"),
        ("bl", "0xdeadbeef00"),
        ("st", "x,z"),
        ("da", "2024-02-29"),
        ("l1", "café"),
        ("u64", "18446744073709551615"),
        ("y", "1999"),
    ] {
        assert_eq!(of(2, name).as_deref(), Some(value), "{name}");
    }
    assert_eq!((of(1, "v").as_deref(), of(0, "v")), (Some(""), None));

    // The shown result of a change is what really gets stored.
    let preview =
        s.db.preview(change(json!({"table": "things", "action": "update", "filter": {"keys": [["2"]]},
        "set": {"d": "1.00000000005", "ts": "2023-01-05 10:00:00.0014", "bi": "0x01", "st": "z,x,x"}})));
    let preview = preview.await.unwrap();
    let Some(Image::Row(after)) = &preview.rows()[0].after else { panic!() };
    for (name, value) in
        [("d", "1.0000000001"), ("ts", "2023-01-05 10:00:00.001"), ("bi", "0x01000000"), ("st", "x,z")]
    {
        assert_eq!(after[name].as_deref(), Some(value), "{name}");
    }
    s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    for (name, value) in [
        ("i8", "128"),
        ("i8", "1.5"),
        ("u64", "-1"),
        ("d", "abc"),
        ("da", "2023-02-30"),
        ("dt", "soon"),
        ("e", "c"),
        ("st", "x,q"),
        ("tm", "abc"),
        ("g", "NaN"),
    ] {
        let c =
            json!({"table": "things", "action": "update", "filter": {"keys": [["2"]]}, "set": {name: value}});
        let e = s.db.preview(change(c)).await.unwrap_err();
        assert!(matches!(&e, Error::BadChange(m) if m.contains(name)), "{name} {value}: {e:?}");
    }
    // Too long is refused by the database, not cut.
    let long =
        json!({"table": "things", "action": "update", "filter": {"keys": [["2"]]}, "set": {"c": "abcdef"}});
    let start = s.dump("things").await;
    assert!(s.apply(long).await.is_err());
    assert_eq!(s.dump("things").await, start);
}

#[tokio::test]
async fn old_impossible_dates_can_be_put_back() {
    let mut s = setup(&[
        "SET SESSION sql_mode = 'ALLOW_INVALID_DATES'",
        "CREATE TABLE old (id int PRIMARY KEY, d date, t datetime)",
        "INSERT INTO old VALUES (1, '0000-00-00', '2023-02-30 01:00:00'), (2, '2023-00-01', NULL)",
    ])
    .await;
    s.there_and_back("old", json!({"table": "old", "action": "delete", "filter": "all_rows"})).await;
}

#[tokio::test]
async fn refuses_side_effects() {
    let mut s = setup(&[
        "CREATE TABLE a (id int PRIMARY KEY, code int UNIQUE, n int)",
        "CREATE TABLE b (id int PRIMARY KEY, a int, FOREIGN KEY (a) REFERENCES a (id) ON DELETE CASCADE)",
        "CREATE TABLE c (id int PRIMARY KEY, code int, FOREIGN KEY (code) REFERENCES a (code) ON UPDATE CASCADE)",
        "CREATE TABLE d (id int PRIMARY KEY, a int, FOREIGN KEY (a) REFERENCES a (id))",
        "CREATE TABLE logged (id int PRIMARY KEY, n int)",
        "CREATE TABLE log (n int)",
        "INSERT INTO a VALUES (1, 10, 0), (2, 20, 0), (3, 30, 0), (4, 40, 0)",
        "INSERT INTO b VALUES (1, 1)",
        "INSERT INTO c VALUES (1, 20)",
        "INSERT INTO d VALUES (1, 3)",
        "INSERT INTO logged VALUES (1, 1)",
        "CREATE TRIGGER t1 AFTER UPDATE ON logged FOR EACH ROW INSERT INTO log VALUES (NEW.n)",
    ])
    .await;
    let delete = |id: &str| json!({"table": "a", "action": "delete", "filter": {"keys": [[id]]}});
    let code =
        |id: &str| json!({"table": "a", "action": "update", "filter": {"keys": [[id]]}, "set": {"code": 99}});
    let n = json!({"table": "logged", "action": "update", "filter": "all_rows", "set": {"n": 2}});
    for c in [delete("1"), code("2"), n] {
        let e = s.db.preview(change(c)).await.unwrap_err();
        assert!(matches!(e, Error::SideEffects(_)), "{e:?}");
    }
    // A child that appears after the preview counts too.
    let preview = s.db.preview(change(delete("4"))).await.unwrap();
    s.run("INSERT INTO b VALUES (2, 4)").await;
    let e = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap_err();
    assert!(matches!(e, Error::SideEffects(_)), "{e:?}");
    let e = s.apply(delete("3")).await.unwrap_err();
    assert!(e.to_string().contains("foreign key"), "{e}");
    assert_eq!(s.dump("a").await.len(), 4);
    // The same columns are fine where nothing points to them.
    s.there_and_back("a", code("3")).await;
}

/// Without the right to see triggers, their work still shows in the counters.
#[tokio::test]
async fn notices_triggers_it_can_not_see() {
    let mut s = setup(&[
        "CREATE TABLE logged (id int PRIMARY KEY, n int)",
        "CREATE TABLE log (n int)",
        "INSERT INTO logged VALUES (1, 1), (2, 1)",
        "CREATE TRIGGER t1 AFTER UPDATE ON logged FOR EACH ROW INSERT INTO log VALUES (NEW.n)",
    ])
    .await;
    let name = format!("u{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    s.run(&format!("CREATE USER {name}@'%' IDENTIFIED BY 'p@ss/w?rd'")).await;
    s.run(&format!("GRANT SELECT, INSERT, UPDATE, DELETE ON logged TO {name}@'%'")).await;
    let url = s.url.replace("root@", &format!("{name}@"));
    let to = Connection { link: url.into(), password: Some("p@ss/w?rd".into()), place: Place::Local };
    let mut db = Database::open(&to).await.unwrap();
    assert_eq!(db.tables().await.unwrap().len(), 1);
    let c = json!({"table": "logged", "action": "update", "filter": "all_rows", "set": {"n": 2}});
    // MariaDB shows the trigger to this user, MySQL doesn't.
    let e = match db.preview(change(c)).await {
        Ok(preview) => db.apply(&s.journal, &preview, &Approved::All).await.unwrap_err(),
        Err(e) => e,
    };
    assert!(matches!(e, Error::SideEffects(_)), "{e:?}");
    assert!(s.dump("log").await.is_empty());
    s.run(&format!("DROP USER {name}@'%'")).await;
}

#[tokio::test]
async fn records_what_the_database_changes_by_itself() {
    let mut s = setup(&[
        "CREATE TABLE n (id int PRIMARY KEY, v int, twice int AS (v * 2) STORED,
                         at timestamp(6) DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6))",
        "INSERT INTO n (id, v, at) VALUES (1, 1, '2020-01-01'), (2, 2, '2020-01-01')",
    ])
    .await;
    let c = json!({"table": "n", "action": "update", "filter": "all_rows", "set": {"v": 5}});
    let entry = s.there_and_back("n", c).await;
    assert_eq!(entry.also_changed, ["at", "twice"]);
    s.there_and_back("n", json!({"table": "n", "action": "delete", "filter": "all_rows"})).await;
    let e = s.db.preview(change(
        json!({"table": "n", "action": "update", "filter": "all_rows", "set": {"twice": 5}}),
    ));
    assert!(matches!(e.await, Err(Error::Unsupported(..))));
}

#[tokio::test]
async fn refuses_what_it_cannot_undo() {
    let mut s = setup(&[
        "CREATE TABLE no_key (n int)",
        "CREATE TABLE mine (id int PRIMARY KEY) ENGINE=MyISAM",
        "CREATE TABLE plain (id varchar(9) PRIMARY KEY, n int)",
        "INSERT INTO plain VALUES ('a', 1)",
        "CREATE VIEW seen AS SELECT * FROM plain",
    ])
    .await;
    for table in ["no_key", "mine", "seen"] {
        let e = s.db.preview(change(json!({"table": table, "action": "delete", "filter": "all_rows"}))).await;
        assert!(matches!(e, Err(Error::Unsupported(..))), "{table}");
        assert!(s.db.browse(&look(json!({"table": table}))).await.unwrap().locked.is_some());
    }
    let e = s.db.preview(change(json!({"table": "plain", "action": "insert", "rows": [{"n": 1}]}))).await;
    assert!(matches!(e, Err(Error::BadChange(_))), "a key that isn't counted up has to be given");
    let e = s.apply(json!({"table": "plain", "action": "insert", "rows": [{"id": "a", "n": 77}]})).await;
    assert_eq!(e.unwrap_err().to_string(), "database error: a row with the same unique value already exists");
    assert!(matches!(s.db.browse(&look(json!({"table": "gone"}))).await, Err(Error::NotFound(_))));
    assert!(matches!(
        s.db.browse(&look(json!({"table": "user", "schema": "mysql"}))).await,
        Err(Error::NotFound(_))
    ));
}

#[tokio::test]
async fn values_and_names_cannot_become_commands() {
    let mut s = setup(&[
        "CREATE TABLE `odd``; DROP TABLE x; --` (`k``ey` varchar(50) PRIMARY KEY, `v\"'` text)",
        "INSERT INTO `odd``; DROP TABLE x; --` VALUES ('a'' OR 1=1 -- ', 'x'), ('b', 'y')",
    ])
    .await;
    let table = "odd`; DROP TABLE x; --";
    let c = json!({"table": table, "action": "update", "filter": {"keys": [["a' OR 1=1 -- "]]},
                   "set": {"v\"'": "'); DROP TABLE x; -- \\"}});
    let entry = s.there_and_back("`odd``; DROP TABLE x; --`", c).await;
    assert_eq!(entry.rows.len(), 1);
}

#[tokio::test]
async fn handles_many_rows_and_wide_keys() {
    let mut s = setup(&["CREATE TABLE many (a int, b varchar(20), v varchar(40), PRIMARY KEY (a, b))"]).await;
    let rows: Vec<String> = (0..10_000).map(|i| format!("({i}, 'k{}', 'old{i}')", i % 7)).collect();
    s.run(&format!("INSERT INTO many VALUES {}", rows.join(","))).await;
    let start = std::time::Instant::now();
    s.there_and_back(
        "many",
        json!({"table": "many", "action": "update", "filter": "all_rows", "set": {"v": "new"}}),
    )
    .await;
    s.there_and_back("many", json!({"table": "many", "action": "delete", "filter": "all_rows"})).await;
    let edits: Vec<_> =
        (0..1000).map(|i| json!({"key": [i.to_string(), format!("k{}", i % 7)], "set": {"v": i}})).collect();
    s.there_and_back("many", json!({"table": "many", "action": "edit", "rows": edits})).await;
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    s.run("INSERT INTO many VALUES (-1, 'x', 'x')").await;
    let c = change(json!({"table": "many", "action": "delete", "filter": "all_rows"}));
    assert!(matches!(s.db.preview(c).await, Err(Error::TooManyRows(_))));
}

#[tokio::test]
async fn split_tables_work() {
    let mut s = setup(&[
        "CREATE TABLE parts (id int PRIMARY KEY, n int) PARTITION BY HASH (id) PARTITIONS 4",
        "INSERT INTO parts VALUES (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)",
    ])
    .await;
    s.there_and_back(
        "parts",
        json!({"table": "parts", "action": "update", "filter": "all_rows", "set": {"n": 0}}),
    )
    .await;
    s.there_and_back("parts", json!({"table": "parts", "action": "delete", "filter": "all_rows"})).await;
}

#[tokio::test]
async fn lists_and_describes_tables() {
    let mut s = setup(&[
        "CREATE TABLE kinds (code varchar(9) PRIMARY KEY)",
        "CREATE TABLE things (id int PRIMARY KEY AUTO_INCREMENT, kind varchar(9) NOT NULL, size enum('s','m') DEFAULT 'm',
                              nothing int DEFAULT NULL, big int AS (nothing + 1),
                              FOREIGN KEY (kind) REFERENCES kinds (code))",
        "CREATE VIEW seen AS SELECT 1 AS one",
    ])
    .await;
    let tables = s.db.tables().await.unwrap();
    let names: Vec<_> = tables.iter().map(|t| (t.schema.as_deref(), t.name.as_str(), t.view)).collect();
    assert_eq!(names, [(None, "kinds", false), (None, "seen", true), (None, "things", false)]);
    let page = s.db.browse(&look(json!({"table": "things"}))).await.unwrap();
    assert_eq!(page.locked, None);
    let f = &page.fields;
    assert!(f[0].key && f[0].has_default && !f[0].can_be_empty && !f[0].text && f[0].ordered);
    assert!(f[1].text && !f[1].has_default && !f[1].can_be_empty && f[1].kind == "varchar(9)");
    let target = f[1].points_to.as_ref().unwrap();
    assert_eq!((target.schema.as_str(), target.table.as_str(), target.field.as_str()), ("", "kinds", "code"));
    assert_eq!((&f[2].choices[..], f[2].has_default), (&["s".to_owned(), "m".into()][..], true));
    assert!(!f[3].has_default && f[3].can_be_empty && f[4].generated);
}

#[tokio::test]
async fn sorts_filters_searches_and_pages() {
    let mut s = setup(&[
        "CREATE TABLE p (id int PRIMARY KEY, name varchar(50), price decimal(6,2), at datetime, raw blob, w double)",
        "INSERT INTO p VALUES (1, 'Red_Hat', 1.00, '2024-01-01', x'0aff', 0.5), (2, 'red%hat', 1.01, '2024-01-02 10:00', NULL, 2),
            (3, 'Blue', NULL, NULL, 'x', NULL), (4, NULL, 100.50, '2024-01-03', '', -1)",
    ])
    .await;
    let mut ids = async |v: Value| -> Vec<String> {
        let mut all = json!({"table": "p", "limit": 10});
        all.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
        let page = s.db.browse(&look(all.clone())).await.unwrap();
        let ids: Vec<_> = page.rows.iter().map(|r| r.key[0].clone()).collect();
        if all.get("offset").is_none() && all["limit"] == 10 {
            assert_eq!(s.db.count(&look(all)).await.unwrap().rows as usize, ids.len());
        }
        ids
    };
    let test = |field: &str, is: Value| json!({"conditions": [{"field": field, "is": is}]});
    assert_eq!(ids(json!({"sort": [{"field": "price", "down": true}]})).await, ["4", "2", "1", "3"]);
    assert_eq!(ids(json!({"limit": 2, "offset": 1})).await, ["2", "3"]);
    assert_eq!(ids(json!({"search": "D_h"})).await, ["1"]);
    assert_eq!(ids(json!({"search": "%"})).await, ["2"]);
    assert_eq!(ids(json!({"search": "0x0A"})).await, ["1"]);
    assert_eq!(ids(test("name", json!({"contains": "RED"}))).await, ["1", "2"]);
    assert_eq!(ids(test("name", json!({"not_equal": "Blue"}))).await, ["1", "2", "4"]);
    assert_eq!(ids(test("name", json!("empty"))).await, ["4"]);
    assert_eq!(ids(test("price", json!({"less": "1.005"}))).await, ["1"]);
    assert_eq!(ids(test("price", json!({"equal": 1.01}))).await, ["2"]);
    assert_eq!(ids(test("at", json!({"greater": "2024-01-02"}))).await, ["2", "4"]);
    assert_eq!(ids(test("raw", json!({"equal": "0x0aff"}))).await, ["1"]);
    assert_eq!(ids(test("w", json!({"greater_or_equal": "0.5"}))).await, ["1", "2"]);
    let two = json!([{"field": "id", "is": {"equal": 1}}, {"field": "id", "is": {"equal": "3"}}]);
    assert_eq!(ids(json!({"conditions": two, "any": true})).await, ["1", "3"]);
    assert_eq!(ids(json!({"conditions": two})).await, [""; 0]);
    assert_eq!(ids(json!({"keys": [["4"], ["1"]]})).await, ["1", "4"]);
}

#[tokio::test]
async fn long_values_are_cut_until_asked_for() {
    let mut s = setup(&[
        "CREATE TABLE l (id int PRIMARY KEY, t longtext, b longblob, j json)",
        "INSERT INTO l VALUES (1, REPEAT('ü', 1000), REPEAT(x'ab', 1000), CONCAT('\"', REPEAT('z', 1000), '\"'))",
    ])
    .await;
    let page = s.db.browse(&look(json!({"table": "l"}))).await.unwrap();
    for c in &page.rows[0].cells[1..] {
        assert_eq!((c.text.as_ref().unwrap().chars().count(), c.cut), (300, true));
    }
    let page = s.db.browse(&look(json!({"table": "l", "full": true}))).await.unwrap();
    let lengths: Vec<_> =
        page.rows[0].cells.iter().map(|c| c.text.as_ref().unwrap().chars().count()).collect();
    assert_eq!(lengths, [1, 1000, 2002, 1002]);
}

#[tokio::test]
async fn queries_only_read() {
    let mut s = setup(&CUSTOMERS).await;
    s.run("CREATE PROCEDURE wipe() DELETE FROM customers").await;
    s.run("SET GLOBAL log_bin_trust_function_creators = 1").await;
    s.run("CREATE FUNCTION sly() RETURNS int BEGIN DELETE FROM customers; RETURN 1; END").await;
    let start = s.dump("customers").await;
    let page = s.db.query(
        "SELECT id, id, name AS n, 1.50, NOW() IS NULL, NULL, x'ff' FROM customers ORDER BY 1;",
        false,
    );
    let page = page.await.unwrap();
    assert_eq!(page.rows.len(), 4);
    assert_eq!(
        texts(&page)[0],
        [Some("1"), Some("1"), Some("Ana"), Some("1.50"), Some("0"), None, Some("0xff")]
    );
    assert_eq!((page.fields[2].name.as_str(), page.more), ("n", false));
    for good in
        ["SHOW TABLES", "DESCRIBE customers", "EXPLAIN SELECT 1", "WITH x AS (SELECT 1 a) SELECT * FROM x"]
    {
        assert!(!s.db.query(good, false).await.unwrap().rows.is_empty(), "{good}");
    }
    for bad in [
        "DELETE FROM customers",
        "SELECT 1; DELETE FROM customers",
        "CALL wipe()",
        "SELECT sly()",
        "WITH x AS (SELECT 1) DELETE FROM customers",
        "EXPLAIN ANALYZE DELETE FROM customers",
        "TRUNCATE customers",
        "SELECT 1 INTO OUTFILE '/tmp/pairbase-test'",
        "SELECT /*!50000 sly() */",
        "SELECT GET_LOCK('a', 1)",
        "nonsense",
        "",
    ] {
        let done = s.db.query(bad, false).await;
        // MySQL answers the last kind with a plan or an error, but does nothing.
        assert!(done.is_err() || bad.starts_with("EXPLAIN"), "{bad}");
        assert_eq!(s.dump("customers").await, start, "{bad}");
    }
    assert!(!s.db.is_closed());
    assert_eq!(
        s.db.query("SELECT 1", false).await.unwrap().rows.len(),
        1,
        "errors don't break the connection"
    );
}

#[tokio::test]
async fn queries_are_cut_and_give_whole_values() {
    let mut s = setup(&["CREATE TABLE n (id int PRIMARY KEY, t text)"]).await;
    let rows: Vec<String> = (0..9_000).map(|i| format!("({i}, REPEAT('x', 900))")).collect();
    s.run(&format!("INSERT INTO n VALUES {}", rows.join(","))).await;
    // With and without a limit of its own, which is higher than ours.
    for sql in ["SELECT * FROM n ORDER BY id", "SELECT * FROM n ORDER BY id LIMIT 8000"] {
        let page = s.db.query(sql, false).await.unwrap();
        assert_eq!((page.rows.len(), page.more), (500, true));
        assert!(page.rows[499].cells[1].cut);
        let one = s.db.query_value(sql, 3, 1).await.unwrap().unwrap();
        assert_eq!(one.len(), 900);
    }
    assert_eq!(s.db.query("SELECT * FROM n", true).await.unwrap().rows.len(), 9_000);
    assert!(matches!(s.db.query_value("SELECT 1", 5, 0).await, Err(Error::NotFound(_))));
}

#[tokio::test]
async fn a_busy_connection_can_be_stopped() {
    let mut s = setup(&[]).await;
    let stopper = s.db.stopper().unwrap();
    let start = std::time::Instant::now();
    let sql = "SELECT COUNT(*) FROM information_schema.COLUMNS a, information_schema.COLUMNS b, information_schema.COLUMNS c";
    let (done, stopped) = tokio::join!(s.db.query(sql, false), async {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        stopper.stop().await
    });
    stopped.unwrap();
    assert!(matches!(done, Err(Error::Stopped)), "{done:?}");
    assert!(start.elapsed().as_secs() < 5);
    assert!(s.db.answers().await);
    assert_eq!(s.db.query("SELECT 1", false).await.unwrap().rows.len(), 1);
}

#[tokio::test]
async fn a_dropped_call_or_connection_is_noticed() {
    let mut s = setup(&CUSTOMERS).await;
    let slow = s.db.query("SELECT SLEEP(3)", false);
    assert!(tokio::time::timeout(std::time::Duration::from_millis(200), slow).await.is_err());
    assert!(s.db.is_closed());
    assert!(s.db.query("SELECT 1", false).await.is_err());

    s.db = Database::connect(&s.url).await.unwrap();
    assert!(!s.db.is_closed());
    let id =
        s.db.query("SELECT CONNECTION_ID()", false).await.unwrap().rows[0].cells[0].text.clone().unwrap();
    s.run(&format!("KILL {id}")).await;
    assert!(s.db.tables().await.is_err());
    assert!(s.db.is_closed());
}

#[tokio::test]
async fn a_change_is_dropped_if_its_undo_record_cannot_be_saved() {
    let mut s = setup(&CUSTOMERS).await;
    let start = s.dump("customers").await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    std::fs::remove_dir_all(s._dir.path().join("journal")).unwrap();
    assert!(matches!(s.db.apply(&s.journal, &preview, &Approved::All).await, Err(Error::Journal(_))));
    assert_eq!(s.dump("customers").await, start);
}

#[tokio::test]
async fn explains_failed_connections() {
    let s = setup(&[]).await;
    let open = async |link: String, password: Option<&str>| {
        let to = Connection { link: link.into(), password: password.map(Into::into), place: Place::Local };
        Database::open(&to).await.map(drop).unwrap_err()
    };
    let e = open(s.url.replace("root@", "nobody@"), Some("secret")).await;
    assert!(e.to_string().contains("denied") && !e.to_string().contains("secret"), "{e}");
    let server = s.url.rsplit_once('/').unwrap().0;
    assert!(open(format!("{server}/missing"), None).await.to_string().contains("nknown database"));
    assert!(matches!(open(server.into(), None).await, Error::NoDatabaseName));
    assert!(matches!(open("mysql://root@127.0.0.1:1/x".into(), None).await, Error::Unreachable(..)));
    assert!(matches!(open("mysql://root@db.example/x".into(), None).await, Error::NotLocal(_)));
    assert!(matches!(open(format!("{}?ssl-mode=REQUIRED", s.url), None).await, Error::BadLink(_)));
}

#[tokio::test]
async fn lists_databases_and_opens_one_without_a_name() {
    let mut s = setup(&["CREATE TABLE a (id int PRIMARY KEY)"]).await;
    let (server, mine) = s.url.rsplit_once('/').unwrap();
    let all = s.db.databases().await.unwrap();
    assert!(all.contains(&mine.to_owned()) && !all.contains(&"mysql".into()), "{all:?}");
    let to = Connection { link: server.into(), password: None, place: Place::Local };
    let (mut db, link) = Database::open_any(&to).await.unwrap();
    assert!(!link.ends_with("/information_schema"), "{link}");
    db.tables().await.unwrap();
}

/// Dumps to a file and returns what was written.
async fn dumped(db: &mut Database, table: Option<(Option<&str>, &str)>) -> (Dumped, String) {
    let file = tempfile::NamedTempFile::new().unwrap();
    let done = db.dump(table, Box::new(file.reopen().unwrap())).await.unwrap();
    (done, std::fs::read_to_string(file.path()).unwrap())
}

#[tokio::test]
async fn a_dump_makes_the_same_database_again() {
    let mut s = setup(&[
        "CREATE TABLE `b``ase` (id INT PRIMARY KEY)",
        "CREATE TABLE a (id INT AUTO_INCREMENT PRIMARY KEY, t TEXT, v VARCHAR(20) CHARACTER SET latin1, b BLOB,
            bits BIT(12), f FLOAT, d DOUBLE, n DECIMAL(30,10), j JSON, at TIMESTAMP(6) NULL, day DATE, yes BOOL,
            e ENUM('x','it''s'), p POINT, twice INT AS (made * 2) STORED, who INT, made INT DEFAULT 4,
            FOREIGN KEY (who) REFERENCES `b``ase` (id), KEY by_v (v))",
        "INSERT INTO `b``ase` VALUES (0), (1)",
        r#"INSERT INTO a (t, v, b, bits, f, d, n, j, at, day, yes, e, p, who) VALUES
            ('O''Neil \\ \n; 😀 "q"', 'é', x'00ff27', b'100000000001', 16777217.3, 0.1, 12345678901234567890.0123456789,
             '{"a": "\\"\\\\"}', '2024-01-02 03:04:05.678901', '2024-02-29', TRUE, 'it''s', POINT(1.5, 2), 0),
            (NULL, '', '', NULL, 0.1, 1e300, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)"#,
    ])
    .await;
    // The view that others need sorts last.
    s.run("CREATE OR REPLACE VIEW z_second AS SELECT id FROM a").await;
    s.run("CREATE OR REPLACE VIEW a_first AS SELECT id FROM z_second").await;
    s.run("INSERT INTO a (t) SELECT CONCAT('p', a.id, b.id) FROM a, `b``ase` b").await;
    let (done, sql) = dumped(&mut s.db, None).await;
    assert_eq!((done.tables, done.rows), (2, 8), "{done:?}");
    assert!(!sql.contains("DEFINER="));
    let mut copy = setup(&[&sql]).await;
    for table in ["a", "`b``ase`", "a_first", "z_second"] {
        assert_eq!(s.dump(table).await, copy.dump(table).await, "{table}");
    }
    let again = dumped(&mut copy.db, None).await.1;
    assert_eq!(sql, again);
    let (done, _) = dumped(&mut s.db, Some((None, "b`ase"))).await;
    assert_eq!((done.tables, done.rows), (1, 2));

    let about = s.db.about(Some((None, "a"))).await.unwrap();
    assert!(about.sql.unwrap().starts_with("CREATE TABLE `a`"));
    assert!(about.facts.contains(&("Engine".into(), "InnoDB".into())));
    assert!(s.db.about(Some((None, "a_first"))).await.unwrap().sql.unwrap().contains("VIEW"));
    assert_eq!(s.db.about(None).await.unwrap().facts[0].0, "Server");
}

#[tokio::test]
async fn tells_how_a_table_is_built() {
    let mut s = setup(&[
        "CREATE TABLE pair (a int, b int, PRIMARY KEY (b, a))",
        "CREATE TABLE node (id int AUTO_INCREMENT PRIMARY KEY, up int, a int, b int,
            name varchar(20) NOT NULL DEFAULT '' COMMENT 'What it''s called', n int DEFAULT 5,
            twice int GENERATED ALWAYS AS (n * 2) STORED, UNIQUE KEY one_name (name, a),
            FOREIGN KEY (up) REFERENCES node (id), FOREIGN KEY (b, a) REFERENCES pair (b, a))",
        "CREATE VIEW seen AS SELECT id FROM node",
    ])
    .await;
    let node = s.db.about(Some((None, "node"))).await.unwrap();
    let names = |l: &[&str]| l.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
    let column = |name: &str| node.columns.iter().find(|c| c.name == name).unwrap();
    assert!(column("id").key && column("id").counts && !column("id").can_be_empty);
    assert_eq!(column("name").default.as_deref(), Some("''"));
    assert_eq!(column("name").comment.as_deref(), Some("What it's called"));
    assert_eq!((column("n").default.as_deref(), &column("up").default), (Some("5"), &None));
    assert!(column("twice").computed.as_ref().is_some_and(|c| c.contains('2')));
    assert!(node.indexes[0].primary);
    let by_name = node.indexes.iter().find(|i| i.name == "one_name").unwrap();
    assert_eq!((by_name.columns.clone(), by_name.unique), (names(&["name", "a"]), true));
    let links: Vec<_> = node
        .links
        .iter()
        .map(|l| (l.incoming, &*l.schema, &*l.table, l.columns.clone(), l.theirs.clone()))
        .collect();
    assert_eq!(
        links,
        [
            (false, "", "node", names(&["up"]), names(&["id"])),
            (false, "", "pair", names(&["b", "a"]), names(&["b", "a"])),
            (true, "", "node", names(&["id"]), names(&["up"])),
        ]
    );
    let seen = s.db.about(Some((None, "seen"))).await.unwrap();
    assert!(seen.columns.len() == 1 && seen.indexes.is_empty() && seen.links.is_empty());

    let map = s.db.map().await.unwrap();
    let (tables, mut links) = drawn(&map);
    links.sort();
    assert_eq!(tables, ["node id*,up,a,b,name,n,twice", "pair a*,b*", "seen id"]);
    assert_eq!(links, ["node.b,a pair.b,a", "node.up node.id"]);
    assert!(map.tables[2].view);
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
    let mut s = setup(&[
        "CREATE TABLE people (id int unsigned NOT NULL AUTO_INCREMENT PRIMARY KEY,
            name varchar(20) CHARACTER SET latin1 COLLATE latin1_bin NOT NULL DEFAULT 'a, b' COMMENT 'it''s (one',
            at timestamp NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, n int, gone int)",
        "INSERT INTO people (name, n, gone) VALUES ('Ann', 5, 1), ('Bo', NULL, 2)",
        "CREATE VIEW seen AS SELECT id FROM people",
    ])
    .await;
    let made =
        async |s: &mut Setup| s.db.about(Some((None, "people"))).await.unwrap().sql.unwrap().to_lowercase();
    s.build("people", json!({"do": "add_column", "name": "we`ird", "kind": "decimal(10, 2)", "required": true, "default": "0"})).await.unwrap();
    s.build("people", json!({"do": "drop_column", "column": "we`ird"})).await.unwrap();
    s.build("people", json!({"do": "drop_column", "column": "gone"})).await.unwrap();

    // Everything that wasn't asked for stays.
    s.build(
        "people",
        json!({"do": "change_column", "column": "name", "name": "title", "kind": "varchar(50)"}),
    )
    .await
    .unwrap();
    s.build("people", json!({"do": "change_column", "column": "id", "kind": "bigint unsigned"}))
        .await
        .unwrap();
    s.build("people", json!({"do": "change_column", "column": "at", "name": "seen_at"})).await.unwrap();
    let now = made(&mut s).await;
    for kept in [
        "varchar(50) character set latin1 collate latin1_bin not null default 'a, b' comment 'it''s (one'",
        "auto_increment",
        "on update current_timestamp",
    ] {
        assert!(now.contains(kept), "{kept} is not in {now}");
    }
    // Defaults are told as SQL, so that they can be given back the same way.
    let about = s.db.about(Some((None, "people"))).await.unwrap();
    let default = |name: &str| about.columns.iter().find(|c| c.name == name).unwrap().default.clone();
    assert_eq!(default("title").as_deref(), Some("'a, b'"));
    assert!(default("seen_at").unwrap().to_uppercase().starts_with("CURRENT_TIMESTAMP"));
    // One row is empty, and another value is too long. Nothing is cut short.
    assert!(
        s.build("people", json!({"do": "change_column", "column": "n", "required": true})).await.is_err()
    );
    assert!(
        s.build("people", json!({"do": "change_column", "column": "title", "kind": "varchar(1)"}))
            .await
            .is_err()
    );
    s.run("UPDATE people SET n = 0 WHERE n IS NULL").await;
    s.build("people", json!({"do": "change_column", "column": "n", "required": true, "default": "3"}))
        .await
        .unwrap();
    s.build("people", json!({"do": "change_column", "column": "n", "required": false, "default": ""}))
        .await
        .unwrap();
    let about = s.db.about(Some((None, "people"))).await.unwrap();
    let n = about.columns.iter().find(|c| c.name == "n").unwrap();
    assert!(n.can_be_empty && n.default.is_none());

    s.build("people", json!({"do": "add_index", "name": "by_n", "columns": ["n", "id"], "unique": true}))
        .await
        .unwrap();
    assert!(s.build("people", json!({"do": "drop_index", "name": "PRIMARY"})).await.is_err());
    s.build("people", json!({"do": "drop_index", "name": "by_n"})).await.unwrap();
    let drop = alter(json!({"do": "drop_column", "column": "n"}));
    let other = vec!["DROP TABLE people".to_owned()];
    assert!(s.db.alter((None, "people"), &drop, Some(&other)).await.is_err());
    assert!(s.db.alter((None, "seen"), &drop, None).await.is_err());
    s.build("people", json!({"do": "rename_table", "to": "persons"})).await.unwrap();
    assert_eq!(s.dump("persons").await.len(), 2);
}

#[tokio::test]
async fn makes_tables_and_links() {
    let mut s = setup(&[]).await;
    let id = json!({"name": "id", "kind": "bigint unsigned", "key": true, "counts": true});
    let make = async |s: &mut Setup, table: &str, columns: Value| {
        let (at, change) = ((None, table), alter(json!({"do": "create_table", "columns": columns})));
        let sql = s.db.alter(at, &change, None).await?;
        assert!(s.db.about(Some(at)).await.is_err(), "looking made nothing");
        assert!(s.db.alter(at, &change, Some(&["DROP TABLE x".to_owned()])).await.is_err());
        s.db.alter(at, &change, Some(&sql)).await?;
        Ok::<_, Error>(sql.join("; "))
    };
    let people = json!([id, {"name": "na`me", "kind": "varchar(20)", "required": true, "default": "'new'"}]);
    make(&mut s, "people", people.clone()).await.unwrap();
    let to = json!({"table": "people", "columns": ["id"]});
    let orders = json!([id, {"name": "who", "kind": "bigint unsigned", "to": to}, {"name": "helper", "kind": "bigint unsigned"}]);
    let sql = make(&mut s, "orders", orders).await.unwrap();
    assert!(sql.contains("FOREIGN KEY (`who`) REFERENCES"), "{sql}");

    let about = s.db.about(Some((None, "people"))).await.unwrap();
    assert!(about.columns[0].key && about.columns[0].counts && !about.columns[1].can_be_empty);
    assert_eq!(s.db.about(Some((None, "orders"))).await.unwrap().links.len(), 1);
    // The name is taken, or the change makes no sense.
    assert!(make(&mut s, "people", people).await.unwrap_err().to_string().contains("already"));
    for bad in [
        json!([]),
        json!([{"name": "", "kind": "int"}]),
        json!([{"name": "a", "kind": "int, b int"}]),
        json!([{"name": "a", "kind": "bigint unsigned", "counts": true}]),
        json!([{"name": "a", "kind": "int", "to": {"table": "people", "columns": []}}]),
    ] {
        assert!(make(&mut s, "bad", bad.clone()).await.is_err(), "{bad}");
    }

    let helped = json!({"table": "people", "columns": ["id"], "on_delete": "empty"});
    let sql =
        s.build("orders", json!({"do": "add_link", "columns": ["helper"], "to": helped})).await.unwrap();
    assert!(sql.ends_with("ON DELETE SET NULL"), "{sql}");
    s.build("orders", json!({"do": "add_column", "name": "third", "kind": "bigint unsigned", "to": to}))
        .await
        .unwrap();
    // The types have to fit, and two sides need the same number of columns.
    assert!(s.build("people", json!({"do": "add_link", "columns": ["na`me"], "to": to})).await.is_err());
    assert!(s.build("orders", json!({"do": "add_link", "columns": ["id", "who"], "to": to})).await.is_err());
    let links = s.db.map().await.unwrap().links;
    assert_eq!(links.len(), 3);

    let links = s.db.about(Some((None, "orders"))).await.unwrap().links;
    let third = links.iter().find(|l| l.columns == ["third"]).unwrap().name.clone().unwrap();
    s.build("orders", json!({"do": "drop_link", "name": third})).await.unwrap();
    let about = s.db.about(Some((None, "orders"))).await.unwrap();
    assert!(about.links.len() == 2 && about.columns.iter().any(|c| c.name == "third"));

    // The database numbers the rows and watches the links.
    s.db.execute_change("INSERT INTO people () VALUES ()").await.unwrap();
    s.db.execute_change("INSERT INTO orders (who) VALUES (1)").await.unwrap();
    assert!(s.db.execute_change("INSERT INTO orders (who) VALUES (9)").await.is_err());
    assert!(s.db.execute_change("DELETE FROM people").await.is_err());
}

fn steps(v: Value) -> Vec<Step> {
    serde_json::from_value(v).unwrap()
}

#[tokio::test]
async fn applies_a_whole_design() {
    let mut s = setup(&[
        "CREATE TABLE people (id bigint PRIMARY KEY, name varchar(20), old int)",
        "INSERT INTO people VALUES (1, 'Ann', 5)",
    ])
    .await;
    let all = steps(json!([
        {"table": "people", "change": {"do": "drop_column", "column": "old"}},
        {"table": "people", "change": {"do": "change_column", "column": "name", "name": "title"}},
        {"table": "pets", "change": {"do": "create_table", "columns": [
            {"name": "id", "kind": "bigint", "key": true, "counts": true},
            {"name": "owner", "kind": "bigint"}]}},
        {"table": "pets", "change": {"do": "add_link", "columns": ["owner"], "to": {"table": "people", "columns": ["id"]}}},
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
    assert_eq!((map.links[0].from, map.links[0].to, map.links[0].name.is_some()), (1, 0, true));
    assert_eq!(s.dump("persons").await.len(), 1);
}

#[tokio::test]
async fn tells_how_far_a_design_got() {
    let mut s = setup(&[
        "CREATE TABLE people (id bigint PRIMARY KEY, name varchar(20), old int)",
        "INSERT INTO people VALUES (1, 'Ann', 5)",
    ])
    .await;
    let all = steps(json!([
        {"table": "pets", "change": {"do": "create_table", "columns": [{"name": "id", "kind": "int"}]}},
        {"table": "people", "change": {"do": "add_index", "name": "no", "columns": ["missing"]}},
        {"table": "people", "change": {"do": "drop_column", "column": "old"}}
    ]));
    let plan = s.db.alter_all(&all, None).await.unwrap();
    let built = s.db.alter_all(&all, Some(&plan.sql)).await.unwrap();
    assert!(built.done == 1 && built.why.unwrap().contains("missing"));
    // What came before stays, and nothing after it ran.
    let map = s.db.map().await.unwrap();
    assert!(map.tables.len() == 2 && map.tables[0].columns.len() == 3);
    // Nothing ran at all, so this is an ordinary error.
    let plan = s.db.alter_all(&all[1..], None).await.unwrap();
    assert!(s.db.alter_all(&all[1..], Some(&plan.sql)).await.is_err());
}

#[tokio::test]
async fn desktop_changes_execute_once() {
    let mut s = setup(&[]).await;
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
