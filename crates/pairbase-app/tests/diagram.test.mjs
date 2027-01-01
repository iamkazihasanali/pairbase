// Diagrams as Mermaid text. Run with: node --test crates/pairbase-app/tests/diagram.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

vm.runInThisContext(readFileSync(new URL('../ui/diagram.js', import.meta.url), 'utf8'));

const table = (name, columns, schema = null) => ({
  schema, name, view: false, columns: columns.map(([name, kind, key = false]) => ({ name, kind, key })),
});

test('draws tables and links', () => {
  const tables = [
    table('customers', [['id', 'integer', true], ['name', 'text']], 'public'),
    table('orders', [['id', 'integer', true], ['customer_id', 'integer'], ['total', 'numeric(8, 2)']], 'public'),
  ];
  const links = [{ from: 1, to: 0, columns: ['customer_id'], theirs: ['id'] }];
  assert.equal(mermaidOf({ tables, links }), `erDiagram
  "customers" {
    integer id PK
    text name
  }
  "orders" {
    integer id PK
    integer customer_id FK
    numeric(8_2) total
  }
  "customers" |o--o{ "orders" : "customer_id"
`);
});

test('knows links that are part of a key', () => {
  const tables = [
    table('a', [['id', 'int', true]]),
    table('one', [['a', 'int', true]]),
    table('many', [['a', 'int', true], ['n', 'int', true]]),
  ];
  const link = from => ({ from, to: 0, columns: ['a'], theirs: ['id'] });
  const text = mermaidOf({ tables, links: [link(1), link(2)] });
  assert.ok(text.includes('"a" ||--o| "one" : "a"'), text);
  assert.ok(text.includes('"a" ||--o{ "many" : "a"'), text);
  assert.ok(text.includes('int a PK, FK'), text);
});

test('keeps odd names from breaking it', () => {
  const tables = [
    table('my "table"\n}', [['full name', 'character varying(40)'], ['1st', ''], ['pk', "enum('a','b')"], ['größe', 'timestamp(3) with time zone']], 'x'),
    table('my table }', [], 'x'),
  ];
  const lines = mermaidOf({ tables, links: [] }).split('\n');
  assert.deepEqual(lines, [
    'erDiagram',
    '  "x.my table }" {',
    '    character_varying(40) full_name "full name"',
    '    any _1st "1st"',
    '    enum pk_ "pk"',
    '    timestamp(3)with_time_zone größe',
    '  }',
    '  "x.my table } 2" {',
    '  }',
    '',
  ]);
});
