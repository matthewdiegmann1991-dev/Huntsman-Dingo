import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';

const html = readFileSync(new URL('../crates/huntsman-dingo/web/index.html', import.meta.url), 'utf8');
const start = html.indexOf('const incidentCase =');
const end = html.indexOf('// Single-flight polling', start);
assert(start >= 0 && end > start);
const fields = new Map();
function el(id) {
  if (!fields.has(id)) fields.set(id, {
    value: '', replaceChildren() { this.textContent = ''; },
    removeAttribute(key) { delete this[key]; },
    click() { return this.onclick(); }
  });
  return fields.get(id);
}
const input = (id, value) => {
  el(id).value = value;
  el(id).oninput?.();
};
let finish, signal;
runInNewContext(html.slice(start, end), {
  document: {getElementById: el}, AbortSignal, AbortController, setTimeout, clearTimeout,
  fetch: async (_, options) => {
    if (options.method !== 'POST') return Response.json([]);
    signal = options.signal;
    return new Promise(resolve => { finish = () => resolve(Response.json({
      inserted: 1, duplicates: 0, rejected: 0, ignored_fields: 0
    })); });
  }
});
el('page-file').files = [new Blob(['{}'])];
input('page-case', '1');
const pending = el('page-submit').click();
input('incident-case', '2');
finish();
await pending;
assert.equal(el('incident-export').href, '/api/incidents?case_id=2');
assert(signal instanceof AbortSignal);
assert.equal(el('page-submit').disabled, false);
el('incident-list').textContent = 'previous result';
input('incident-category', 'Names');
assert.equal(el('incident-list').textContent, '');
const next = el('page-submit').click();
finish();
await next;
assert.equal(el('incident-export').href, '/api/incidents?case_id=1');
