// Host-only fixture. No package install or Node runtime on the phone.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
const page = readFileSync(new URL('../crates/huntsman-dingo/web/index.html', import.meta.url), 'utf8');
const start = page.indexOf('let graphRevision =');
const end = page.indexOf("document.getElementById('case-create').onclick", start);
assert(start > 0 && end > start);
const elements = new Map(), pending = [], downloads = [], timers = [];
function element() {
  return {
    value: '', children: [], disabled: false,
    replaceChildren(...items) { this.children = items; },
    append(item) { this.children.push(item); },
    addEventListener(type, fn) { this[type] = fn; },
    click() { downloads.push([this.download, this.href]); },
    remove() {}
  };
}
function get(id) {
  if (!elements.has(id)) elements.set(id, element());
  return elements.get(id);
}
vm.runInNewContext(page.slice(start, end), {
  document: { getElementById: get, createElement: element, body: element() },
  fetch: (url, options) => new Promise(resolve => pending.push([url, options, graph => resolve({ok: true, json: async () => graph})])),
  AbortSignal, Blob, URL: { createObjectURL: blob => blob, revokeObjectURL: blob => { blob.revoked = true; } },
  setTimeout: fn => timers.push(fn)
});
const selector = get('graph-case'), save = get('graph-export');
function load(id) {
  selector.value = String(id);
  selector.change();
  assert.equal(save.disabled, true);
  const ready = get('graph-load').onclick();
  assert.equal(pending.length, 1);
  const [url, options, resolve] = pending.shift();
  assert.ok(options.signal instanceof AbortSignal);
  assert.equal(url, '/api/graph?investigation_id=' + id);
  return async data => { resolve(data); await ready; };
}
const graph = {investigation_id: 2, is_synthetic: false, truncated: true,
  nodes: [{kind:'service', label:'<img src=x>', source_tool:'fixture'}], edges:[]};
const old = load(1), latest = load(2);
await latest(graph);
await old({...graph, investigation_id:1});
assert.equal(save.disabled, false);
assert.match(get('graph-status').textContent, /truncated/);
assert.match(get('graph-nodes').children[0].textContent, /<img src=x>/);
save.onclick();
save.onclick();
assert.equal(downloads.length, 2);
for (const [name, blob] of downloads) {
  assert.equal(name, 'huntsman-graph-case-2.json');
  assert.deepEqual(JSON.parse(await blob.text()), graph);
}
timers.forEach(fn => fn());
assert(downloads.every(([, blob]) => blob.revoked));
for (const bad of [{investigation_id:1}, {is_synthetic:true}, {is_synthetic:null},
                   {truncated:null}, {nodes:[null]}, {edges:[{}]}]) {
  await load(2)({...graph, ...bad});
  assert.equal(save.disabled, true);
  assert.equal(get('graph-nodes').children.length, 0);
  save.onclick();
  assert.equal(downloads.length, 2);
}
console.log('GRAPH_DASHBOARD_FIXTURE_PASS');
