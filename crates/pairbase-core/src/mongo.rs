use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use futures_util::TryStreamExt;
use mongodb::{
    Client, ClientSession, Collection,
    bson::{self, Bson, Document, RawDocumentBuf, doc},
    error::{ErrorKind, TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::{ClientOptions, ReadConcern, ServerAddress, Socks5Proxy, Tls, TlsOptions, WriteConcern},
    results::CollectionType,
};
use serde_json::Value;

use crate::{
    About, Action, Cell, Change, ColumnInfo, Condition, Connection, Count, Entry, Error, Field, Filter,
    Image, IndexInfo, Journal, Look, MAX_ROWS, Page, PageRow, Place, Result, RowChange, Ssl, State,
    TableInfo, Test, Why,
    browse::MAX_COUNT,
    connection::expand,
    dump::size,
    model::{expect_unchanged, hex, unhex},
    postgres::is_local,
    ssh::{Door, Tunnel},
    ssl,
};

pub(crate) struct Mongo {
    client: Client,
    database: String,
    pub source: String,
    /// Closing it would cut the connection.
    _door: Option<Door>,
    /// The driver reads it again for every server it finds.
    _key_file: Option<tempfile::NamedTempFile>,
}

type Documents = Collection<RawDocumentBuf>;

impl Mongo {
    pub async fn connect(to: &Connection) -> Result<Self> {
        let link = with_password(to)?;
        let cluster = link.strip_prefix("mongodb+srv://").map(|rest| {
            let place = rest.split(['/', '?']).next().unwrap_or_default();
            place.rsplit('@').next().unwrap_or_default().to_lowercase()
        });
        if cluster.is_some() && !matches!(to.place, Place::Online(_)) {
            return Err(Error::BadLink(
                "mongodb+srv links only work for online databases; use a mongodb:// link to one server"
                    .into(),
            ));
        }
        let mut options = parse(link).await?;
        if options.socks5_proxy.is_some() {
            return Err(Error::BadLink("proxies are not supported".into()));
        }
        let database = options.default_database.clone().ok_or(Error::NoDatabaseName)?;
        let mut hosts: Vec<_> = options.hosts.iter().map(ToString::to_string).collect();
        hosts.sort();
        let mut source = match &cluster {
            Some(name) => format!("mongodb+srv://{name}/{database}"),
            None => format!("mongodb://{}/{database}", hosts.join(",")),
        };
        // Talk only to the server named in the link. Otherwise the driver would
        // follow the addresses that server lists, which could be anywhere.
        options.direct_connection = Some(true);
        // Previews must show what the main server has, whatever the link says.
        options.selection_criteria = None;
        let (mut door, mut key_file) = (None, None);
        match &to.place {
            Place::Local => {
                for host in &options.hosts {
                    match host {
                        ServerAddress::Tcp { host, .. } if !is_local(host) => {
                            return Err(Error::NotLocal(host.clone()));
                        }
                        _ => {}
                    }
                }
            }
            Place::Online(ssl) => {
                options.tls = Some(tls(ssl, &mut key_file)?);
                // A link to a whole cluster only works if the driver may look
                // for the main server. Each one still has to pass the SSL check.
                if cluster.is_some() || options.hosts.len() > 1 {
                    options.direct_connection = None;
                }
            }
            Place::Ssh { server, ssl } => {
                let [ServerAddress::Tcp { host, port }] = options.hosts.as_slice() else {
                    return Err(Error::BadLink("behind SSH, it must name exactly one server".into()));
                };
                let (host, port) = (host.clone(), port.unwrap_or(27017));
                match ssl {
                    Some(ssl) => options.tls = Some(tls(ssl, &mut key_file)?),
                    None if matches!(options.tls, Some(Tls::Enabled(_))) => return Err(Error::SslWanted),
                    None => {}
                }
                let tunnel = Tunnel::open(server).await?;
                source = format!("{source} {tunnel}");
                let way_in = Door::open(tunnel, host, port).await?;
                options.socks5_proxy = Some(
                    Socks5Proxy::builder()
                        .host("127.0.0.1")
                        .port(way_in.port)
                        .authentication((way_in.user.clone(), way_in.password.clone()))
                        .build(),
                );
                door = Some(way_in);
            }
        }
        options.app_name = Some("Pairbase".into());
        options.server_selection_timeout = Some(Duration::from_secs(10));
        options.connect_timeout = Some(Duration::from_secs(10));
        let client = Client::with_options(options)?;

        let hello = client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .map_err(|e| explain(e, &hosts.join(", ")))?;
        if !hello.contains_key("setName") {
            return Err(Error::Unsupported(
                "this MongoDB server".into(),
                "it isn't a replica set, and all-or-nothing changes need one".into(),
            ));
        }
        if !hello.get_bool("isWritablePrimary").unwrap_or(false) {
            return Err(Error::Unsupported("this MongoDB server".into(), "it is a read-only copy".into()));
        }
        Ok(Self { client, source, database, _door: door, _key_file: key_file })
    }

    /// A collection that can be changed safely.
    async fn documents(&self, change: &Change) -> Result<Documents> {
        match self.read_from(&change.table).await? {
            (documents, None) => Ok(documents),
            (_, Some(why)) => Err(why),
        }
    }

    /// Any collection or view, and why it can't be changed, if it can't.
    async fn read_from(&self, name: &str) -> Result<(Documents, Option<Error>)> {
        let database = self.client.database(&self.database);
        let mut found = database.list_collections().filter(doc! { "name": name }).await?;
        let why = match found.try_next().await? {
            None => return Err(Error::NotFound(name.into())),
            Some(c) if c.collection_type != CollectionType::Collection => {
                Some("it is not an ordinary collection")
            }
            Some(c) if c.options.capped == Some(true) => Some("it has a fixed size"),
            Some(_) => None,
        };
        Ok((database.collection(name), why.map(|why| Error::Unsupported(name.into(), why.into()))))
    }

    pub async fn databases(&self) -> Result<Vec<String>> {
        let mut names = self.client.list_database_names().authorized_databases(true).await?;
        names.retain(|n| !matches!(n.as_str(), "admin" | "local" | "config"));
        names.sort();
        Ok(names)
    }

    pub async fn tables(&self) -> Result<Vec<TableInfo>> {
        let database = self.client.database(&self.database);
        let found: Vec<_> = database.list_collections().await?.try_collect().await?;
        let mut out = vec![];
        for c in found.into_iter().filter(|c| !c.name.starts_with("system.")) {
            let view = c.collection_type == CollectionType::View;
            let about = if view {
                None
            } else {
                let documents = database.collection::<Document>(&c.name);
                let count = documents.estimated_document_count();
                count.max_time(Duration::from_secs(5)).await.ok().and_then(|n| i64::try_from(n).ok())
            };
            out.push(TableInfo { schema: None, name: c.name, view, about });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub async fn browse(&self, look: &Look) -> Result<Page> {
        let (documents, locked) = self.read_from(&look.table).await?;
        // Collections have no list of fields, so a few documents have to tell.
        let mut fields = sample(&documents).await?;
        let mut sort = Document::new();
        for by in &look.sort {
            check_name(&by.field, true)?;
            sort.insert(&by.field, if by.down { -1 } else { 1 });
        }
        if !sort.contains_key("_id") {
            sort.insert("_id", 1);
        }
        let limit = look.limit();
        let mut found: Vec<RawDocumentBuf> = documents
            .find(matching(look, &fields)?)
            .sort(sort)
            .skip(look.offset as u64)
            .limit(limit as i64 + 1)
            .max_time(Duration::from_secs(20))
            .await?
            .try_collect()
            .await?;
        let more = found.len() > limit;
        found.truncate(limit);
        let decoded = found.iter().map(decode).collect::<Result<Vec<_>>>()?;
        for document in &decoded {
            learn(&mut fields, document);
        }
        let mut rows = vec![];
        for (raw, document) in found.iter().zip(&decoded) {
            let cells = fields.iter().map(|f| cell(document.get(&f.name), look.full)).collect();
            // Views may have no `_id`.
            let key = if document.contains_key("_id") { vec![key(raw)?] } else { vec![] };
            rows.push(PageRow { key, cells });
        }
        Ok(Page { fields, rows, more, locked: locked.map(|e| e.to_string()) })
    }

    pub async fn count(&self, look: &Look) -> Result<Count> {
        let (documents, _) = self.read_from(&look.table).await?;
        let fields = if look.search.trim().is_empty() { vec![] } else { sample(&documents).await? };
        let count = documents
            .count_documents(matching(look, &fields)?)
            .limit(MAX_COUNT as u64 + 1)
            .max_time(Duration::from_secs(5))
            .await?;
        Ok(Count::new(count as i64))
    }

    pub async fn preview(&mut self, change: &Change) -> Result<Vec<RowChange>> {
        let documents = self.documents(change).await?;
        match &change.action {
            Action::Update { filter, set } => {
                let set = values(set)?;
                let mut out = vec![];
                for before in find(&documents, filter).await? {
                    let mut after = decode(&before)?;
                    for (path, value) in &set {
                        put(&mut after, path, value)?;
                    }
                    let after = encode(&after)?;
                    if after != before {
                        out.push(RowChange {
                            key: vec![key(&before)?],
                            before: Some(image(&before)),
                            after: Some(image(&after)),
                        });
                    }
                }
                Ok(out)
            }
            Action::Edit { rows } => {
                let keys: Vec<_> = rows.iter().map(|r| r.key.clone()).collect();
                let found = find(&documents, &Filter::Keys(keys)).await?;
                let mut found =
                    found.into_iter().map(|d| Ok((vec![key(&d)?], d))).collect::<Result<HashMap<_, _>>>()?;
                let mut out = vec![];
                for edit in rows {
                    let Some(before) = found.remove(&edit.key) else {
                        return Err(Error::Conflict(vec![edit.key.clone()]));
                    };
                    let mut after = decode(&before)?;
                    for (path, value) in values(&edit.set)? {
                        let value = same_kind(at(&after, &path), value);
                        put(&mut after, &path, &value)?;
                    }
                    let after = encode(&after)?;
                    if after != before {
                        out.push(RowChange {
                            key: edit.key.clone(),
                            before: Some(image(&before)),
                            after: Some(image(&after)),
                        });
                    }
                }
                Ok(out)
            }
            Action::Delete { filter } => find(&documents, filter)
                .await?
                .iter()
                .map(|d| Ok(RowChange { key: vec![key(d)?], before: Some(image(d)), after: None }))
                .collect(),
            Action::Insert { rows } => rows
                .iter()
                .map(|row| {
                    let mut new = Document::new();
                    // The `_id` is settled now, so the approved document is the stored one.
                    new.insert("_id", bson::oid::ObjectId::new());
                    for (name, value) in row {
                        check_name(name, false)?;
                        new.insert(name, to_bson(value)?);
                    }
                    let new = encode(&new)?;
                    Ok(RowChange { key: vec![key(&new)?], before: None, after: Some(image(&new)) })
                })
                .collect(),
        }
    }

    pub async fn about(&mut self, collection: Option<&str>) -> Result<About> {
        let database = self.client.database(&self.database);
        let number = |d: &Document, name: &str| match d.get(name) {
            Some(Bson::Int32(n)) => Some(i64::from(*n)),
            Some(Bson::Int64(n)) => Some(*n),
            #[expect(clippy::cast_possible_truncation)]
            Some(Bson::Double(n)) => Some(*n as i64),
            _ => None,
        };
        let mut about = About::default();
        if let Some(name) = collection {
            let stats = database.run_command(doc! { "collStats": name }).await;
            // A view has none.
            about.add("Kind", Some(if stats.is_ok() { "Collection" } else { "View" }.into()));
            if let Ok(d) = stats {
                about.add("Size of the documents", number(&d, "size").map(size));
                about.add("Size on disk", number(&d, "storageSize").map(size));
                about.add("Size of the indexes", number(&d, "totalIndexSize").map(size));
                about.add("Indexes", number(&d, "nindexes").map(|n| n.to_string()));
                let indexes: Vec<_> =
                    database.collection::<Document>(name).list_indexes().await?.try_collect().await?;
                about.indexes = indexes.into_iter().map(index).collect();
            }
            // Documents say for themselves what is in them, so a few recent ones have to tell.
            let fields = sample(&database.collection(name)).await?;
            about.columns = fields
                .into_iter()
                .map(|f| ColumnInfo {
                    name: f.name,
                    kind: f.kind,
                    key: f.key,
                    can_be_empty: f.can_be_empty,
                    default: None,
                    computed: None,
                    counts: false,
                    comment: None,
                })
                .collect();
        } else {
            let server = database.run_command(doc! { "buildInfo": 1 }).await?;
            about.add("Server", server.get_str("version").ok().map(|v| format!("MongoDB {v}")));
            let d = database.run_command(doc! { "dbStats": 1 }).await?;
            about.add("Size of the documents", number(&d, "dataSize").map(size));
            about.add("Size on disk", number(&d, "storageSize").map(size));
            about.add("Size of the indexes", number(&d, "indexSize").map(size));
        }
        Ok(about)
    }

    pub async fn apply(&mut self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let documents = self.documents(&entry.change).await?;
        let mut session = self.begin().await?;
        let result = write(&documents, &mut session, &entry.rows, Direction::Forward, &entry.change).await;
        let result = result.and_then(|()| journal.save(&entry));
        finish(&mut session, result, journal, &entry, None).await?;
        journal.settle(&mut entry, State::Applied)?;
        Ok(entry)
    }

    pub async fn undo(&mut self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let previous = entry.clone();
        let documents = self.documents(&entry.change).await?;
        let mut session = self.begin().await?;
        let result = write(&documents, &mut session, &entry.rows, Direction::Back, &entry.change).await;
        entry.state = State::Undoing;
        let result = result.and_then(|()| journal.save(&entry));
        finish(&mut session, result, journal, &entry, Some(&previous)).await?;
        journal.settle(&mut entry, State::Undone)?;
        Ok(entry)
    }

    async fn begin(&self) -> Result<ClientSession> {
        let mut session = self.client.start_session().await?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await?;
        Ok(session)
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Forward,
    Back,
}

/// Moves every document from one recorded state to the other, inside the
/// session's transaction, and checks both ends byte for byte.
async fn write(
    documents: &Documents,
    session: &mut ClientSession,
    rows: &[RowChange],
    direction: Direction,
    change: &Change,
) -> Result<()> {
    let from = |r: &RowChange| match direction {
        Direction::Forward => r.before.clone(),
        Direction::Back => r.after.clone(),
    };
    let to = |r: &RowChange| match direction {
        Direction::Forward => r.after.clone(),
        Direction::Back => r.before.clone(),
    };
    let expected: Vec<_> = rows.iter().map(from).collect();
    let wanted: Vec<_> = rows.iter().map(to).collect();

    let now = current(documents, session, rows).await?;
    expect_unchanged(
        rows.iter().zip(expected.iter().zip(&now)).map(|(r, (e, n))| (r, e.as_ref(), n.as_ref())),
    )?;

    let failed = |e: mongodb::error::Error| {
        // Another writer got there first, inside the time this took.
        if e.contains_label(TRANSIENT_TRANSACTION_ERROR) {
            Error::Conflict(rows.iter().map(|r| r.key.clone()).collect())
        } else {
            e.into()
        }
    };
    match (&change.action, direction) {
        (Action::Update { set, .. }, Direction::Forward) => {
            let set: Document = values(set)?.into_iter().collect();
            documents
                .update_many(by_id(rows)?, doc! { "$set": set })
                .session(&mut *session)
                .await
                .map_err(failed)?;
        }
        (Action::Edit { .. }, Direction::Forward) => {
            for (row, after) in rows.iter().zip(&wanted) {
                let Some(after) = after else { return Err(Error::ResultDiffers) };
                let after = decode(&bytes(after)?)?;
                let mut set = Document::new();
                for path in change.action.asked(&row.key) {
                    set.insert(path, at(&after, path).cloned().ok_or(Error::ResultDiffers)?);
                }
                documents
                    .update_one(by_id(std::slice::from_ref(row))?, doc! { "$set": set })
                    .session(&mut *session)
                    .await
                    .map_err(failed)?;
            }
        }
        (Action::Update { .. } | Action::Edit { .. }, Direction::Back) => {
            for (row, before) in rows.iter().zip(&wanted) {
                let Some(before) = before else { return Err(Error::ResultDiffers) };
                documents
                    .replace_one(by_id(std::slice::from_ref(row))?, bytes(before)?)
                    .session(&mut *session)
                    .await
                    .map_err(failed)?;
            }
        }
        (Action::Delete { .. }, Direction::Forward) | (Action::Insert { .. }, Direction::Back) => {
            documents.delete_many(by_id(rows)?).session(&mut *session).await.map_err(failed)?;
        }
        (Action::Delete { .. }, Direction::Back) | (Action::Insert { .. }, Direction::Forward) => {
            let new = wanted.iter().flatten().map(bytes).collect::<Result<Vec<_>>>()?;
            documents.insert_many(new).session(&mut *session).await.map_err(failed)?;
        }
    }
    if current(documents, session, rows).await? != wanted {
        return Err(Error::ResultDiffers);
    }
    Ok(())
}

/// Commits if everything went well, otherwise rolls back.
async fn finish(
    session: &mut ClientSession,
    result: Result<()>,
    journal: &Journal,
    entry: &Entry,
    previous: Option<&Entry>,
) -> Result<()> {
    if let Err(e) = result {
        let _ = session.abort_transaction().await;
        return Err(e);
    }
    let mut tries = 0;
    let e = loop {
        match session.commit_transaction().await {
            Ok(()) => return Ok(()),
            // Committing again is safe: the server knows if it already happened.
            Err(e) if e.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) && tries < 3 => tries += 1,
            Err(e) => break e,
        }
    };
    if e.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        return Err(Error::Unclear(e.to_string()));
    }
    match previous {
        Some(previous) => journal.save(previous)?,
        None => journal.discard(entry.id),
    }
    Err(e.into())
}

fn tests(conditions: &[Condition]) -> Result<Vec<Document>> {
    let mut query = vec![];
    for c in conditions {
        check_name(&c.field, true)?;
        // Values always sit under an operator, so they can't add their own.
        let test = match &c.is {
            Test::Equal(v) => doc! { "$eq": to_bson(v)? },
            Test::NotEqual(v) => doc! { "$ne": to_bson(v)? },
            Test::Less(v) => doc! { "$lt": to_bson(v)? },
            Test::LessOrEqual(v) => doc! { "$lte": to_bson(v)? },
            Test::Greater(v) => doc! { "$gt": to_bson(v)? },
            Test::GreaterOrEqual(v) => doc! { "$gte": to_bson(v)? },
            Test::Contains(part) => has_text(part),
            Test::Empty => doc! { "$eq": null },
            Test::NotEmpty => doc! { "$ne": null },
        };
        query.push(doc! { &c.field: test });
    }
    Ok(query)
}

async fn find(documents: &Documents, filter: &Filter) -> Result<Vec<RawDocumentBuf>> {
    let query = match filter {
        Filter::Where(conditions) if !conditions.is_empty() => doc! { "$and": tests(conditions)? },
        Filter::Keys(keys) => has_id(keys.iter().flatten())?,
        _ => doc! {},
    };
    let found: Vec<_> = documents
        .find(query)
        .sort(doc! { "_id": 1 })
        .limit(MAX_ROWS as i64 + 1)
        .max_time(Duration::from_secs(60))
        .await?
        .try_collect()
        .await?;
    if found.len() > MAX_ROWS { Err(Error::TooManyRows(MAX_ROWS)) } else { Ok(found) }
}

/// Each document as it is now, in the order of `rows`.
async fn current(
    documents: &Documents,
    session: &mut ClientSession,
    rows: &[RowChange],
) -> Result<Vec<Option<Image>>> {
    let mut cursor = documents.find(by_id(rows)?).session(&mut *session).await?;
    let mut found = HashMap::new();
    while let Some(document) = cursor.next(&mut *session).await.transpose()? {
        found.insert(key(&document)?, image(&document));
    }
    Ok(rows.iter().map(|r| r.key.first().and_then(|k| found.remove(k))).collect())
}

fn by_id(rows: &[RowChange]) -> Result<Document> {
    has_id(rows.iter().flat_map(|r| &r.key))
}

fn has_id<'a>(keys: impl Iterator<Item = &'a String>) -> Result<Document> {
    let mut ids = vec![];
    for key in keys {
        ids.push(decode(&document(key)?)?.remove("_id").ok_or_else(broken)?);
    }
    Ok(doc! { "_id": { "$in": ids } })
}

/// The `_id` alone, in the same exact form as whole documents.
fn key(document: &RawDocumentBuf) -> Result<String> {
    let id = decode(document)?.remove("_id").ok_or_else(broken)?;
    Ok(hex(encode(&doc! { "_id": id })?.as_bytes()))
}

fn values(set: &BTreeMap<String, Value>) -> Result<Vec<(String, Bson)>> {
    set.iter()
        .map(|(path, value)| {
            check_name(path, true)?;
            if path == "_id" || path.starts_with("_id.") {
                return Err(Error::Unsupported("_id".into(), "it identifies the document".into()));
            }
            Ok((path.clone(), to_bson(value)?))
        })
        .collect()
}

fn check_name(name: &str, dots: bool) -> Result<()> {
    let odd = |part: &str| part.is_empty() || part.starts_with('$') || part.contains('\0');
    if name.split('.').any(odd) || (!dots && name.contains('.')) {
        return Err(Error::BadChange(format!("“{name}” is not a usable field name")));
    }
    Ok(())
}

fn at<'a>(document: &'a Document, path: &str) -> Option<&'a Bson> {
    match path.split_once('.') {
        None => document.get(path),
        Some((first, rest)) => at(document.get_document(first).ok()?, rest),
    }
}

/// Keeps the kind of number a field already has. Typing 5 over 4.5 should not
/// turn a decimal number into a whole one.
fn same_kind(old: Option<&Bson>, new: Bson) -> Bson {
    match (old, &new) {
        (Some(Bson::Double(_)), Bson::Int32(n)) => Bson::Double(f64::from(*n)),
        (Some(Bson::Int64(_)), Bson::Int32(n)) => Bson::Int64(i64::from(*n)),
        (Some(Bson::Decimal128(_)), Bson::Int32(_) | Bson::Int64(_) | Bson::Double(_)) => {
            new.to_string().parse().map_or(new, Bson::Decimal128)
        }
        _ => new,
    }
}

fn index(index: mongodb::IndexModel) -> IndexInfo {
    let options = index.options.unwrap_or_default();
    let name = options.name.unwrap_or_default();
    let primary = name == "_id_";
    IndexInfo {
        name,
        columns: index.keys.keys().cloned().collect(),
        unique: primary || options.unique == Some(true),
        primary,
        only: options.partial_filter_expression.map(|d| Bson::Document(d).into_relaxed_extjson().to_string()),
    }
}

/// The fields of the newest documents.
async fn sample(documents: &Documents) -> Result<Vec<Field>> {
    let found: Vec<RawDocumentBuf> = documents
        .find(doc! {})
        .sort(doc! { "_id": -1 })
        .limit(50)
        .max_time(Duration::from_secs(10))
        .await?
        .try_collect()
        .await?;
    let mut fields = vec![];
    for document in &found {
        learn(&mut fields, &decode(document)?);
    }
    Ok(fields)
}

fn learn(fields: &mut Vec<Field>, document: &Document) {
    for (name, value) in document {
        let kind = kind(value);
        match fields.iter_mut().find(|f| &f.name == name) {
            Some(field) if field.kind == "null" => field.kind = kind.into(),
            Some(field) if field.kind != kind && kind != "null" => field.kind = "mixed".into(),
            Some(_) => {}
            None => {
                let id = name == "_id";
                let field = Field {
                    name: name.clone(),
                    kind: kind.into(),
                    key: id,
                    can_be_empty: !id,
                    has_default: id,
                    // A name with dots or a dollar sign would be read as a path.
                    generated: id || check_name(name, false).is_err(),
                    text: false,
                    ordered: true,
                    choices: vec![],
                    points_to: None,
                };
                fields.insert(if id { 0 } else { fields.len() }, field);
            }
        }
    }
}

fn kind(value: &Bson) -> &'static str {
    match value {
        Bson::Double(_) => "double",
        Bson::String(_) => "string",
        Bson::Array(_) => "array",
        Bson::Document(_) => "object",
        Bson::Boolean(_) => "bool",
        Bson::Null => "null",
        Bson::Int32(_) => "int",
        Bson::Int64(_) => "long",
        Bson::DateTime(_) => "date",
        Bson::ObjectId(_) => "objectId",
        Bson::Decimal128(_) => "decimal",
        Bson::Binary(_) => "binary",
        _ => "other",
    }
}

fn cell(value: Option<&Bson>, full: bool) -> Cell {
    match value {
        None | Some(Bson::Null) => Cell::new(None, false, full),
        Some(Bson::String(text)) => Cell::new(Some(text.clone()), false, full),
        Some(other) => Cell::new(Some(other.clone().into_relaxed_extjson().to_string()), true, full),
    }
}

/// The fields of a stored document.
pub(crate) fn cells(hex: &str) -> Result<Vec<(String, Cell)>> {
    let document = decode(&document(hex)?)?;
    Ok(document.iter().map(|(name, value)| (name.clone(), cell(Some(value), true))).collect())
}

/// The query for what someone is looking at.
fn matching(look: &Look, fields: &[Field]) -> Result<Document> {
    let mut all = vec![];
    let tests = tests(&look.conditions)?;
    if !tests.is_empty() {
        all.push(if look.any {
            doc! { "$or": tests }
        } else {
            doc! { "$and": tests }
        });
    }
    let search = look.search.trim();
    if !search.is_empty() {
        let mut any: Vec<_> = fields
            .iter()
            .filter(|f| !f.generated && matches!(f.kind.as_str(), "string" | "mixed"))
            .map(|f| doc! { &f.name: has_text(search) })
            .collect();
        if let Ok(number) = search.parse::<f64>() {
            any.extend(
                fields
                    .iter()
                    .filter(|f| matches!(f.kind.as_str(), "int" | "long" | "double" | "decimal" | "mixed"))
                    .map(|f| doc! { &f.name: number }),
            );
        }
        if let Ok(id) = search.parse::<bson::oid::ObjectId>() {
            any.extend(fields.iter().filter(|f| f.kind == "objectId").map(|f| doc! { &f.name: id }));
        }
        // No field could have it, so nothing may be found.
        all.push(if any.is_empty() {
            doc! { "_id": { "$in": [] } }
        } else {
            doc! { "$or": any }
        });
    }
    if let Some(keys) = &look.keys {
        all.push(has_id(keys.iter().flatten())?);
    }
    Ok(if all.is_empty() {
        doc! {}
    } else {
        doc! { "$and": all }
    })
}

/// Compares plain text, so no character has a special meaning.
fn has_text(part: &str) -> Document {
    let mut safe = String::new();
    for c in part.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() {
            safe.push('\\');
        }
        safe.push(c);
    }
    doc! { "$regex": safe, "$options": "i" }
}

/// Does to a document what `$set` will do, so the preview shows the real result.
fn put(document: &mut Document, path: &str, value: &Bson) -> Result<()> {
    match path.split_once('.') {
        None => {
            document.insert(path, value.clone());
            Ok(())
        }
        Some((first, rest)) => {
            let inner = document.entry(first.into()).or_insert_with(|| Bson::Document(doc! {}));
            match inner {
                Bson::Document(inner) => put(inner, rest, value),
                _ => Err(Error::Unsupported(
                    format!("field {path}"),
                    format!("{first} holds a list or a plain value in at least one document"),
                )),
            }
        }
    }
}

/// Accepts plain JSON plus forms like `{"$oid": "…"}` and `{"$date": "…"}`.
fn to_bson(value: &Value) -> Result<Bson> {
    Bson::try_from(value.clone()).map_err(|e| Error::BadChange(e.to_string()))
}

fn decode(document: &RawDocumentBuf) -> Result<Document> {
    document.to_document().map_err(|e| Error::Database(e.to_string()))
}

fn encode(document: &Document) -> Result<RawDocumentBuf> {
    RawDocumentBuf::from_document(document).map_err(|e| Error::BadChange(e.to_string()))
}

fn image(document: &RawDocumentBuf) -> Image {
    Image::Document(hex(document.as_bytes()))
}

fn bytes(image: &Image) -> Result<RawDocumentBuf> {
    match image {
        Image::Document(text) => self::document(text),
        Image::Row(_) | Image::Stored(_) => Err(broken()),
    }
}

fn document(text: &str) -> Result<RawDocumentBuf> {
    let bytes = unhex(&format!("0x{text}")).ok_or_else(broken)?;
    RawDocumentBuf::from_bytes(bytes).map_err(|_| broken())
}

fn broken() -> Error {
    Error::Journal(std::io::Error::new(std::io::ErrorKind::InvalidData, "a stored document is damaged"))
}

async fn parse(link: impl AsRef<str>) -> Result<ClientOptions> {
    let link = link.as_ref();
    ClientOptions::parse(link).await.map_err(|e| match e.kind.as_ref() {
        ErrorKind::InvalidArgument { message, .. } => Error::BadLink(message.clone()),
        // Only mongodb+srv links are looked up this early.
        ErrorKind::DnsResolve { message, .. } => {
            let rest = link.split_once("://").map_or("", |(_, rest)| rest);
            let place = rest.split(['/', '?']).next().unwrap_or_default();
            let place = place.rsplit('@').next().unwrap_or_default();
            let slow = message.contains("timed out");
            Error::Unreachable(place.into(), if slow { Why::Slow } else { Why::NoSuchHost })
        }
        _ => e.into(),
    })
}

/// Finds the useful part of what the driver says when it can't connect. It
/// keeps the first error only as text, inside a list of all servers.
fn explain(e: mongodb::error::Error, hosts: &str) -> Error {
    let unreachable = |why| Error::Unreachable(hosts.into(), why);
    let text = e.to_string();
    if let Some((_, why)) = text.split_once("invalid peer certificate: ") {
        let why = why.split([',', '}', '"']).next().unwrap_or_default().trim();
        return Error::NotTrusted(hosts.into(), why.into());
    }
    match e.kind.as_ref() {
        ErrorKind::Io(e) => return unreachable(e.as_ref().into()),
        ErrorKind::ServerSelection { .. }
        | ErrorKind::ConnectionPoolCleared { .. }
        | ErrorKind::ProxyConnect { .. }
        | ErrorKind::DnsResolve { .. } => {}
        _ => return e.into(),
    }
    // The text itself starts with "Server selection timeout", which says nothing.
    let inner = text.split_once("Error: ").map_or("", |(_, inner)| inner);
    let inner = inner.split(", labels:").next().unwrap_or_default();
    let has = |parts: &[&str]| parts.iter().any(|p| inner.contains(p));
    if let Some((_, alert)) = inner.split_once("received fatal alert: ") {
        let alert = alert.split([',', '}', '"', ' ']).next().unwrap_or_default();
        return Error::SslRefused(hosts.into(), format!("received fatal alert: {alert}"));
    }
    unreachable(if has(&["failed to lookup address", "No such host", "os error 11001"]) {
        Why::NoSuchHost
    } else if has(&["refused"]) {
        Why::Refused
    } else if has(&["No route to host", "unreachable"]) {
        Why::NoRoute
    } else if has(&["reset", "closed", "end of file", "eof", "Broken pipe"]) {
        Why::HungUp
    } else if has(&["corrupt message", "invalid reply", "InvalidContentType"]) {
        Why::Strange
    } else {
        Why::Slow
    })
}

/// Every server a link names, for testing SSL on its own.
pub(crate) async fn servers(to: &Connection) -> Result<Vec<(String, u16)>> {
    let link = to.link.text();
    let ssh = matches!(to.place, Place::Ssh { .. });
    if ssh && link.starts_with("mongodb+srv://") {
        return Err(Error::BadLink("mongodb+srv links don't work behind SSH".into()));
    }
    let servers: Vec<_> = parse(link)
        .await?
        .hosts
        .into_iter()
        .filter_map(|host| match host {
            ServerAddress::Tcp { host, port } => Some((host, port.unwrap_or(27017))),
            _ => None,
        })
        .collect();
    if servers.is_empty() || (ssh && servers.len() > 1) {
        return Err(Error::BadLink("behind SSH, it must name exactly one server".into()));
    }
    Ok(servers)
}

/// Puts a separately given password into the link, where the driver wants it.
fn with_password(to: &Connection) -> Result<String> {
    let link = to.link.text();
    let Some(password) = &to.password else { return Ok(link.to_owned()) };
    let (scheme, rest) = link.split_once("://").ok_or(Error::UnknownLink)?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let Some((user, _)) = rest[..end].rsplit_once('@') else {
        return Err(Error::BadLink(
            "a password needs a user name, like mongodb://name@server/database".into(),
        ));
    };
    let user = user.split(':').next().unwrap_or_default();
    let mut safe = String::new();
    for b in password.text().bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => safe.push(b.into()),
            _ => safe += &format!("%{b:02X}"),
        }
    }
    let at = rest[..end].rfind('@').unwrap_or_default();
    Ok(format!("{scheme}://{user}:{safe}{}", &rest[at..]))
}

fn tls(ssl: &Ssl, key_file: &mut Option<tempfile::NamedTempFile>) -> Result<Tls> {
    // Reads every file, so that problems are reported in the same clear way.
    ssl::config(ssl)?;
    let mut cert = ssl.cert.as_deref().map(expand);
    if let (Some(path), Some(key)) = (&cert, &ssl.key) {
        // The driver only takes both in one file. Only this user can read it,
        // and it is deleted when the connection closes.
        let mut both = std::fs::read(path)?;
        both.push(b'\n');
        both.extend(std::fs::read(expand(key))?);
        let mut file = tempfile::NamedTempFile::new()?;
        std::io::Write::write_all(&mut file, &both)?;
        cert = Some(file.path().to_owned());
        *key_file = Some(file);
    }
    Ok(Tls::Enabled(
        TlsOptions::builder()
            .allow_invalid_certificates(!ssl.check)
            .ca_file_path(ssl.ca.as_deref().map(expand))
            .cert_key_file_path(cert)
            .build(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_the_password_in_the_link() {
        let link = |l: &str| {
            with_password(&Connection {
                link: l.into(),
                password: Some("p@s/s:%".into()),
                place: Place::Local,
            })
        };
        assert_eq!(link("mongodb://me@db/shop").unwrap(), "mongodb://me:p%40s%2Fs%3A%25@db/shop");
        assert_eq!(link("mongodb://me:old@a,b?x=y@z").unwrap(), "mongodb://me:p%40s%2Fs%3A%25@a,b?x=y@z");
        assert!(matches!(link("mongodb://db/shop?x=a@b"), Err(Error::BadLink(_))));
    }
}
