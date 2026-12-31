// What the SQL editor suggests. Run with: node --test crates/pairbase-app/tests/complete.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

vm.runInThisContext(readFileSync(new URL('../ui/complete.js', import.meta.url), 'utf8'));

const columns = (...names) => names.map((name, i) => ({ name, kind: i ? 'text' : 'int', key: !i }));
const schema = {
  tables: [
    { schema: null, name: 'Users', view: false, columns: columns('id', 'email', 'createdAt', 'order') },
    { schema: null, name: 'orders', view: false, columns: columns('id', 'user_id', 'status', 'total') },
    { schema: null, name: 'big_orders', view: true, columns: columns('id', 'total') },
    { schema: 'audit', name: 'log', view: false, columns: columns('id', 'action') },
  ],
  links: [{ from: 1, to: 0, columns: ['user_id'], theirs: ['id'] }],
};
const ALL = ['PostgreSQL', 'MySQL', 'MariaDB', 'SQLite'];
/** `|` is the cursor. */
const ask = (text, type = 'MySQL', here) =>
  sqlHelp.complete(text.replace('|', ''), text.indexOf('|'), type, schema, here);
const labels = (text, type, here) => ask(text, type, here)?.items.map(i => i.label) ?? [];
/** The text after the suggestion called `label` was picked. */
const pick = (text, label, type) => {
  const found = ask(text, type), item = found.items.find(i => i.label == label), sql = text.replace('|', '');
  assert.ok(item, `${label} isn't in ${found.items.map(i => i.label)}`);
  const start = sql.slice(0, found.from) + item.text, at = start.length - (item.back || 0);
  const all = start + sql.slice(found.to);
  return all.slice(0, at) + '|' + all.slice(at);
};
const has = (text, wanted, type) => {
  const l = labels(text, type);
  for (const w of [wanted].flat()) assert.ok(l.includes(w), `${type || ''} ${text}: no ${w} in ${l}`);
};
const lacks = (text, unwanted, type) => {
  const l = labels(text, type);
  for (const w of [unwanted].flat()) assert.ok(!l.includes(w), `${type || ''} ${text}: ${w} in ${l}`);
};

test('starts with what a statement starts with', () => {
  for (const type of ALL) assert.equal(labels('SEL|', type)[0], 'SELECT');
  assert.equal(labels('SELECT 1; sel|')[0], 'select');
  has('|', ['SHOW TABLES', 'DESCRIBE'], 'MySQL');
  lacks('|', ['SHOW TABLES', 'DESCRIBE', 'TRUNCATE TABLE'], 'SQLite');
  has('|', 'EXPLAIN QUERY PLAN', 'SQLite');
});

test('suggests tables where a table goes', () => {
  for (const type of ALL)
    for (const text of ['SELECT * FROM |', 'SELECT * FROM orders JOIN |', 'INSERT INTO |', 'UPDATE |', 'DROP TABLE |', 'SELECT * FROM orders, |']) {
      const found = ask(text, type);
      assert.ok(found?.eager, text);
      has(text, ['Users', 'orders', 'big_orders', 'audit.log'], type);
      lacks(text, ['email', 'COUNT()'], type);
    }
  assert.equal(labels('SELECT * FROM ord|')[0], 'orders');
  has('SELECT * FROM audit.|', 'log');
  lacks('SELECT * FROM audit.|', 'orders');
});

test('suggests the columns of the tables in the query', () => {
  assert.equal(labels('SELECT em| FROM Users')[0], 'email');
  lacks('SELECT | FROM Users', 'status');
  has('SELECT * FROM Users WHERE |', ['id', 'email', 'COUNT()', 'NOT']);
  has('SELECT u.| FROM Users u', ['id', 'email']);
  lacks('SELECT u.| FROM Users u JOIN orders o ON 1=1', 'status');
  has('SELECT * FROM audit.log WHERE |', 'action');
  has('UPDATE orders SET |', 'status');
  has("UPDATE orders SET status = 'a', to|", 'total');
  has('DELETE FROM orders WHERE st|', 'status');
  has('SELECT * FROM orders ORDER BY |', 'total');
  has('SELECT status, COUNT(*) AS amount FROM orders GROUP BY status ORDER BY am|', 'amount');
  has('CREATE INDEX a ON orders (|', 'user_id');
  has('ALTER TABLE orders DROP COLUMN |', 'status');
  assert.deepEqual(labels('INSERT INTO orders (id, |)').slice(0, 3), ['user_id', 'status', 'total']);
});

test('tells columns with the same name apart', () => {
  const text = 'SELECT | FROM Users u JOIN orders o ON o.user_id = u.id';
  has(text, ['u.id', 'o.id', 'email', 'status']);
  lacks(text, 'id');
});

test('joins along foreign keys', () => {
  assert.equal(labels('SELECT * FROM Users u JOIN orders o ON |')[0], 'o.user_id = u.id');
  assert.equal(labels('SELECT * FROM orders o JOIN Users u ON |')[0], 'u.id = o.user_id');
});

test('looks into subqueries and WITH', () => {
  has('SELECT x.| FROM (SELECT id, total * 2 AS twice FROM orders) x', ['id', 'twice']);
  has('WITH recent AS (SELECT * FROM orders) SELECT * FROM |', 'recent');
  has('WITH recent AS (SELECT * FROM orders) SELECT | FROM recent', 'status');
  has('SELECT * FROM Users u WHERE EXISTS (SELECT 1 FROM orders o WHERE o.user_id = u.|)', 'email');
  lacks('SELECT * FROM Users WHERE id IN (SELECT | FROM orders)', 'email');
  lacks('SELECT id FROM Users UNION SELECT | FROM orders', 'email');
});

test('knows what follows', () => {
  assert.equal(labels('SELECT * fr|')[0], 'from');
  assert.equal(labels('SELECT * FROM orders WH|')[0], 'WHERE');
  assert.equal(labels('SELECT * FROM orders WHERE id = 1 A|')[0], 'AND');
  has('SELECT * FROM orders GROUP |', 'BY');
  has('SELECT * FROM orders WHERE status IS |', 'NOT NULL');
  has('UPDATE orders s|', 'set');
  has('INSERT INTO orders (id) V|', 'VALUES');
  has('SELECT * FROM orders ORDER BY id D|', 'DESC');
  lacks('SELECT * FROM orders WHERE id = 1 |', 'email');
});

test('only offers what the database has', () => {
  has('SELECT * FROM orders f|', 'full join', 'PostgreSQL');
  lacks('SELECT * FROM orders f|', 'full join', 'MySQL');
  has('SELECT * FROM orders WHERE status il|', 'ilike', 'PostgreSQL');
  for (const type of ['MySQL', 'SQLite']) lacks('SELECT * FROM orders WHERE status il|', 'ilike', type);
  has('SELECT DATE_F|', 'DATE_FORMAT()', 'MySQL');
  has('SELECT DATE_T|', 'DATE_TRUNC()', 'PostgreSQL');
  lacks('SELECT DATE_|', ['DATE_TRUNC()', 'DATE_FORMAT()'], 'SQLite');
  has('SELECT STRF|', 'STRFTIME()', 'SQLite');
  for (const type of ['PostgreSQL', 'SQLite', 'MariaDB']) has('DELETE FROM orders WHERE id = 1 RET|', 'RETURNING', type);
  lacks('DELETE FROM orders WHERE id = 1 RET|', 'RETURNING', 'MySQL');
  has('CREATE TABLE a (id |', 'jsonb', 'PostgreSQL');
  has('CREATE TABLE a (id |', 'datetime', 'MySQL');
  has('SELECT id::ti| FROM orders', 'timestamp', 'PostgreSQL');
});

test('quotes names by the rules of the database', () => {
  assert.equal(pick('SELECT * FROM us|', 'Users', 'MySQL'), 'SELECT * FROM Users|');
  assert.equal(pick('SELECT * FROM us|', 'Users', 'PostgreSQL'), 'SELECT * FROM "Users"|');
  assert.equal(pick('SELECT ord| FROM Users', 'order', 'MySQL'), 'SELECT `order`| FROM Users');
  assert.equal(pick('SELECT ord| FROM Users', 'order', 'SQLite'), 'SELECT "order"| FROM Users');
  assert.equal(pick('SELECT * FROM `us|` LIMIT 1', 'Users', 'MySQL'), 'SELECT * FROM `Users`| LIMIT 1');
  assert.equal(pick('SELECT "em| FROM "Users"', 'email', 'PostgreSQL'), 'SELECT "email"| FROM "Users"');
});

test('puts the cursor where typing goes on', () => {
  assert.equal(pick('SELECT cou| FROM orders', 'count()'), 'SELECT count(|) FROM orders');
  assert.equal(pick('SELECT COU|(id) FROM orders', 'COUNT()'), 'SELECT COUNT|(id) FROM orders');
  assert.equal(pick('SELECT NO| FROM orders', 'NOW()'), 'SELECT NOW()| FROM orders');
  assert.equal(pick('SELECT sta|tus FROM orders', 'status'), 'SELECT status| FROM orders');
});

test('stays quiet in text, comments, numbers and new names', () => {
  for (const type of ALL)
    for (const text of ["SELECT 'fr|", "SELECT 'a fr|om' FROM orders", '-- sel|', '/* sel| */', 'SELECT 10|', 'SELECT id AS st|', 'CREATE TABLE |', 'SELECT * FROM orders LIMIT |'])
      assert.equal(ask(text, type), null, `${type}: ${text}`);
  assert.equal(ask('SELECT "em|', 'MySQL'), null);
  assert.equal(ask('# sel|', 'MySQL'), null);
  assert.equal(ask('SELECT $$ fr|', 'PostgreSQL'), null);
});

test('uses the open table before there is a FROM', () => {
  assert.equal(labels('SELECT |', 'MySQL', { schema: null, name: 'orders' })[0], 'id');
  has('SELECT emai|', 'email');
});

test('never fails, whatever is half typed', () => {
  const texts = [
    "WITH a AS (SELECT u.id, COUNT(*) n FROM `Users` u LEFT JOIN orders o ON o.user_id = u.id WHERE u.email LIKE 'a%' GROUP BY u.id HAVING n > 1) SELECT * FROM a, (orders JOIN big_orders USING (id)) ORDER BY 1 DESC LIMIT 5;",
    "INSERT INTO orders (id, status) VALUES (1, 'a') ON DUPLICATE KEY UPDATE status = VALUES(status); SELECT )) ((",
    'CREATE TABLE a (id int PRIMARY KEY, b numeric(1, 2) NOT NULL, FOREIGN KEY (b) REFERENCES orders (id)); ALTER TABLE orders ADD COLUMN x int',
    'SELECT EXTRACT(YEAR FROM now()), CASE WHEN a THEN b END FROM [orders] WHERE a IS NOT DISTINCT FROM b AND x = ANY($1)',
  ];
  for (const type of ALL)
    for (const text of texts)
      for (let i = 0; i <= text.length; i++) {
        for (const sql of [text, text.slice(0, i)]) {
          const found = sqlHelp.complete(sql, i, type, schema);
          if (found) assert.ok(found.from <= i && i <= found.to && found.items.length);
        }
        sqlHelp.complete(text, i, type, null);
      }
});
