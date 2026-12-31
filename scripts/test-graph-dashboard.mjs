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
    add(item) { this.children.push(item); },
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
  Option: class { constructor(text, value) { Object.assign(this, {text, value}); } },
  document: { getElementById: get, createElement: element, body: element() },
  fetch: (url, options) => new Promise((resolve, reject) => pending.push([url, options, graph => resolve({ok: true, json: async () => graph}), reject])),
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
  nodes: ['a','b','c'].map((id,i) => ({id,kind:'service', label:'<img src=x>', source_tool:'fixture',
    visible_group:i === 2 ? 2 : 1, visible_in:Number(i === 1), visible_out:Number(i === 0)})),
  edges:[{source:'a',target:'b',relation:'links',source_origin:'fixture'}]};
const old = load(1), latest = load(2);
await latest(graph);
await old({...graph, investigation_id:1});
assert.equal(save.disabled, false);
assert.match(get('graph-status').textContent, /truncated/);
assert.match(get('graph-nodes').children[0].textContent, /<img src=x>/);
const group = get('graph-group');
assert.equal(group.disabled, false);
assert.match(get('graph-nodes').children[0].children[0], /0 incoming, 1 outgoing/);
for (const [value, hidden] of [['1',[false,false,true]],['',[false,false,false]],['2',[true,true,false]]]) {
  group.value = value;
  group.onchange();
  assert.deepEqual(get('graph-nodes').children.map(n => n.hidden), hidden);
  assert.equal(get('graph-edges').children[0].hidden, value === '2');
}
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
  assert.equal(group.disabled, true);
  assert.equal(group.onchange, null);
  assert.equal(get('graph-nodes').children.length, 0);
  save.onclick();
  assert.equal(downloads.length, 2);
}
const audit = get('audit-load'), list = get('audit-list'), status = get('audit-status');
function history(id) {
  selector.value = String(id);
  selector.change();
  const done = audit.onclick();
  assert.equal(audit.disabled, true);
  const [url, options, resolve, reject] = pending.shift();
  assert.equal(url, '/api/organisation-audits?case_id=' + id);
  assert.ok(options.signal instanceof AbortSignal);
  return {done, resolve, reject};
}
const timeout = history(1);
timeout.reject(new DOMException('expired', 'TimeoutError'));
await timeout.done;
assert.match(status.textContent, /timed out/i);
assert.equal(audit.disabled, false);
const first = history(1), second = history(2);
const row = {case_id: 2, organisation: 'Current', revision: 1, invalid_abns: 0, repeats: 0};
first.resolve([{...row, case_id: 1, organisation: 'Old'}]);
await first.done;
assert.equal(list.children.length, 0);
assert.equal(audit.disabled, true);
second.resolve([row]);
await second.done;
assert.match(list.children[0].textContent, /Current/);
assert.equal(audit.disabled, false);
const mixed = history(2);
mixed.resolve([row, {...row, case_id: 1}]);
await mixed.done;
assert.equal(list.children.length, 0);
assert.match(status.textContent, /unavailable/);
console.log('GRAPH_DASHBOARD_FIXTURE_PASS');
