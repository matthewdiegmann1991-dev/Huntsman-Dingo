// Linux host only. Chrome uses a private pipe and disposable profile.
import './test-incident-scope.mjs';
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {once} from 'node:events';
import {mkdtempSync, mkdirSync, readFileSync, existsSync, rmSync} from 'node:fs';
import {createServer} from 'node:net';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as sleep} from 'node:timers/promises';

const root = mkdtempSync(join(tmpdir(), 'dingo-chrome-'));
const downloads = join(root, 'downloads');
const binary = resolve(process.argv[2] || 'target/verification/release/huntsman-dingo');
const children = [];
function launch(file, args, options) {
  const child = spawn(file, args, options);
  children.push(child);
  child.on('error', error => { child.failure = error; });
  return child;
}
async function waitFor(label, probe) {
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    for (const child of children) {
      if (child.failure) throw child.failure;
      assert(child.exitCode === null && !child.signalCode, 'child stopped during ' + label);
    }
    const result = await probe();
    if (result) return result;
    await sleep(100);
  }
  throw Error('Timeout waiting for ' + label);
}

async function test() {
  mkdirSync(downloads);
  const reservation = createServer().listen(0, '127.0.0.1');
  await once(reservation, 'listening');
  const port = reservation.address().port;
  const origin = 'http://127.0.0.1:' + port;
  await new Promise(done => reservation.close(done));
  const app = launch(binary, ['serve', String(port)], {
    stdio: ['ignore','ignore','inherit'],
    env: {...process.env, HUNTSMAN_STATE_DIR:root, HUNTSMAN_INVESTIGATIONS_DB:join(root,'cases.sqlite3')}
  });
  const get = path => fetch(origin + path, {signal:AbortSignal.timeout(5000)});
  await waitFor('owned server', async () => {
    const r = await get('/api/service').catch(() => null);
    return r?.ok && (await r.text()) === String(app.pid);
  });
  const chrome = launch(process.env.CHROME_BIN || 'google-chrome', [
    '--headless=new', '--no-first-run', '--disable-background-networking',
    '--disable-dev-shm-usage', '--user-data-dir=' + join(root,'profile'),
    '--remote-debugging-pipe', 'about:blank'
  ], {stdio:['ignore','ignore','inherit','pipe','pipe']});
  await once(chrome, 'spawn');
  const pending = new Map(), transfers = new Map();
  let buffer = '', sequence = 0;
  chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
    const messages = (buffer + chunk).split('\0');
    buffer = messages.pop();
    for (const raw of messages) {
      const message = JSON.parse(raw);
      if (message.method === 'Browser.downloadWillBegin') {
        const {guid, suggestedFilename} = message.params;
        transfers.set(guid, {suggestedFilename, state:'started'});
      } else if (message.method === 'Browser.downloadProgress') {
        const {guid, state} = message.params;
        if (transfers.has(guid)) transfers.get(guid).state = state;
      }
      pending.get(message.id)?.(message);
    }
  });
  function send(method, params = {}, sessionId) {
    const id = ++sequence;
    return new Promise((accept, reject) => {
      const timer = setTimeout(() => reject(Error('Chrome timeout ' + method)), 20000);
      pending.set(id, reply => {
        clearTimeout(timer);
        pending.delete(id);
        if (reply.error) reject(Error(JSON.stringify(reply.error)));
        else accept(reply.result);
      });
      chrome.stdio[3].write(JSON.stringify({id, method, params, sessionId}) + '\0');
    });
  }
  console.log((await send('Browser.getVersion')).product);
  await send('Browser.setDownloadBehavior', {behavior:'allowAndName', downloadPath:downloads, eventsEnabled:true});
  const {targetId} = await send('Target.createTarget', {url:'about:blank'});
  const {sessionId} = await send('Target.attachToTarget', {targetId, flatten:true});
  const page = (method, params) => send(method, params, sessionId);
  async function js(expression) {
    const reply = await page('Runtime.evaluate', {expression, returnByValue:true, awaitPromise:true, userGesture:true});
    if (reply.exceptionDetails) throw Error(reply.exceptionDetails.exception?.description || reply.exceptionDetails.text);
    return reply.result.value;
  }
  const size = width => page('Emulation.setDeviceMetricsOverride', {width,height:844,deviceScaleFactor:1,mobile:true});
  await size(390);
  await page('Page.navigate', {url:origin + '/'});
  await waitFor('dashboard', () => js("document.querySelector('#engine')?.textContent === 'Ready'"));
  await js("window.el = id => document.getElementById(id); true");
  // URL fragment navigation must remain accessible through browser history.
  assert.equal(await js("document.querySelectorAll('nav a[aria-current=page]').length"), 1);
  await js("location.hash = '#incidents'");
  await waitFor('incident navigation', () => js("document.querySelector('nav a[aria-current=page]')?.getAttribute('href') === '#incidents'"));
  await js("location.hash = '#overview'");
  await waitFor('overview navigation', () => js("document.querySelector('nav a[aria-current=page]')?.getAttribute('href') === '#overview'"));
  assert.equal(await js("document.querySelectorAll('nav a[aria-current=page]').length"), 1);
  assert.equal(await js("document.querySelector('a.skip-link')?.getAttribute('href')"), '#main-content');
  assert.equal(await js("document.querySelector('main#main-content')?.getAttribute('tabindex')"), '-1');

  // API metadata must never become a javascript:, remote, or credentialed link.
  assert.equal(await js(`(async () => {
    const original = window.fetch.bind(window);
    window.fetch = async (url, options) => {
      if (url === '/api/tools') return new Response(JSON.stringify({tools:[
        {name:'Unsafe',status:'ready',url:'javascript:alert(1)'},
        {name:'Remote',status:'ready',url:'https://example.org/collect'},
        {name:'Local',status:'ready',url:'http://127.0.0.1:18867/'}
      ]}), {status:200,headers:{'Content-Type':'application/json'}});
      return original(url,options);
    };
    try {
      await refreshTools();
      const links = [...el('tool-list').querySelectorAll('a')];
      return links.length === 1 && links[0].hostname === '127.0.0.1' &&
        el('tool-list').textContent.includes('No verified local endpoint');
    } finally {
      window.fetch = original;
      await refreshTools();
    }
  })()`), true);

  // A delayed older discovery result must not replace the newest tool state.
  assert.equal(await js(`(async () => {
    const original = window.fetch.bind(window);
    let releaseOld;
    const oldGate = new Promise(resolve => {releaseOld = resolve});
    let calls = 0;
    window.fetch = async (url, options) => {
      if (url !== '/api/tools') return original(url, options);
      const n = ++calls;
      if (n === 1) await oldGate;
      return new Response(JSON.stringify({tools:[{
        name:n === 1 ? 'Stale' : 'Current',
        status:'ready',url:'http://127.0.0.1:18867/'
      }]}), {status:200,headers:{'Content-Type':'application/json'}});
    };
    try {
      const older = refreshTools();
      await Promise.resolve();
      const newer = refreshTools();
      await newer;
      releaseOld();
      await older;
      return el('tool-list').textContent.includes('Current') &&
        !el('tool-list').textContent.includes('Stale');
    } finally {
      releaseOld();
      window.fetch = original;
      await refreshTools();
    }
  })()`), true);

  // Periodic dashboard reads must be abortable on a stalled local service.
  assert.equal(await js(`(async () => {
    const original = window.fetch.bind(window);
    const seen = new Set();
    window.fetch = (url, options) => {
      if (['/api/status','/api/tools','/api/investigations'].includes(url)) {
        if (!(options?.signal instanceof AbortSignal)) throw Error('Missing timeout signal: ' + url);
        seen.add(url);
      }
      return original(url, options);
    };
    try {
      await Promise.all([refreshStatus(), refreshTools(), refreshInvestigations()]);
      return seen.size === 3;
    } finally {
      window.fetch = original;
    }
  })()`), true);

  assert.equal(await js(`(async () => {
    await refreshDashboard();
    const rate = el('refresh-rate');
    const change = value => { rate.value=value; rate.dispatchEvent(new Event('change')); };
    change('0');
    await refreshDashboard();
    if (refreshTimer !== null || localStorage.getItem('huntsman.refreshSeconds') !== '0') return false;
    change('300');
    if (refreshTimer === null) return false;
    const finishing = refreshDashboard();
    window.dispatchEvent(new Event('pagehide'));
    await finishing;
    if (refreshTimer !== null) return false;
    window.dispatchEvent(new Event('pageshow'));
    if (refreshTimer === null) return false;
    change('60');
    return refreshTimer !== null;
  })()`), true);
  // A synchronous widget failure must not prevent other refresh tasks.
  assert.equal(await js(`(async () => {
    const original = refreshTools;
    let statusCalled = false, casesCalled = false;
    const previousStatus = refreshStatus, previousCases = refreshInvestigations;
    try {
      refreshTools = () => { throw Error('synthetic tool failure'); };
      refreshStatus = () => { statusCalled = true; };
      refreshInvestigations = () => { casesCalled = true; };
      await refreshDashboard();
      return statusCalled && casesCalled && dashboardRefresh === null;
    } finally {
      refreshTools = original;
      refreshStatus = previousStatus;
      refreshInvestigations = previousCases;
    }
  })()`), true);

  // An older status response cannot overwrite a newer successful probe.
  assert.equal(await js(`(async () => {
    const original = window.fetch.bind(window);
    let release;
    const gate = new Promise(resolve => {release = resolve});
    let count = 0;
    window.fetch = async (url, options) => {
      if (url !== '/api/status') return original(url, options);
      const n = ++count;
      if (n === 1) await gate;
      return new Response(JSON.stringify({
        status:n === 1 ? 'offline' : 'ready',
        mode:'local',version:'test'
      }), {status:200,headers:{'Content-Type':'application/json'}});
    };
    try {
      const older = refreshStatus();
      await Promise.resolve();
      const newer = refreshStatus();
      await newer;
      release();
      await older;
      return el('engine').textContent === 'Ready' &&
        el('connection').dataset.state === 'ready' &&
        el('refresh').disabled === false;
    } finally {
      release();
      window.fetch = original;
      await refreshStatus();
    }
  })()`), true);

  for (const id of [1,2]) {
    await js("el('case-title').value='Case " + id + "'; el('case-create').click()");
    await waitFor('case ' + id, () => js("!el('case-create').disabled && el('graph-case').value === '" + id + "'"));
    const inserted = await js("(async () => {const r=await fetch('/api/incidents/hibp',{method:'POST',headers:{'Content-Type':'application/json','X-Huntsman-Case':'" + id + "'},body:JSON.stringify({Name:'Example" + id + "',BreachDate:'2024-02-29',IsVerified:true,DataClasses:['Names']})}); return (await r.json()).inserted})()");
    assert.equal(inserted, 1);
  }
  // Transient API outages must not destroy the last rendered case list.
  assert.equal(await js(`(async () => {
    const original = window.fetch.bind(window);
    const before = el('case-list').textContent;
    if (!before.includes('Case 1') || !before.includes('Case 2')) throw Error('Missing baseline cases');
    const selected = el('graph-case').value;
    window.fetch = (url, options) => {
      if (url === '/api/investigations') return Promise.reject(Error('synthetic offline'));
      return original(url, options);
    };
    try {
      await refreshInvestigations();
      return el('case-list').textContent === before &&
        el('graph-case').value === selected &&
        el('case-status').textContent.includes('unverified');
    } finally {
      window.fetch = original;
      await refreshInvestigations();
    }
  })()`), true);

  // Graph reads must carry a bounded timeout even if the loopback API stalls.
  assert.equal(await js(`(async () => {
    const original = window.fetch.bind(window);
    let observed = false;
    window.fetch = (url, options) => {
      if (String(url).startsWith('/api/graph?')) {
        observed = options?.signal instanceof AbortSignal;
        return Promise.reject(Error('synthetic graph failure'));
      }
      return original(url, options);
    };
    try {
      el('graph-case').value = '1';
      await refreshGraph();
      return observed && !el('graph-load').disabled;
    } finally {
      window.fetch = original;
    }
  })()`), true);

  for (const id of [1,2]) {
    const result = spawnSync(binary, ['organisation-audit', String(id)], {
      env: {...process.env, HUNTSMAN_INVESTIGATIONS_DB:join(root,'cases.sqlite3')},
      input: JSON.stringify({organisation:'Demo'+id,records:[
        {url:'https://example.org/',field:'registered_name',value:'Demo',observed_unix:1}
      ]})
    });
    assert.equal(result.status, 0, String(result.stderr));
  }
  assert.equal((await get('/api/organisation-audits?case_id=1&case_id=2')).status, 400);
  await js(`
    el('graph-case').value = '2';
    el('graph-case').dispatchEvent(new Event('change'));
    el('audit-load').click();
  `);
  await waitFor('audit history', () => js("el('audit-list').textContent.includes('Demo2')"));
  assert.equal(await js("el('audit-list').children.length"), 1);
  assert.equal(await js("el('audit-list').textContent.includes('Demo1')"), false);
  const expected = await (await get('/api/graph?investigation_id=2')).json();
  assert.equal(expected.investigation_id, 2);
  assert(expected.nodes.some(n => n.label === 'Example2'));
  // Delay delivery of a real case 1 response until case 2 has finished.
  await js(`(async () => {
    const original = window.fetch.bind(window);
    let unblock;
    const hold = new Promise(resolve => {unblock=resolve});
    window.fetch = async (url, options) => {
      const response = await original(url, options);
      if (url === '/api/graph?investigation_id=1') await hold;
      return response;
    };
    function select(id) {
      el('graph-case').value = id;
      el('graph-case').dispatchEvent(new Event('change'));
      if (!el('graph-export').disabled) throw Error('Old export active');
    }
    select('1');
    if (el('audit-list').children.length) throw new Error('stale audit history');
    const slow = refreshGraph();
    select('2');
    await refreshGraph();
    unblock();
    await slow;
    window.fetch = original;
  })()`);
  const labels = await js("el('graph-nodes').textContent");
  assert(expected.nodes.every(n => Number.isInteger(n.visible_group) && n.visible_group > 0));
  assert.equal(await js("el('graph-group').options.length"), 1 + new Set(expected.nodes.map(n => n.visible_group)).size);
  assert(labels.includes('Example2') && !labels.includes('Example1'), labels);
  assert.equal(await js("el('graph-export').disabled"), false);
  await js("document.querySelector('#incidents details').open=true");
  for (const width of [320,390,768]) {
    await size(width);
    const measured = await js("new Promise(done=>requestAnimationFrame(()=>done([innerWidth,document.documentElement.scrollWidth])))");
    assert.deepEqual(measured, [width,width], 'viewport overflow ' + measured);
  }
  await size(390);
  // Deliver a distinct input gesture for each export. Chrome stores each file
  // by GUID, so an identical suggested filename cannot overwrite the first.
  await js("el('graph-export').scrollIntoView({block:'center',behavior:'instant'})");
  for (const count of [1,2]) {
    const point = await js(`(() => {
      const button = el('graph-export');
      const r = button.getBoundingClientRect();
      const x = r.left + r.width/2, y = r.top + r.height/2;
      if (document.elementFromPoint(x,y) !== button) throw Error('Export button obscured');
      return {x,y};
    })()`);
    for (const type of ['mousePressed', 'mouseReleased']) {
      await page('Input.dispatchMouseEvent', {type,...point,button:'left',clickCount:1});
    }
    await waitFor('download ' + count, () => {
      const transfer = Array.from(transfers)[count-1];
      if (!transfer) return false;
      const [guid, {suggestedFilename, state}] = transfer;
      assert.match(guid, /^[a-f0-9-]+$/i);
      assert.equal(suggestedFilename, 'huntsman-graph-case-2.json');
      assert.notEqual(state, 'canceled');
      const path = join(downloads,guid);
      if (state !== 'completed' || !existsSync(path)) return false;
      assert.deepEqual(JSON.parse(readFileSync(path,'utf8')),expected);
      return true;
    });
    console.log('Verified export',count);
  }
  assert.equal(transfers.size,2);
  for (const query of ['case_id=', 'case_id=0','case_id=-1','case_id=1&case_id=2','case_id=9223372036854775808','other=1']) {
    assert.equal((await get('/api/incidents?' + query)).status, 400, query);
  }
  assert.equal(await js(`(async () => {
    for (let i=0; i<51; i++) {
      const r = await fetch('/api/incidents/hibp', {method:'POST',
        headers:{'Content-Type':'application/json','X-Huntsman-Case':'2'},
        body:JSON.stringify({Name:'Fixture'+i,BreachDate:'2024-02-29',IsVerified:true,DataClasses:['Names']})});
      if ((await r.json()).inserted !== 1) return false;
    }
    return true;
  })()`),true);
  const all = await (await get('/api/incidents')).json();
  assert.equal(all.length,50);
  assert(all.every(row => row.investigation === 2));
  const cursor = all.at(-1).seq;
  for (const suffix of ['0','-1','1&before=2','1&case_id=1','9223372036854775808']) {
    assert.equal((await get('/api/incidents?case_id=2&before=' + suffix)).status, 400);
  }
  const nextPath = '/api/incidents?case_id=2&before=' + cursor;
  const nextPage = await (await get(nextPath)).json();
  assert.equal(nextPage.length,2);
  assert(nextPage.every(row => row.seq < cursor && row.investigation === 2));
  assert.equal(new Set([...all,...nextPage].map(row => row.seq)).size,52);
  assert.equal((await (await get('/api/incidents?before=' + cursor)).json()).length,3);
  await js("el('incident-case').value='2'; el('incident-load').click()");
  await waitFor('older page ready', () => js("!el('incident-older').disabled"));
  await js("el('incident-older').click()");
  await waitFor('older page', () => js("el('incident-list').children.length === 2"));
  assert.equal(await js("el('incident-export').getAttribute('href')"), nextPath);
  assert.equal(await js("el('incident-older').disabled"),true);
  const scoped = await (await get('/api/incidents?case_id=1')).json();
  assert.equal(scoped.length,1);
  assert.equal(scoped[0].investigation,1);
  assert.match(scoped[0].sources[0].sha256,/^[a-f0-9]{64}$/);
  await js("el('incident-case').value='1'; el('incident-load').click()");
  await waitFor('case receipt', () => js("el('incident-list').textContent.includes('SHA-256')"));
  assert((await js("el('incident-list').textContent")).includes(scoped[0].sources[0].sha256));
  assert.equal(await js("el('incident-export').getAttribute('href')"), '/api/incidents?case_id=1');
  await js("el('incident-case').value='2'; el('incident-case').dispatchEvent(new Event('input'))");
  assert.equal(await js("el('incident-list').textContent"),'');
  console.log('INCIDENT_SCOPE_PASS global=50 case1=1 receipt=verified');
  assert.equal(await (await get('/api/service')).text(),String(app.pid));
  // Simulate stalled requests without waiting eight seconds in CI.
  await js("el('refresh-rate').value='0'; scheduleRefresh()");
  assert.equal(await js(`(async () => {
    const get = id => document.getElementById(id);
    const original = window.fetch;
    const timeout = AbortSignal.timeout;
    const buttons = [get('ip-form').querySelector('button'), get('case-create'), get('page-submit')];
    const calls = [];
    try {
      AbortSignal.timeout = ms => {
        calls.push(ms);
        return timeout.call(AbortSignal, 25);
      };
      window.fetch = (_, options) => new Promise((resolve, reject) => {
        const signal = options?.signal;
        signal?.addEventListener('abort', () => reject(signal.reason), {once:true});
      });
      get('ip-address').value = '192.0.2.1';
      get('case-title').value = 'Timeout test';
      get('page-case').value = '1';
      const transfer = new DataTransfer();
      transfer.items.add(new File(['{}'], 'test.json'));
      get('page-file').files = transfer.files;
      get('ip-form').dispatchEvent(new Event('submit', {cancelable:true}));
      buttons[1].click();
      buttons[2].click();
      if (!buttons.every(button => button.disabled)) return false;
      await new Promise(done => setTimeout(done, 250));
      return calls.join() === '8000,8000,8000' && buttons.every(button => !button.disabled)
        && get('ip-result').textContent.includes('timed out')
        && get('case-status').textContent.includes('before retrying')
        && get('page-result').textContent.includes('could not be confirmed');
    } finally {
      window.fetch = original;
      AbortSignal.timeout = timeout;
    }
  })()`), true, 'stalled actions must recover');
  await send('Browser.close');
  console.log('CHROME_GRAPH_PASS cases=2 stale_response=discarded verified_downloads=2 widths=320,390,768');
}
try {
  await test();
} finally {
  for (const child of children.reverse()) {
    if (child.pid && child.exitCode === null && !child.signalCode) {
      const exited = once(child,'exit');
      child.kill('SIGTERM');
      await Promise.race([exited,sleep(1500,undefined,{ref:false})]);
      if (child.exitCode === null && !child.signalCode) child.kill('SIGKILL');
    }
  }
  rmSync(root,{recursive:true,force:true,maxRetries:3});
}
