// The draft of a design, and the changes it takes. Run with: node --test crates/pairbase-app/tests/design.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

vm.runInThisContext(readFileSync(new URL('../ui/design.js', import.meta.url), 'utf8'));
const { fresh, drawn, steps, onlyNew, tidy, needs, fill, empty } = design;

const c = (name, kind, key = false) => ({ name, kind, key });
const map = () => ({
  tables: [
    { schema: 'public', name: 'customers', view: false, columns: [c('id', 'integer', true), c('name', 'text')] },
    { schema: 'public', name: 'orders', view: false, columns: [c('id', 'integer', true), c('customer_id', 'integer'), c('note', 'text')] },
  ],
  links: [{ name: 'orders_fk', from: 1, to: 0, columns: ['customer_id'], theirs: ['id'] }],
});
const old = (name, kind, more = {}) => ({
  cid: 'o:' + name, was: name, name, kind, def: '', req: false, key: false, old: { name, kind, def: '', req: false }, ...more,
});
const neu = (cid, name, kind, more = {}) => ({ cid, was: null, name, kind, def: '', req: false, key: false, ...more });
const orders = (cols, more = {}) => ({
  key: 'o:public|orders', was: { schema: 'public', name: 'orders' }, schema: 'public', name: 'orders', cols, ...more,
});
const made = (key, name, cols) => ({ key, was: null, schema: 'public', name, count: true, cols });
const asked = l => l.map(s => `${s.table} ${s.change.do}`);

test('an empty draft changes nothing', () => {
  const m = map(), now = drawn(m, fresh());
  assert.deepEqual(steps(m, fresh()), []);
  assert.deepEqual(now.links.map(l => [l.from, l.to, l.columns, l.theirs]), [[1, 0, ['customer_id'], ['id']]]);
  assert.deepEqual(now.tables.map(t => t.name), ['customers', 'orders']);
});

test('tables that link to each other are made first and linked after', () => {
  const Z = fresh(), m = map();
  Z.tables['n:1'] = made('n:1', 'a', [neu('n:2', 'id', 'bigint', { key: true }), neu('n:3', 'b_id', 'bigint')]);
  Z.tables['n:4'] = made('n:4', 'b', [neu('n:5', 'id', 'bigint', { key: true }), neu('n:6', 'a_id', 'bigint')]);
  Z.links.push({ from: 'n:1', col: 'n:3', to: 'n:4', tcol: 'n:5' }, { from: 'n:4', col: 'n:6', to: 'n:1', tcol: 'n:2', del: 'delete' });
  const l = steps(m, Z);
  assert.deepEqual(asked(l), ['a create_table', 'b create_table', 'a add_link', 'b add_link']);
  assert.equal(l[0].change.columns[0].counts, true);
  assert.equal(l[3].change.to.on_delete, 'delete');
  assert.ok(onlyNew(l));
  // SQLite takes them while the table is made
  const lite = steps(m, Z, true);
  assert.deepEqual(asked(lite), ['a create_table', 'b create_table']);
  assert.equal(lite[0].change.columns[1].to.table, 'b');
});

test('a link from a table that is there already needs a review', () => {
  const Z = fresh(), m = map();
  Z.tables['n:1'] = made('n:1', 'a', [neu('n:2', 'id', 'integer', { key: true })]);
  Z.links.push({ from: 'o:public|orders', col: 'o:note', to: 'n:1', tcol: 'n:2' });
  assert.deepEqual(asked(steps(m, Z)), ['a create_table', 'orders add_link']);
  assert.equal(onlyNew(steps(m, Z)), false);
  Z.links = [{ from: 'n:1', col: 'n:2', to: 'o:public|orders', tcol: 'o:id' }];
  assert.ok(onlyNew(steps(m, Z)));
});

test('edits go by the old table name, and the new one comes last', () => {
  const Z = fresh(), m = map();
  Z.tables['o:public|orders'] = orders([
    old('id', 'integer', { key: true }), old('customer_id', 'integer', { name: 'buyer', req: true }), neu('n:1', 'note', 'varchar(9)'), neu('n:2', 'helper', 'integer'),
  ], { name: 'sales', gone: ['note'] });
  Z.links.push({ from: 'o:public|orders', col: 'n:2', to: 'o:public|customers', tcol: 'o:id' }, { from: 'o:public|customers', col: 'o:name', to: 'o:public|orders', tcol: 'o:id' });
  const l = steps(m, Z);
  assert.deepEqual(asked(l), ['orders drop_column', 'orders change_column', 'orders add_column', 'orders add_column', 'orders add_link', 'customers add_link', 'orders rename_table']);
  assert.deepEqual(l[1].change, { do: 'change_column', column: 'customer_id', name: 'buyer', required: true });
  assert.equal(l[5].change.to.table, 'orders');
  assert.equal(onlyNew(l), false);
  const now = drawn(m, Z);
  assert.equal(now.tables[1].name, 'sales');
  assert.deepEqual(now.links[0].columns, ['buyer'], 'a link follows a renamed column');
});

test('links go first, and take nothing else with them', () => {
  const Z = fresh(), m = map();
  Z.cut.push({ key: 'o:public|orders', table: { schema: 'public', name: 'orders' }, name: 'orders_fk' });
  assert.deepEqual(steps(m, Z), [{ schema: 'public', table: 'orders', change: { do: 'drop_link', name: 'orders_fk' } }]);
  assert.equal(drawn(m, Z).links.length, 0);
});

test('tidying forgets edits that were taken back and links without an end', () => {
  const Z = fresh(), m = map();
  Z.tables['o:public|orders'] = orders([old('id', 'integer', { key: true }), old('customer_id', 'integer'), old('note', 'text')]);
  Z.links.push({ from: 'o:public|orders', col: 'n:9', to: 'o:public|customers', tcol: 'o:id' }, { from: 'n:7', col: 'n:8', to: 'o:public|customers', tcol: 'o:id' });
  tidy(m, Z);
  assert.deepEqual([Z.tables, Z.links], [{}, []]);
});

// What an AI tool sends, and the draft that comes of it
const known = () => ({ 'o:public|orders': orders([old('id', 'integer', { key: true }), old('customer_id', 'integer'), old('note', 'text')]) });
const step = (table, change) => ({ schema: null, table, change });

test('the design of an AI tool comes back out as the same changes', () => {
  const m = map(), list = [
    step('orders', { do: 'drop_column', column: 'note' }),
    step('orders', { do: 'change_column', column: 'customer_id', name: 'buyer', kind: null, required: true, default: null }),
    step('tags', { do: 'create_table', columns: [
      { name: 'id', kind: 'bigint', key: true, counts: true, required: false, default: null, to: null },
      { name: 'customer', kind: 'integer', key: false, counts: false, required: true, default: '0',
        to: { schema: null, table: 'customers', columns: ['id'], on_delete: 'delete' } }] }),
    step('orders', { do: 'add_column', name: 'tag', kind: 'bigint', required: false, default: null, to: null }),
    step('orders', { do: 'add_link', columns: ['tag'], to: { schema: null, table: 'tags', columns: ['id'], on_delete: 'empty' } }),
    step('orders', { do: 'rename_table', to: 'sales' }),
  ];
  assert.deepEqual(needs(m, list, true).map(t => t.name), ['orders']);
  const l = steps(m, fill(m, fresh(), list, known(), true));
  assert.deepEqual(asked(l), ['orders drop_column', 'orders change_column', 'tags create_table', 'orders add_column', 'tags add_link', 'orders add_link', 'orders rename_table']);
  assert.deepEqual(l[1].change, { do: 'change_column', column: 'customer_id', name: 'buyer', required: true });
  assert.deepEqual(l[2].change.columns.map(c => [c.counts, c.required, c.default]), [[true, false, null], [false, true, '0']]);
  assert.deepEqual([l[4].change.to.table, l[4].change.to.on_delete], ['customers', 'delete']);
  assert.deepEqual([l[5].change.to.table, l[5].change.to.on_delete], ['tags', 'empty']);
});

test('deleting a linked column takes its link along', () => {
  const m = map(), l = steps(m, fill(m, fresh(), [step('orders', { do: 'drop_column', column: 'customer_id' })], known(), true));
  assert.deepEqual(asked(l), ['orders drop_link', 'orders drop_column']);
  const only = steps(m, fill(m, fresh(), [step('orders', { do: 'drop_link', name: 'orders_fk' })], {}, true));
  assert.deepEqual(asked(only), ['orders drop_link']);
});

test('a design that does not fit is refused as a whole', () => {
  const m = map();
  for (const change of [{ do: 'drop_column', column: 'nope' }, { do: 'drop_link', name: 'nope' }, { do: 'add_index', name: 'i', columns: ['nope'] },
    { do: 'add_link', columns: ['note'], to: { table: 'nope', columns: ['id'] } }])
    assert.throws(() => fill(m, fresh(), [step('orders', change)], known(), true), Error, change.do);
  // The known tables are not touched, so it can be tried again
  const k = known();
  fill(m, fresh(), [step('orders', { do: 'rename_table', to: 'x' })], k, true);
  assert.equal(k['o:public|orders'].name, 'orders');
});

test('indexes follow their columns, and go with them', () => {
  const m = map(), list = [
    step('orders', { do: 'drop_index', name: 'old_idx' }),
    step('orders', { do: 'add_index', name: 'by_buyer', columns: ['customer_id', 'tag'], unique: true }),
    step('orders', { do: 'change_column', column: 'customer_id', name: 'buyer' }),
    step('orders', { do: 'add_column', name: 'tag', kind: 'text' }),
    step('orders', { do: 'rename_table', to: 'sales' }),
  ];
  const Z = fill(m, fresh(), list, known(), true), l = steps(m, Z);
  assert.deepEqual(asked(l), ['orders drop_index', 'orders change_column', 'orders add_column', 'orders add_index', 'orders rename_table']);
  assert.deepEqual(l[3].change, { do: 'add_index', name: 'by_buyer', columns: ['buyer', 'tag'], unique: true });
  assert.equal(onlyNew(l), false);
  // Without the new column there is nothing to index
  const e = Z.tables['o:public|orders'];
  e.cols = e.cols.filter(c => c.name != 'tag');
  tidy(m, Z);
  assert.deepEqual(asked(steps(m, Z)), ['orders drop_index', 'orders change_column', 'orders rename_table']);
});

test('an index alone marks its table, and one on a new table needs no review', () => {
  const m = map(), only = fill(m, fresh(), [step('orders', { do: 'add_index', name: 'i', columns: ['note'] })], {}, true);
  assert.equal(empty(only), false);
  assert.deepEqual(drawn(m, only).tables.map(t => t.mark), [undefined, 'Edited']);
  assert.equal(onlyNew(steps(m, only)), false);
  const made = steps(m, fill(m, fresh(), [
    step('tags', { do: 'create_table', columns: [{ name: 'id', kind: 'int', key: true }, { name: 'name', kind: 'text' }] }),
    step('tags', { do: 'add_index', name: 'tags_name_idx', columns: ['name'], unique: true }),
  ], {}, true));
  assert.deepEqual(asked(made), ['tags create_table', 'tags add_index']);
  assert.ok(onlyNew(made));
});
