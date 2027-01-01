// Every button needs something that happens when it is pressed.
// Run with: node --test crates/pairbase-app/tests/buttons.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = name => readFileSync(new URL('../ui/' + name, import.meta.url), 'utf8');
const app = read('app.js'), all = app + read('index.html') + read('diagram.js') + read('design.js') + read('complete.js');

test('every button does something', () => {
  // `data-a="name"`, the buttons that Properties makes with btn('name', …), and what menus call as A.name()
  const used = new Set([...all.matchAll(/data-a="([a-z]\w*)"|\bbtn\('([a-z]\w*)'|\(\)=>A\.([a-z]\w*)\(/gi)].map(m => m[1] || m[2] || m[3]));
  const missing = [...used].filter(name => !new RegExp(String.raw`(?:^ *|[,}] ?|\{)(?:async )?${name}(?:\([^)]*\) ?\{|:)|\bA\.${name} ?=`, 'm').test(app));
  assert.ok(used.size > 50, 'found the buttons');
  for (const name of ['rentable', 'addcol', 'editcol', 'dropcol', 'addix', 'dropix', 'addlink', 'droplink']) assert.ok(used.has(name), name);
  assert.deepEqual(missing, []);
});
