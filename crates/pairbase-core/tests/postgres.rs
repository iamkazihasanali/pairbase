//! Run with `scripts/test.sh`, which starts a throwaway PostgreSQL.

use pairbase_core::*;
use serde_json::{Value, json};
use tokio_postgres::{Client, NoTls};

struct Setup {
    db: Database,
    /// A second, ordinary connection: the outside world.
    sql: Client,
    journal: Journal,
    _dir: tempfile::TempDir,
}

/// Each test gets its own database, so tests can run side by side.
async fn setup(schema: &str) -> Setup {
    let server = std::env::var("PAIRBASE_TEST_POSTGRES").expect("run these tests with scripts/test.sh");
    let name = format!("t{}", uuid::Uuid::new_v4().simple());
    let admin = connect(&format!("{server}/postgres")).await;
    admin.batch_execute(&format!("CREATE DATABASE {name}")).await.unwrap();
    let url = format!("{server}/{name}");
    let sql = connect(&url).await;
    sql.batch_execute(schema).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    Setup {
        db: Database::connect(&url).await.unwrap(),
        sql,
        journal: Journal::open(dir.path().join("journal")).unwrap(),
        _dir: dir,
    }
}

async fn connect(url: &str) -> Client {
    let (client, connection) = tokio_postgres::connect(url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client
}

fn change(v: Value) -> Change {
    serde_json::from_value(v).unwrap()
}

impl Setup {
    /// Everything in a table, as one string. `ctid` is left out on purpose.
    async fn dump(&self, table: &str) -> String {
        self.sql
            .query_one(
                &format!("SELECT coalesce(string_agg(t::text, E'\\n' ORDER BY t::text), '') FROM {table} t"),
                &[],
            )
            .await
            .unwrap()
            .get(0)
    }
    async fn apply(&mut self, c: Value) -> Result<Entry> {
        let preview = self.db.preview(change(c)).await?;
        self.db.apply(&self.journal, &preview, &Approved::All).await
    }
}

const CUSTOMERS: &str = "
    CREATE TABLE customers (id serial PRIMARY KEY, name text NOT NULL, country text, visits int DEFAULT 0);
    INSERT INTO customers (name, country) VALUES ('Ana', 'uk'), ('Ben', 'UK'), ('Cy', NULL), ('Di', 'uk');";

fn fix_country() -> Value {
    json!({"table": "customers", "action": "update",
           "filter": {"where": [{"field": "country", "is": {"equal": "uk"}}]}, "set": {"country": "UK"}})
}

#[tokio::test]
async fn lists_databases_and_opens_one_without_a_name() {
    let mut s = setup("").await;
    let server = std::env::var("PAIRBASE_TEST_POSTGRES").unwrap();
    let mine = s.db.source().rsplit('/').next().unwrap().to_owned();
    let all = s.db.databases().await.unwrap();
    assert!(all.contains(&mine) && all.contains(&"postgres".into()), "{all:?}");
    assert!(!all.iter().any(|n| n.starts_with("template")), "{all:?}");
    let to = |link: String| Connection { link: link.into(), password: None, place: Place::Local };
    let (mut db, link) = Database::open_any(&to(server.clone())).await.unwrap();
    assert!(link.starts_with(&format!("{server}/")) && !link.ends_with("/postgres"), "{link}");
    db.tables().await.unwrap();
    let (_, link) = Database::open_any(&to(format!("{server}/{mine}"))).await.unwrap();
    assert!(link.ends_with(&mine), "a name in the link counts");
}

#[tokio::test]
async fn update_preview_apply_undo() {
    let mut s = setup(CUSTOMERS).await;
    let start = s.dump("customers").await;

    let preview = s.db.preview(change(fix_country())).await.unwrap();
    assert_eq!(preview.rows().len(), 2);
    assert_eq!(s.dump("customers").await, start, "a preview must not write");

    let entry = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    assert_eq!(entry.state, State::Applied);
    assert_ne!(s.dump("customers").await, start);

    let undone = s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(undone.state, State::Undone);
    assert_eq!(s.dump("customers").await, start);
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::AlreadyUndone)));
}

#[tokio::test]
async fn only_approved_rows_change() {
    let mut s = setup(CUSTOMERS).await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    // A row that starts matching after the preview was never approved either.
    s.sql.batch_execute("INSERT INTO customers (name, country) VALUES ('Eve', 'uk')").await.unwrap();
    s.db.apply(&s.journal, &preview, &Approved::Only(vec![1])).await.unwrap();
    let left: i64 =
        s.sql.query_one("SELECT count(*) FROM customers WHERE country = 'uk'", &[]).await.unwrap().get(0);
    assert_eq!(left, 2);
    assert!(matches!(
        s.db.apply(&s.journal, &preview, &Approved::Only(vec![9])).await,
        Err(Error::NotInPreview)
    ));
}

#[tokio::test]
async fn refuses_when_a_row_changed_after_the_preview() {
    let mut s = setup(CUSTOMERS).await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    s.sql.batch_execute("UPDATE customers SET visits = 7 WHERE id = 4").await.unwrap();
    let start = s.dump("customers").await;
    match s.db.apply(&s.journal, &preview, &Approved::All).await {
        Err(Error::Conflict(keys)) => assert_eq!(keys, [["4"]]),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.dump("customers").await, start);
    assert!(s.journal.list().unwrap().0.is_empty());
}

#[tokio::test]
async fn undo_never_overwrites_later_work() {
    let mut s = setup(CUSTOMERS).await;
    let entry = s.apply(fix_country()).await.unwrap();
    s.sql.batch_execute("UPDATE customers SET country = 'GB' WHERE id = 1").await.unwrap();
    let start = s.dump("customers").await;
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::Conflict(_))));
    assert_eq!(s.dump("customers").await, start);
    assert_eq!(s.journal.get(entry.id).unwrap().state, State::Applied);
}

#[tokio::test]
async fn delete_and_undo_restores_every_type_exactly() {
    let mut s = setup(
        r#"CREATE TYPE mood AS ENUM ('ok', 'so so');
        CREATE TYPE pair AS (a int, b text);
        CREATE DOMAIN short AS varchar(5);
        CREATE TABLE "Odd ""Table" (
            id bigint GENERATED ALWAYS AS IDENTITY, part uuid DEFAULT gen_random_uuid(),
            n numeric(20,5), f float8, r real, b bytea, j json, jb jsonb, ts timestamptz, d date, iv interval,
            tags text[], m mood, p pair, s short, c char(6), bits bit(4), ip inet, rng int4range, x xml,
            "strange ""col" text, twice bigint GENERATED ALWAYS AS (id * 2) STORED,
            PRIMARY KEY (id, part));
        INSERT INTO "Odd ""Table" (n, f, r, b, j, jb, ts, d, iv, tags, m, p, s, c, bits, ip, rng, x, "strange ""col") VALUES
            (12345.67891, 0.1::float8 + 0.2, 1e-30, '\x00ff27', '{"b":1,  "a":1, "a":2}', '{"k":[1,null]}',
             '2026-03-29 01:30:00.123456+00', 'infinity', '1 mon -2 days 03:00:00.5', '{"a,b",NULL,"q\"x",""}',
             'so so', '(1,"x,y")', 'héllo', 'ab', '1010', '10.0.0.1/8', '[1,5)', '<a> b </a>', E'line\n\ttab \\ ''q'' 🐘'),
            ('NaN', '-infinity', '-0', '', 'null', 'null', '-infinity', '0044-03-15 BC', '0', '{}',
             'ok', '(,)', '', '', '0000', '::1', 'empty', NULL, ''),
            (NULL, 'NaN', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)"#,
    )
    .await;
    let table = r#""Odd ""Table""#;
    let start = s.dump(table).await;
    let entry =
        s.apply(json!({"table": "Odd \"Table", "action": "delete", "filter": "all_rows"})).await.unwrap();
    assert_eq!(s.dump(table).await, "");
    let undone = s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump(table).await, start);
    assert!(undone.also_changed.is_empty());
}

#[tokio::test]
async fn insert_and_undo() {
    let mut s = setup(CUSTOMERS).await;
    let start = s.dump("customers").await;
    let entry = s
        .apply(json!({"table": "customers", "action": "insert",
                      "rows": [{"name": "Flo"}, {"name": "Gus", "visits": 3, "country": null}]}))
        .await
        .unwrap();
    assert_eq!(entry.rows[0].key, ["5"]);
    assert!(s.dump("customers").await.contains("(5,Flo,,0)"), "defaults are filled in");
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump("customers").await, start);
}

const ORDERS: &str = "
    CREATE TABLE customers (id int PRIMARY KEY, name text);
    CREATE TABLE orders (id int PRIMARY KEY, customer int REFERENCES customers ON DELETE CASCADE);
    INSERT INTO customers VALUES (1, 'Ana'), (2, 'Ben'); INSERT INTO orders VALUES (10, 1);";

#[tokio::test]
async fn refuses_a_delete_that_cascades() {
    let mut s = setup(ORDERS).await;
    let delete = |id: i32| {
        json!({"table": "customers", "action": "delete",
               "filter": {"where": [{"field": "id", "is": {"equal": id}}]}})
    };
    match s.apply(delete(1)).await {
        Err(Error::SideEffects(what)) => assert_eq!(what, "public.orders"),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.dump("orders").await, "(10,1)");
    assert_eq!(s.dump("customers").await, "(1,Ana)\n(2,Ben)");
    s.apply(delete(2)).await.expect("a customer without orders is fine, even straight afterwards");
}

#[tokio::test]
async fn refuses_triggers_that_write_elsewhere_even_deferred_ones() {
    for kind in ["TRIGGER log AFTER UPDATE", "CONSTRAINT TRIGGER log AFTER UPDATE"] {
        let deferred = if kind.starts_with("CON") { "DEFERRABLE INITIALLY DEFERRED" } else { "" };
        let on = kind.replace("UPDATE", "UPDATE ON customers");
        let mut s = setup(&format!(
            "{CUSTOMERS} CREATE TABLE log (what text);
             CREATE FUNCTION log() RETURNS trigger LANGUAGE plpgsql AS
             $$BEGIN INSERT INTO public.log VALUES (OLD.name); RETURN NEW; END$$;
             CREATE {on} {deferred} FOR EACH ROW EXECUTE FUNCTION log();"
        ))
        .await;
        let start = s.dump("customers").await;
        assert!(matches!(s.apply(fix_country()).await, Err(Error::SideEffects(t)) if t == "public.log"));
        assert_eq!(s.dump("customers").await, start);
        assert_eq!(s.dump("log").await, "");
    }
}

#[tokio::test]
async fn refuses_a_trigger_that_touches_other_rows_of_the_same_table() {
    let mut s = setup(&format!(
        "{CUSTOMERS} CREATE FUNCTION bump() RETURNS trigger LANGUAGE plpgsql AS
         $$BEGIN IF pg_trigger_depth() = 1 THEN UPDATE customers SET visits = visits + 1 WHERE id = 3; END IF;
         RETURN NULL; END$$;
         CREATE TRIGGER bump AFTER UPDATE ON customers FOR EACH ROW EXECUTE FUNCTION bump();"
    ))
    .await;
    let start = s.dump("customers").await;
    assert!(matches!(s.apply(fix_country()).await, Err(Error::SideEffects(_))));
    assert_eq!(s.dump("customers").await, start);
}

#[tokio::test]
async fn reports_columns_kept_by_a_trigger() {
    let mut s = setup(&format!(
        "{CUSTOMERS} ALTER TABLE customers ADD touched timestamptz DEFAULT '2020-01-01';
         CREATE FUNCTION touch() RETURNS trigger LANGUAGE plpgsql AS
         $$BEGIN NEW.touched = clock_timestamp(); RETURN NEW; END$$;
         CREATE TRIGGER touch BEFORE UPDATE ON customers FOR EACH ROW EXECUTE FUNCTION touch();"
    ))
    .await;
    let entry = s.apply(fix_country()).await.unwrap();
    assert_eq!(entry.also_changed, ["touched"]);
    let undone = s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(undone.also_changed, ["touched"], "says honestly what did not go back");
    assert!(s.dump("customers").await.contains("(1,Ana,uk,"));
}

#[tokio::test]
async fn refuses_when_a_trigger_alters_the_approved_value() {
    let mut s = setup(&format!(
        "{CUSTOMERS} CREATE FUNCTION low() RETURNS trigger LANGUAGE plpgsql AS
         $$BEGIN NEW.country = NEW.country || '!'; RETURN NEW; END$$;
         CREATE TRIGGER low BEFORE UPDATE ON customers FOR EACH ROW EXECUTE FUNCTION low();"
    ))
    .await;
    let start = s.dump("customers").await;
    assert!(matches!(s.apply(fix_country()).await, Err(Error::ResultDiffers)));
    assert_eq!(s.dump("customers").await, start);
}

#[tokio::test]
async fn undo_of_a_delete_fails_cleanly_if_the_key_is_taken() {
    let mut s = setup(CUSTOMERS).await;
    let entry = s
        .apply(json!({"table": "customers", "action": "delete",
                      "filter": {"where": [{"field": "name", "is": {"equal": "Ana"}}]}}))
        .await
        .unwrap();
    s.sql.batch_execute("INSERT INTO customers VALUES (1, 'New Ana')").await.unwrap();
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::Conflict(_))));
    s.sql.batch_execute("DELETE FROM customers WHERE id = 1").await.unwrap();
    s.db.undo(&s.journal, entry.id).await.expect("works once the way is clear");
}

#[tokio::test]
async fn preview_shows_rounding_and_the_database_refuses_long_text() {
    let mut s = setup(
        "CREATE TABLE p (id int PRIMARY KEY, price numeric(8,2), code varchar(3));
                       INSERT INTO p VALUES (1, 5, 'abc')",
    )
    .await;
    let set =
        |k: &str, v: Value| json!({"table": "p", "action": "update", "filter": "all_rows", "set": {k: v}});
    let preview = s.db.preview(change(set("price", json!(9.999)))).await.unwrap();
    match preview.rows()[0].after.as_ref().unwrap() {
        Image::Row(row) => assert_eq!(row["price"].as_deref(), Some("10.00")),
        other => panic!("{other:?}"),
    }
    s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    assert!(matches!(s.apply(set("code", json!("abcdef"))).await, Err(Error::Database(_))));
}

#[tokio::test]
async fn values_and_names_cannot_become_commands() {
    let mut s = setup(CUSTOMERS).await;
    let evil = "x'; DROP TABLE customers; --";
    s.apply(json!({"table": "customers", "action": "update",
                   "filter": {"where": [{"field": "id", "is": {"equal": 1}}]}, "set": {"name": evil}}))
        .await
        .unwrap();
    assert!(s.dump("customers").await.contains(evil));
    for bad in [
        json!({"table": "customers; DROP TABLE customers", "action": "delete", "filter": "all_rows"}),
        json!({"table": "customers", "action": "update", "filter": "all_rows", "set": {"name\" = '', \"country": "x"}}),
    ] {
        assert!(matches!(s.apply(bad).await, Err(Error::NotFound(_))));
    }
}

#[tokio::test]
async fn refuses_what_it_cannot_undo() {
    let mut s = setup(
        "CREATE TABLE nokey (a int); INSERT INTO nokey VALUES (1);
         CREATE TABLE base (id int PRIMARY KEY); CREATE VIEW v AS SELECT * FROM base;
         CREATE TABLE split (id int PRIMARY KEY) PARTITION BY RANGE (id);
         CREATE TABLE secret (id int PRIMARY KEY); ALTER TABLE secret ENABLE ROW LEVEL SECURITY;",
    )
    .await;
    for table in ["nokey", "v", "split", "secret"] {
        let r = s.apply(json!({"table": table, "action": "delete", "filter": "all_rows"})).await;
        assert!(matches!(r, Err(Error::Unsupported(..))), "{table}: {r:?}");
    }
    let r = s.apply(json!({"table": "base", "action": "delete", "filter": {"where": []}})).await;
    assert!(matches!(r, Err(Error::NoFilter)));
    let r =
        s.apply(json!({"table": "base", "action": "update", "filter": "all_rows", "set": {"id": 2}})).await;
    assert!(matches!(r, Err(Error::Unsupported(..))));
}

#[tokio::test]
async fn handles_many_rows() {
    let mut s = setup("CREATE TABLE big (id int PRIMARY KEY, v int); INSERT INTO big SELECT g, 0 FROM generate_series(1, 10000) g").await;
    let start = s.dump("big").await;
    let set = json!({"table": "big", "action": "update", "filter": "all_rows", "set": {"v": 1}});
    let entry = s.apply(set.clone()).await.unwrap();
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump("big").await, start);
    s.sql.batch_execute("INSERT INTO big VALUES (0, 0)").await.unwrap();
    assert!(matches!(s.apply(set).await, Err(Error::TooManyRows(_))));
}

#[tokio::test]
async fn undo_needs_the_same_database_and_survives_a_restart() {
    let mut s = setup(CUSTOMERS).await;
    let mut other = setup(CUSTOMERS).await;
    let start = s.dump("customers").await;
    let entry = s.apply(fix_country()).await.unwrap();
    assert!(matches!(other.db.undo(&s.journal, entry.id).await, Err(Error::WrongDatabase)));
    // A new journal and connection stand in for closing and reopening the app.
    let journal = Journal::open(s._dir.path().join("journal")).unwrap();
    let server = std::env::var("PAIRBASE_TEST_POSTGRES").unwrap();
    let name = s.db.source().rsplit('/').next().unwrap().to_owned();
    let mut db = Database::connect(&format!("{server}/{name}")).await.unwrap();
    db.undo(&journal, entry.id).await.unwrap();
    assert_eq!(s.dump("customers").await, start);
}

#[tokio::test]
async fn a_change_is_dropped_if_its_undo_record_cannot_be_saved() {
    let mut s = setup(CUSTOMERS).await;
    let start = s.dump("customers").await;
    let preview = s.db.preview(change(fix_country())).await.unwrap();
    std::fs::remove_dir_all(s._dir.path().join("journal")).unwrap();
    assert!(matches!(s.db.apply(&s.journal, &preview, &Approved::All).await, Err(Error::Journal(_))));
    assert_eq!(s.dump("customers").await, start);
}

#[cfg(unix)]
#[tokio::test]
async fn undo_records_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let mut s = setup(CUSTOMERS).await;
    s.apply(fix_country()).await.unwrap();
    let dir = s._dir.path().join("journal");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    for f in std::fs::read_dir(&dir).unwrap() {
        assert_eq!(mode(&f.unwrap().path()), 0o600);
    }
}

#[tokio::test]
async fn refuses_databases_elsewhere() {
    for url in [
        "postgres://u:p@db.example.com/shop",
        "postgres://u@localhost/shop?hostaddr=203.0.113.5",
        "mongodb://db.example.com/shop",
    ] {
        assert!(matches!(Database::connect(url).await, Err(Error::NotLocal(_))), "{url}");
    }
    assert!(matches!(Database::connect("redis://localhost").await, Err(Error::UnknownLink)));
}

fn look(v: Value) -> Look {
    serde_json::from_value(v).unwrap()
}

/// One column of a page, as text.
fn column(page: &Page, name: &str) -> Vec<String> {
    let i = page.fields.iter().position(|f| f.name == name).unwrap();
    page.rows.iter().map(|r| r.cells[i].text.clone().unwrap_or("-".into())).collect()
}

const SHOP: &str = "
    CREATE TYPE size AS ENUM ('small', 'large');
    CREATE TABLE makers (id int PRIMARY KEY, name text);
    CREATE TABLE items (id serial PRIMARY KEY, name text, price numeric(8,2), big size, maker int REFERENCES makers,
                        twice numeric GENERATED ALWAYS AS (price * 2) STORED, extra json);
    INSERT INTO makers VALUES (1, 'Oak');
    INSERT INTO items (name, price, big, maker) VALUES
        ('Lamp', 10, 'small', 1), ('50% lamp', 5, 'large', NULL), ('Chair', 20, NULL, 1), (NULL, 20, NULL, 1);
    CREATE SCHEMA other; CREATE TABLE other.\"Odd \"\"name\" (a text);
    INSERT INTO other.\"Odd \"\"name\" VALUES (repeat('é', 1000));
    CREATE VIEW cheap AS SELECT * FROM items WHERE price < 11;";

#[tokio::test]
async fn lists_and_describes_tables() {
    let mut s = setup(SHOP).await;
    let tables = s.db.tables().await.unwrap();
    let names: Vec<_> = tables.iter().map(|t| (t.schema.as_deref().unwrap(), &*t.name, t.view)).collect();
    assert_eq!(
        names,
        [
            ("public", "cheap", true),
            ("public", "items", false),
            ("public", "makers", false),
            ("other", "Odd \"name", false)
        ]
    );
    let page = s.db.browse(&look(json!({"table": "items", "limit": 10}))).await.unwrap();
    assert_eq!(page.locked, None);
    let field = |n: &str| page.fields.iter().find(|f| f.name == n).unwrap();
    assert!(field("id").key && field("id").has_default && !field("id").generated);
    assert!(field("name").text && field("name").can_be_empty);
    assert_eq!(field("price").kind, "numeric(8,2)");
    assert_eq!(field("big").choices, ["small", "large"]);
    assert!(field("twice").generated && !field("extra").ordered);
    let to = field("maker").points_to.as_ref().unwrap();
    assert_eq!((&*to.schema, &*to.table, &*to.field), ("public", "makers", "id"));

    // A view and a table without a key can be read, but not changed.
    let view = s.db.browse(&look(json!({"table": "cheap", "limit": 10}))).await.unwrap();
    assert_eq!(view.rows.len(), 2);
    assert!(view.locked.is_some() && view.rows[0].key.is_empty());
    let mut odd = look(json!({"schema": "other", "table": "Odd \"name", "limit": 10}));
    let page = s.db.browse(&odd).await.unwrap();
    assert!(page.locked.unwrap().contains("primary key"));
    assert!(page.rows[0].cells[0].cut, "long values are shortened");
    odd.full = true;
    let page = s.db.browse(&odd).await.unwrap();
    assert_eq!(page.rows[0].cells[0].text.as_ref().unwrap().chars().count(), 1000);
}

#[tokio::test]
async fn sorts_filters_searches_and_pages() {
    let mut s = setup(SHOP).await;
    let mut ids = async |v: Value| {
        let mut v = v;
        v["table"] = "items".into();
        if v.get("limit").is_none() {
            v["limit"] = 10.into();
        }
        let page = s.db.browse(&look(v.clone())).await.unwrap();
        let count = s.db.count(&look(v)).await.unwrap();
        (column(&page, "id").join(" "), page.more, count.rows)
    };
    // Rows with the same price keep one fixed order.
    assert_eq!(ids(json!({"sort": [{"field": "price", "down": true}]})).await.0, "3 4 1 2");
    assert_eq!(ids(json!({"limit": 3})).await, ("1 2 3".into(), true, 4));
    assert_eq!(ids(json!({"limit": 3, "offset": 3})).await, ("4".into(), false, 4));
    let where_ = |c: Value| json!({"conditions": c});
    assert_eq!(ids(where_(json!([{"field": "name", "is": {"contains": "LAMP"}}]))).await.0, "1 2");
    assert_eq!(ids(where_(json!([{"field": "name", "is": {"contains": "0%"}}]))).await.0, "2");
    assert_eq!(ids(where_(json!([{"field": "name", "is": {"contains": "_"}}]))).await.0, "");
    assert_eq!(ids(where_(json!([{"field": "name", "is": "empty"}]))).await.0, "4");
    let two = json!([{"field": "price", "is": {"less": "6"}}, {"field": "price", "is": {"equal": "20.0"}}]);
    assert_eq!(ids(json!({"conditions": two, "any": true})).await.0, "2 3 4");
    assert_eq!(ids(json!({"conditions": two})).await, ("".into(), false, 0));
    assert_eq!(ids(json!({"search": "small"})).await.0, "1");
    assert_eq!(ids(json!({"search": "'; DROP TABLE items; --"})).await.0, "");
    assert_eq!(ids(json!({"keys": [["2"], ["4"], ["99"]]})).await.0, "2 4");

    let wrong = json!({"table": "items", "conditions": [{"field": "price", "is": {"less": "abc"}}]});
    assert!(s.db.browse(&look(wrong)).await.unwrap_err().to_string().contains("invalid input syntax"));
    let odd = json!({"table": "items", "sort": [{"field": "id; DROP TABLE items"}]});
    assert!(matches!(s.db.browse(&look(odd)).await, Err(Error::NotFound(_))));
}

#[tokio::test]
async fn queries_only_read() {
    let mut s = setup(SHOP).await;
    let page = s.db.query("SELECT id, name AS id FROM items ORDER BY 1 DESC; ", false).await.unwrap();
    assert_eq!(page.rows.len(), 4);
    assert_eq!(page.fields.len(), 2);
    assert_eq!(s.db.query("SELECT 1 -- note", false).await.unwrap().rows.len(), 1);
    assert!(s.db.query("SELECT generate_series(1, 9999)", false).await.unwrap().more);

    let before = s.dump("items").await;
    s.sql
        .batch_execute("CREATE FUNCTION wipe() RETURNS int LANGUAGE sql AS 'DELETE FROM items; SELECT 1'")
        .await
        .unwrap();
    for bad in [
        "DELETE FROM items",
        "DELETE FROM items RETURNING id",
        "WITH x AS (DELETE FROM items RETURNING id) SELECT * FROM x",
        "SELECT 1; DELETE FROM items",
        "SELECT 1) q(c0); DELETE FROM items; --",
        "COMMIT",
        "SET transaction_read_only = off",
        "SELECT wipe()",
        "SELECT set_config('transaction_read_only', 'off', true), wipe()",
        "",
    ] {
        assert!(s.db.query(bad, false).await.is_err(), "{bad}");
        assert_eq!(s.dump("items").await, before, "{bad}");
    }
    assert_eq!(s.db.query("SELECT 1", false).await.unwrap().rows.len(), 1, "still usable afterwards");
}

#[tokio::test]
async fn edits_different_rows_together() {
    let mut s = setup(SHOP).await;
    let start = s.dump("items").await;
    let edit = json!({"table": "items", "action": "edit", "rows": [
        {"key": ["1"], "set": {"name": "Desk lamp"}},
        {"key": ["2"], "set": {"price": "7.005", "name": null}},
        {"key": ["3"], "set": {"name": "Chair"}}]});
    let preview = s.db.preview(change(edit.clone())).await.unwrap();
    assert_eq!(preview.rows().len(), 2, "a row that stays the same is left out");
    assert_eq!(s.dump("items").await, start);
    let entry = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    let page = s.db.browse(&look(json!({"table": "items", "limit": 10}))).await.unwrap();
    assert_eq!(column(&page, "name"), ["Desk lamp", "-", "Chair", "-"]);
    assert_eq!(column(&page, "price"), ["10.00", "7.01", "20.00", "20.00"]);
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump("items").await, start);

    // Someone else changes one of the rows after the preview.
    let preview = s.db.preview(change(edit)).await.unwrap();
    s.sql.batch_execute("UPDATE items SET price = 1 WHERE id = 1").await.unwrap();
    let now = s.dump("items").await;
    assert!(matches!(s.db.apply(&s.journal, &preview, &Approved::All).await, Err(Error::Conflict(_))));
    assert_eq!(s.dump("items").await, now);

    for bad in [
        json!([]),
        json!([{"key": ["1"], "set": {}}]),
        json!([{"key": ["1"], "set": {"id": "5"}}]),
        json!([{"key": ["1"], "set": {"twice": "5"}}]),
        json!([{"key": ["99"], "set": {"name": "x"}}]),
        json!([{"key": [], "set": {"name": "x"}}]),
        json!([{"key": ["1"], "set": {"name": "x"}}, {"key": ["1"], "set": {"name": "y"}}]),
    ] {
        let bad = json!({"table": "items", "action": "edit", "rows": bad});
        assert!(s.db.preview(change(bad.clone())).await.is_err(), "{bad}");
    }
}

#[tokio::test]
async fn deletes_and_updates_chosen_rows() {
    let mut s = setup(SHOP).await;
    let start = s.dump("items").await;
    let keys = json!({"keys": [["1"], ["3"]]});
    let entry = s.apply(json!({"table": "items", "action": "delete", "filter": keys})).await.unwrap();
    assert_eq!(entry.rows.len(), 2);
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump("items").await, start);
    let same = json!({"table": "items", "action": "update", "filter": keys, "set": {"big": "large"}});
    assert_eq!(s.apply(same).await.unwrap().rows.len(), 2);
    let none = json!({"table": "items", "action": "delete", "filter": {"keys": []}});
    assert!(matches!(s.db.preview(change(none)).await, Err(Error::NoFilter)));
}

#[tokio::test]
async fn keys_of_two_columns_work() {
    let mut s = setup(
        "CREATE TABLE pairs (a text, b timestamptz, n int, PRIMARY KEY (a, b));
         INSERT INTO pairs VALUES ('x,\"y\"', '2024-01-02 03:04:05.6+00', 1), ('x', '2024-01-02', 2)",
    )
    .await;
    let page = s.db.browse(&look(json!({"table": "pairs", "limit": 10}))).await.unwrap();
    let row = page.rows.iter().find(|r| r.key[0] != "x").unwrap();
    let edit = json!({"table": "pairs", "action": "edit", "rows": [{"key": row.key, "set": {"n": "9"}}]});
    s.apply(edit).await.unwrap();
    let found = s.db.browse(&look(json!({"table": "pairs", "keys": [row.key], "limit": 5}))).await.unwrap();
    assert_eq!(column(&found, "n"), ["9"]);
}

#[tokio::test]
async fn is_not_includes_empty_values() {
    let mut s = setup(
        "CREATE TABLE n (id int PRIMARY KEY, a text); INSERT INTO n VALUES (1, 'x'), (2, 'y'), (3, NULL)",
    )
    .await;
    let look = |is: Value| {
        serde_json::from_value::<Look>(
            json!({"table": "n", "limit": 9, "conditions": [{"field": "a", "is": is}]}),
        )
        .unwrap()
    };
    assert_eq!(s.db.browse(&look(json!({"not_equal": "x"}))).await.unwrap().rows.len(), 2);
    assert_eq!(s.db.count(&look(json!({"not_equal": "x"}))).await.unwrap().rows, 2);
    assert_eq!(s.db.browse(&look(json!({"equal": "x"}))).await.unwrap().rows.len(), 1);
}

#[tokio::test]
async fn queries_can_explain_and_give_whole_values() {
    let mut s = setup("CREATE TABLE w (id int PRIMARY KEY, a text); INSERT INTO w VALUES (1, 'x'), (2, repeat('é', 1000)), (3, NULL)").await;
    let page = s.db.query("explain select * from w", false).await.unwrap();
    assert!(page.fields.len() == 1 && page.rows[0].cells[0].text.as_ref().unwrap().contains("on w"));
    let page = s.db.query("/* a */ SHOW server_version;", false).await.unwrap();
    assert_eq!(page.rows.len(), 1);
    // Some functions act even in a read-only transaction.
    for acts in [
        "SELECT pg_reload_conf()",
        "select 1, PG_Catalog.\"pg_terminate_backend\" (1)",
        "SELECT pg_advisory_lock(1)",
        "EXPLAIN ANALYZE SELECT pg_reload_conf()",
    ] {
        assert!(matches!(s.db.query(acts, false).await, Err(Error::Acts(_))), "{acts}");
        assert!(matches!(s.db.query_value(acts, 0, 0).await, Err(Error::Acts(_))), "{acts}");
    }
    assert!(s.db.query("SELECT 'pg_reload_conf' a, pg_backend_pid(), lower('X')", false).await.is_ok());
    // Still read-only and only one statement at a time.
    for bad in [
        "EXPLAIN ANALYZE DELETE FROM w",
        "SHOW server_version; DELETE FROM w",
        "EXPLAIN SELECT 1; COMMIT; DELETE FROM w",
    ] {
        assert!(s.db.query(bad, false).await.is_err(), "{bad}");
    }
    assert_eq!(s.db.query("SELECT * FROM w", false).await.unwrap().rows.len(), 3);

    let sql = "SELECT * FROM w ORDER BY id -- all";
    assert!(s.db.query(sql, false).await.unwrap().rows[1].cells[1].cut);
    let whole = Some("é".repeat(1000));
    assert_eq!(s.db.query_value(sql, 1, 1).await.unwrap(), whole);
    assert_eq!(s.db.query_value(sql, 2, 1).await.unwrap(), None);
    assert!(s.db.query_value(sql, 9, 1).await.is_err() && s.db.query_value(sql, 1, 9).await.is_err());
    assert!(s.db.query_value("SELECT 1) q; DELETE FROM w; SELECT (1", 0, 0).await.is_err());
    assert_eq!(s.db.query(sql, true).await.unwrap().rows[1].cells[1].text, whole);
    let page = s.db.query("SELECT generate_series(1, 2000)", true).await.unwrap();
    assert!(page.rows.len() == 2000 && !page.more);
}

#[tokio::test]
async fn a_busy_connection_can_be_stopped() {
    let mut s = setup("").await;
    assert!(s.db.answers().await);
    let stopper = s.db.stopper().unwrap();
    let started = std::time::Instant::now();
    let stop = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        stopper.stop().await.unwrap();
    };
    let (done, ()) = tokio::join!(s.db.query("SELECT pg_sleep(20)", false), stop);
    assert!(matches!(done, Err(Error::Stopped)) && started.elapsed().as_secs() < 3);
    assert_eq!(s.db.query("SELECT 1", false).await.unwrap().rows.len(), 1);
}

/// Dumps to a file and returns what was written.
async fn dumped(db: &mut Database, table: Option<(Option<&str>, &str)>) -> (Dumped, String) {
    let file = tempfile::NamedTempFile::new().unwrap();
    let done = db.dump(table, Box::new(file.reopen().unwrap())).await.unwrap();
    (done, std::fs::read_to_string(file.path()).unwrap())
}

#[tokio::test]
async fn a_dump_makes_the_same_database_again() {
    let mut s = setup(
        r#"CREATE SCHEMA "my shop"; CREATE TYPE mood AS ENUM ('ok', 'it''s bad');
        CREATE SEQUENCE loose START 7;
        CREATE TABLE people (id serial PRIMARY KEY, "full name" varchar(40) COLLATE "C" NOT NULL, m mood DEFAULT 'ok',
            tags text[], data jsonb, raw bytea, big numeric(30,10), f float8, at timestamptz DEFAULT now(),
            twice int GENERATED ALWAYS AS (length("full name") * 2) STORED, CHECK (f <> 5));
        CREATE UNIQUE INDEX by_name ON people (lower("full name")) WHERE id > 0;
        CREATE TABLE "my shop"."or""ders" (id int GENERATED ALWAYS AS IDENTITY (INCREMENT BY 5) PRIMARY KEY,
            who int REFERENCES people ON DELETE CASCADE, n int DEFAULT nextval('loose'));
        CREATE TABLE parts (id int, k text, PRIMARY KEY (id)) PARTITION BY RANGE (id);
        CREATE TABLE parts_a PARTITION OF parts FOR VALUES FROM (0) TO (10);
        CREATE TABLE parts_b PARTITION OF parts DEFAULT;
        CREATE TABLE base (a int); CREATE TABLE child (b int) INHERITS (base); CREATE TABLE nothing ();
        CREATE VIEW named AS SELECT id, "full name" FROM people;
        CREATE MATERIALIZED VIEW counted AS SELECT count(*) AS n FROM named; CREATE INDEX ON counted (n);
        INSERT INTO people ("full name", tags, data, raw, big, f, at) VALUES
            (E'O''Neil \\ \n; DROP', '{a,"b c",NULL}', '{"a": "\\"}', '\x00ff', 12345678901234567890.0123456789, 0.1, '2024-01-02 03:04:05.678901+05'),
            ('', NULL, 'null', '', 'NaN', 'Infinity', '-infinity');
        DELETE FROM people WHERE "full name" = ''; INSERT INTO people ("full name") SELECT 'p' || g FROM generate_series(1, 250) g;
        INSERT INTO "my shop"."or""ders" (who) VALUES (1), (3); INSERT INTO parts VALUES (1, 'x'), (50, 'y');
        INSERT INTO base VALUES (1); INSERT INTO child VALUES (2, 3); REFRESH MATERIALIZED VIEW counted"#,
    )
    .await;
    let (done, sql) = dumped(&mut s.db, None).await;
    assert_eq!((done.rows, done.left.len()), (257, 0), "{done:?}");
    let mut copy = setup(&sql).await;
    copy.sql.batch_execute("RESET search_path; RESET timezone").await.unwrap();
    for table in
        ["people", r#""my shop"."or""ders""#, "parts_a", "parts_b", "ONLY base", "child", "named", "counted"]
    {
        assert_eq!(s.dump(table).await, copy.dump(table).await, "{table}");
    }
    // The structure is the same as well, and so is where numbers go on.
    let again = dumped(&mut copy.db, None).await.1;
    let sorted = |sql: &str| {
        let mut lines: Vec<_> = sql.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    };
    assert_eq!(sorted(&sql), sorted(&again));
    let next = r#"INSERT INTO "my shop"."or""ders" (who) VALUES (1) RETURNING id, n"#;
    let row = copy.sql.query_one(next, &[]).await.unwrap();
    assert_eq!((row.get::<_, i32>(0), row.get::<_, i32>(1)), (11, 9));

    // One table stands on its own, even if what it points to is missing.
    let (done, sql) = dumped(&mut s.db, Some((Some("my shop"), "or\"ders"))).await;
    assert_eq!((done.tables, done.rows), (1, 2));
    let alone = setup("").await;
    assert!(alone.sql.batch_execute(&sql).await.is_err());
    assert_eq!(alone.dump(r#""my shop"."or""ders""#).await, s.dump(r#""my shop"."or""ders""#).await);

    let about = s.db.about(Some((None, "people"))).await.unwrap();
    assert!(about.sql.unwrap().contains("CREATE TABLE \"public\".\"people\""));
    assert!(about.facts.iter().any(|(k, _)| k == "Size of the rows"));
    assert!(s.db.about(None).await.unwrap().facts[0].1.starts_with("PostgreSQL"));
    assert!(s.db.about(Some((None, "nope"))).await.is_err());
}

#[tokio::test]
async fn tells_how_a_table_is_built() {
    let mut s = setup(
        r#"CREATE TABLE pair (a int, b int, PRIMARY KEY (b, a));
        CREATE TABLE node (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, up int REFERENCES node, a int, b int,
            name text NOT NULL DEFAULT 'x', loud text GENERATED ALWAYS AS (upper(name)) STORED,
            FOREIGN KEY (a, b) REFERENCES pair (a, b));
        CREATE UNIQUE INDEX one_name ON node (lower(name), a) WHERE a > 0;
        COMMENT ON COLUMN node.name IS 'What it''s called'; CREATE VIEW seen AS SELECT id FROM node;
        CREATE TABLE parts (id int, node int REFERENCES node) PARTITION BY RANGE (id);
        CREATE TABLE parts_a PARTITION OF parts FOR VALUES FROM (0) TO (10)"#,
    )
    .await;
    // All tables are empty, which makes no difference.
    let node = s.db.about(Some((None, "node"))).await.unwrap();
    let names = |l: &[&str]| l.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
    let columns: Vec<_> = node.columns.iter().map(|c| &*c.name).collect();
    assert_eq!(columns, ["id", "up", "a", "b", "name", "loud"]);
    let (id, name, loud) = (&node.columns[0], &node.columns[4], &node.columns[5]);
    assert!(id.key && id.counts && !id.can_be_empty && id.default.is_none());
    assert_eq!((name.default.as_deref(), name.can_be_empty), (Some("'x'::text"), false));
    assert_eq!(name.comment.as_deref(), Some("What it's called"));
    assert_eq!((loud.computed.as_deref(), &loud.default), (Some("upper(name)"), &None));
    assert!(node.indexes[0].primary && node.indexes[0].only.is_none());
    let by_name = &node.indexes[1];
    assert_eq!((by_name.columns.clone(), by_name.unique), (names(&["lower(name)", "a"]), true));
    assert_eq!(by_name.only.as_deref(), Some("(a > 0)"));
    let links: Vec<_> =
        node.links.iter().map(|l| (l.incoming, &*l.table, l.columns.clone(), l.theirs.clone())).collect();
    assert_eq!(
        links,
        [
            (false, "node", names(&["up"]), names(&["id"])),
            (false, "pair", names(&["a", "b"]), names(&["a", "b"])),
            (true, "node", names(&["id"]), names(&["up"])),
            (true, "parts", names(&["id"]), names(&["node"])),
        ]
    );
    let pair = s.db.about(Some((None, "pair"))).await.unwrap();
    assert_eq!(pair.indexes[0].columns, ["b", "a"]);
    let seen = s.db.about(Some((None, "seen"))).await.unwrap();
    assert!(seen.columns.len() == 1 && seen.indexes.is_empty() && seen.links.is_empty());

    let map = s.db.map().await.unwrap();
    let (tables, mut links) = drawn(&map);
    links.sort();
    assert_eq!(tables, ["node id*,up,a,b,name,loud", "pair a*,b*", "parts id,node", "seen id"]);
    assert_eq!(links, ["node.a,b pair.a,b", "node.up node.id", "parts.node node.id"]);
    assert!(map.tables[3].view && map.tables[0].columns[0].kind == "integer");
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

#[tokio::test]
async fn a_dump_says_what_it_leaves_out() {
    let s = setup("CREATE TABLE a (id int); CREATE TABLE secret (id int)").await;
    let name: String = s.sql.query_one("SELECT current_database()::text", &[]).await.unwrap().get(0);
    s.sql.batch_execute(&format!("CREATE USER u{name}; GRANT SELECT ON a TO u{name}")).await.unwrap();
    let server = std::env::var("PAIRBASE_TEST_POSTGRES").unwrap();
    let url = server.replace("pairbase@", &format!("u{name}@")) + "/" + &name;
    let done = dumped(&mut Database::connect(&url).await.unwrap(), None).await.0;
    assert_eq!((done.tables, done.left), (1, vec!["public.secret (no permission to read it)".to_owned()]));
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
        "CREATE TABLE people (id int PRIMARY KEY, name text DEFAULT 'x', age text, code text UNIQUE);
         INSERT INTO people VALUES (1, 'Ann', 'old', 'a'), (2, NULL, '7', 'b');
         CREATE VIEW seen AS SELECT id FROM people",
    )
    .await;
    let start = "ALTER TABLE \"public\".\"people\"";
    let sql = s.build("people", json!({"do": "add_column", "name": "we\"ird", "kind": "numeric(10, 2)", "required": true, "default": "0"}));
    assert_eq!(
        sql.await.unwrap(),
        format!("{start} ADD COLUMN \"we\"\"ird\" numeric(10, 2) DEFAULT 0 NOT NULL")
    );
    s.build("people", json!({"do": "drop_column", "column": "we\"ird"})).await.unwrap();

    // All or nothing: the type would fit, but one name is empty.
    let before = s.db.about(Some((None, "people"))).await.unwrap();
    let both = json!({"do": "change_column", "column": "name", "name": "title", "kind": "varchar(9)", "required": true});
    assert!(s.build("people", both.clone()).await.is_err());
    assert_eq!(s.db.about(Some((None, "people"))).await.unwrap(), before);
    s.sql.batch_execute("UPDATE people SET name = 'Bo' WHERE id = 2").await.unwrap();
    s.build("people", both).await.unwrap();
    s.build("people", json!({"do": "change_column", "column": "title", "default": "", "required": false}))
        .await
        .unwrap();
    let now = s.db.about(Some((None, "people"))).await.unwrap();
    let title = &now.columns[1];
    assert_eq!((&*title.name, &*title.kind, &title.default), ("title", "character varying(9)", &None));
    assert!(title.can_be_empty);
    // Values that don't fit are never cut short.
    assert!(
        s.build("people", json!({"do": "change_column", "column": "title", "kind": "varchar(1)"}))
            .await
            .is_err()
    );

    s.build("people", json!({"do": "add_index", "name": "by_age", "columns": ["age", "id"], "unique": true}))
        .await
        .unwrap();
    // Only an index of this table, and not its key.
    s.db.execute_change("CREATE TABLE other (id int)").await.unwrap();
    assert!(s.build("other", json!({"do": "drop_index", "name": "by_age"})).await.is_err());
    assert!(s.build("people", json!({"do": "drop_index", "name": "people_pkey"})).await.is_err());
    let sql = s.build("people", json!({"do": "drop_index", "name": "by_age"})).await.unwrap();
    assert_eq!(sql, "DROP INDEX \"public\".\"by_age\"");
    let sql = s.build("people", json!({"do": "drop_index", "name": "people_code_key"})).await.unwrap();
    assert_eq!(sql, format!("{start} DROP CONSTRAINT \"people_code_key\""));

    // Only what was approved runs, and only on a table.
    let drop = alter(json!({"do": "drop_column", "column": "age"}));
    let other = vec!["DROP TABLE people".to_owned()];
    assert!(s.db.alter((None, "people"), &drop, Some(&other)).await.is_err());
    assert!(s.db.alter((None, "seen"), &drop, None).await.is_err());
    assert_eq!(s.db.about(Some((None, "people"))).await.unwrap().columns.len(), 4);

    s.build("people", json!({"do": "rename_table", "to": "persons"})).await.unwrap();
    assert_eq!(s.dump("persons").await, "(1,Ann,old,a)\n(2,Bo,7,b)");
}

#[tokio::test]
async fn makes_tables_and_links() {
    let mut s = setup("").await;
    let id = json!({"name": "id", "kind": "bigint", "key": true, "counts": true});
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
        json!([id, {"name": "who", "kind": "bigint", "to": to}, {"name": "helper", "kind": "bigint"}]);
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
        json!([{"name": "a", "kind": "bigint", "counts": true}]),
        json!([{"name": "a", "kind": "int", "to": {"table": "people", "columns": []}}]),
    ] {
        assert!(make(&mut s, "bad", bad.clone()).await.is_err(), "{bad}");
    }

    let helped = json!({"table": "people", "columns": ["id"], "on_delete": "empty"});
    let sql =
        s.build("orders", json!({"do": "add_link", "columns": ["helper"], "to": helped})).await.unwrap();
    assert!(sql.ends_with("ON DELETE SET NULL"), "{sql}");
    s.build("orders", json!({"do": "add_column", "name": "third", "kind": "bigint", "to": to}))
        .await
        .unwrap();
    // The types have to fit, and two sides need the same number of columns.
    assert!(s.build("people", json!({"do": "add_link", "columns": ["na\"me"], "to": to})).await.is_err());
    assert!(s.build("orders", json!({"do": "add_link", "columns": ["id", "who"], "to": to})).await.is_err());
    let links = s.db.map().await.unwrap().links;
    assert_eq!(links.len(), 3);

    let links = s.db.about(Some((None, "orders"))).await.unwrap().links;
    let third = links.iter().find(|l| l.columns == ["third"]).unwrap().name.clone().unwrap();
    s.build("orders", json!({"do": "drop_link", "name": third})).await.unwrap();
    assert!(s.build("orders", json!({"do": "drop_link", "name": "orders_pkey"})).await.is_err());
    let about = s.db.about(Some((None, "orders"))).await.unwrap();
    assert!(about.links.len() == 2 && about.columns.iter().any(|c| c.name == "third"));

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
        "CREATE TABLE people (id bigint PRIMARY KEY, name varchar(20), old int);
         INSERT INTO people VALUES (1, 'Ann', 5)",
    )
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
    assert_eq!(s.dump("persons").await, "(1,Ann)");
}

#[tokio::test]
async fn undoes_a_design_that_fails_halfway() {
    let mut s = setup(
        "CREATE TABLE people (id bigint PRIMARY KEY, name varchar(20), old int);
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
