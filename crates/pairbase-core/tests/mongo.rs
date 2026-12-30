//! Run with `scripts/test.sh`, which starts a throwaway MongoDB.

use mongodb::{
    Client, Collection,
    bson::{Bson, Document, RawDocumentBuf, doc, oid::ObjectId},
    options::ClientOptions,
};
use pairbase_core::*;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

struct Setup {
    db: Database,
    docs: Collection<Document>,
    journal: Journal,
    _dir: tempfile::TempDir,
}

static READY: OnceCell<()> = OnceCell::const_new();

async fn client(url: &str) -> Client {
    let mut options = ClientOptions::parse(url).await.unwrap();
    options.direct_connection = Some(true);
    Client::with_options(options).unwrap()
}

async fn setup(start: Vec<Document>) -> Setup {
    let server = std::env::var("PAIRBASE_TEST_MONGO").expect("run these tests with scripts/test.sh");
    let client = client(&server).await;
    READY
        .get_or_init(|| async {
            let admin = client.database("admin");
            let host = server.trim_start_matches("mongodb://");
            admin
                .run_command(
                    doc! {"replSetInitiate": {"_id": "pairbase", "members": [{"_id": 0, "host": host}]}},
                )
                .await
                .unwrap();
            for _ in 0..200 {
                if admin.run_command(doc! {"hello": 1}).await.unwrap().get_bool("isWritablePrimary").unwrap()
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            panic!("MongoDB did not become ready");
        })
        .await;
    let name = format!("t{}", uuid::Uuid::new_v4().simple());
    let docs = client.database(&name).collection("reviews");
    docs.insert_many(start).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    Setup {
        db: Database::connect(&format!("{server}/{name}")).await.unwrap(),
        docs,
        journal: Journal::open(dir.path().join("journal")).unwrap(),
        _dir: dir,
    }
}

impl Setup {
    /// The exact bytes of every document.
    async fn dump(&self) -> Vec<Vec<u8>> {
        let mut cursor =
            self.docs.clone_with_type::<RawDocumentBuf>().find(doc! {}).sort(doc! {"_id": 1}).await.unwrap();
        let mut out = vec![];
        while cursor.advance().await.unwrap() {
            out.push(cursor.current().as_bytes().to_vec());
        }
        out
    }
    async fn apply(&mut self, c: Value) -> Result<Entry> {
        let preview = self.db.preview(serde_json::from_value(c).unwrap()).await?;
        self.db.apply(&self.journal, &preview, &Approved::All).await
    }
}

fn reviews() -> Vec<Document> {
    vec![
        doc! {"_id": 1, "stars": 5, "status": "new", "by": {"name": "Ana"}},
        doc! {"_id": 2, "stars": 1.0, "by": {"name": "Ben", "city": "Leeds"}, "status": "new"},
        doc! {"_id": "three", "stars": 3_i64},
    ]
}

fn approve() -> Value {
    json!({"table": "reviews", "action": "update",
           "filter": {"where": [{"field": "status", "is": {"equal": "new"}}]},
           "set": {"status": "ok", "by.checked": true, "extra.deep.note": "x"}})
}

#[tokio::test(flavor = "multi_thread")]
async fn update_preview_apply_undo() {
    let mut s = setup(reviews()).await;
    let start = s.dump().await;
    let preview = s.db.preview(serde_json::from_value(approve()).unwrap()).await.unwrap();
    assert_eq!(preview.rows().len(), 2);
    assert_eq!(s.dump().await, start);
    let entry = s.db.apply(&s.journal, &preview, &Approved::All).await.unwrap();
    let one = s.docs.find_one(doc! {"_id": 1}).await.unwrap().unwrap();
    assert_eq!(one.get_document("by").unwrap(), &doc! {"name": "Ana", "checked": true});
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump().await, start, "every byte is back, field order included");
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::AlreadyUndone)));
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_and_undo_restores_every_type_exactly() {
    let mut s = setup(vec![doc! {
        "_id": ObjectId::new(), "i": 1_i32, "l": 1_i64, "d": 1.0, "nan": f64::NAN, "neg": -0.0,
        "date": mongodb::bson::DateTime::from_millis(-1), "null": null, "list": [1, "a", {"b": []}],
        "bin": Bson::Binary(mongodb::bson::Binary { subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: vec![0, 255] }),
        "dec": Bson::Decimal128("1.10".parse().unwrap()), "text": "🐘\0x", "min": Bson::MinKey,
        "ts": Bson::Timestamp(mongodb::bson::Timestamp { time: 5, increment: 6 }),
    }])
    .await;
    let start = s.dump().await;
    let entry = s.apply(json!({"table": "reviews", "action": "delete", "filter": "all_rows"})).await.unwrap();
    assert!(s.dump().await.is_empty());
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump().await, start);
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_and_undo() {
    let mut s = setup(reviews()).await;
    let start = s.dump().await;
    let entry = s
        .apply(json!({"table": "reviews", "action": "insert", "rows": [{"stars": 4}, {"stars": 2}]}))
        .await
        .unwrap();
    assert_eq!(s.dump().await.len(), 5);
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump().await, start);
}

#[tokio::test(flavor = "multi_thread")]
async fn conflicts_change_nothing() {
    let mut s = setup(reviews()).await;
    let preview = s.db.preview(serde_json::from_value(approve()).unwrap()).await.unwrap();
    s.docs.update_one(doc! {"_id": 2}, doc! {"$set": {"stars": 2}}).await.unwrap();
    let start = s.dump().await;
    assert!(
        matches!(s.db.apply(&s.journal, &preview, &Approved::All).await, Err(Error::Conflict(k)) if k.len() == 1)
    );
    assert_eq!(s.dump().await, start);
    assert!(s.journal.list().unwrap().0.is_empty());

    let entry = s.apply(approve()).await.unwrap();
    s.docs.update_one(doc! {"_id": 1}, doc! {"$set": {"status": "spam"}}).await.unwrap();
    let start = s.dump().await;
    assert!(matches!(s.db.undo(&s.journal, entry.id).await, Err(Error::Conflict(_))));
    assert_eq!(s.dump().await, start);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_half_way_rolls_everything_back() {
    let mut s = setup(reviews()).await;
    let index = mongodb::IndexModel::builder()
        .keys(doc! {"code": 1})
        .options(mongodb::options::IndexOptions::builder().unique(true).sparse(true).build())
        .build();
    s.docs.create_index(index).await.unwrap();
    let start = s.dump().await;
    let r = s
        .apply(json!({"table": "reviews", "action": "update", "filter": "all_rows", "set": {"code": 1}}))
        .await;
    assert!(r.is_err());
    assert_eq!(s.dump().await, start);
    assert!(s.journal.list().unwrap().0.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_unsafe_requests() {
    let mut s = setup(reviews()).await;
    for (set, field) in
        [("_id", "stars"), ("$where", "stars"), ("a", "$where"), ("stars.x", "stars"), ("a..b", "stars")]
    {
        let r = s
            .apply(json!({"table": "reviews", "action": "update", "set": {set: 1},
                          "filter": {"where": [{"field": field, "is": "not_empty"}]}}))
            .await;
        assert!(matches!(r, Err(Error::Unsupported(..) | Error::BadChange(_))), "{set} {field}: {r:?}");
    }
    let r = s.apply(json!({"table": "nope", "action": "delete", "filter": "all_rows"})).await;
    assert!(matches!(r, Err(Error::NotFound(_))));
}

#[tokio::test]
async fn browses_and_edits_different_documents() {
    let ids: Vec<_> = (0..3).map(|_| ObjectId::new()).collect();
    let mut s = setup(vec![
        doc! {"_id": ids[0], "name": "Lamp (50%)", "price": 4.5, "n": 1_i64},
        doc! {"_id": ids[1], "name": "Chair", "price": 9.0, "maker": {"name": "Oak"}},
        doc! {"_id": ids[2], "name": null, "price": 1.0, "tags": ["a", "b"]},
    ])
    .await;
    let look = |v: Value| serde_json::from_value::<Look>(v).unwrap();
    let tables = s.db.tables().await.unwrap();
    assert_eq!((tables.len(), &*tables[0].name, tables[0].about), (1, "reviews", Some(3)));

    let page = s.db.browse(&look(json!({"table": "reviews", "limit": 2}))).await.unwrap();
    assert!(page.more && page.locked.is_none());
    assert_eq!(page.fields[0].name, "_id");
    assert_eq!(page.fields.len(), 6, "fields of documents on other pages are known too");
    assert_eq!(s.db.count(&look(json!({"table": "reviews"}))).await.unwrap().rows, 3);

    let mut names = async |v: Value| {
        let mut v = v;
        v["table"] = "reviews".into();
        v["limit"] = 10.into();
        let page = s.db.browse(&look(v)).await.unwrap();
        let i = page.fields.iter().position(|f| f.name == "name").unwrap();
        page.rows.iter().map(|r| r.cells[i].text.clone().unwrap_or("-".into())).collect::<Vec<_>>()
    };
    assert_eq!(
        names(json!({"sort": [{"field": "price", "down": true}]})).await,
        ["Chair", "Lamp (50%)", "-"]
    );
    assert_eq!(names(json!({"search": "p (5"})).await, ["Lamp (50%)"]);
    assert_eq!(names(json!({"search": "p.*5"})).await, [""; 0]);
    assert_eq!(names(json!({"conditions": [{"field": "price", "is": {"greater": 4}}]})).await.len(), 2);

    let start = s.dump().await;
    let edit = json!({"table": "reviews", "action": "edit", "rows": [
        {"key": page.rows[0].key, "set": {"price": 5, "n": 2}},
        {"key": page.rows[1].key, "set": {"maker.name": "Elm"}}]});
    let entry = s.apply(edit).await.unwrap();
    let first = s.docs.find_one(doc! {"_id": ids[0]}).await.unwrap().unwrap();
    assert_eq!(first.get("price"), Some(&Bson::Double(5.0)), "a decimal number stays one");
    assert_eq!(first.get("n"), Some(&Bson::Int64(2)));
    s.db.undo(&s.journal, entry.id).await.unwrap();
    assert_eq!(s.dump().await, start);
}

#[tokio::test]
async fn tells_what_there_is_to_know() {
    let mut s = setup(vec![doc! {"_id": 1, "a": "b"}]).await;
    let name = s.docs.name().to_owned();
    let about = s.db.about(Some((None, &name))).await.unwrap();
    assert!(about.facts.contains(&("Kind".into(), "Collection".into())) && about.sql.is_none());
    assert!(about.facts.contains(&("Indexes".into(), "1".into())), "{about:?}");
    assert!(about.indexes[0].primary && about.indexes[0].columns == ["_id"] && about.links.is_empty());
    assert!(about.columns.iter().map(|c| &*c.name).eq(["_id", "a"]));
    assert!(s.db.about(None).await.unwrap().facts[0].1.starts_with("MongoDB"));
    let file = tempfile::tempfile().unwrap();
    assert!(s.db.dump(None, Box::new(file)).await.is_err());
    assert!(s.db.map().await.is_err());
}
