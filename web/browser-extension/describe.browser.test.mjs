// Describe and bound input (B4, 0.17.0) on real pages: the real Chrome driver (driver-cdp.js) runs
// in node with chrome.debugger served by Chromium's own DevTools session, so its describe, its
// check last before the input, the input guard in the overlay world and the real trusted input
// are what the page sees. Pages come from a local server under two names (shop.test, and
// pay.test for a frame of another site, which Chromium runs in another process).
// PLAYWRIGHT_MODULE=… node web/browser-extension/describe.browser.test.mjs
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs/promises';

const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const here = new URL('.', import.meta.url);

// ---- Pages ----
const PAGES = {
  // Counts what reaches the page: its own window capture listener (registered by the page's first
  // script), and the button's click.
  '/pay': `<script>window.seen = []; for (const t of ['pointerdown','pointerup','click','keydown','submit'])
      window.addEventListener(t, e => seen.push(t + ':' + (e.target.id || e.target.tagName)), true);</script>
    <section><h2>Basket</h2><p id=price>Total 12.99 EUR</p>
    <form action="/order?basket=7#confirm" method=post><input name=card autocomplete=cc-number>
      <button id=pay style="margin:30px;width:160px;height:50px">Pay now</button></form></section>
    <a id=link href="#help">Help</a>
    <select id=size><option>Small</option><option>Large</option></select>
    <div id=cover style="display:none;position:fixed;inset:0;background:#0003"></div>
    <iframe id=other src="http://pay.test:PORT/inner" style="width:300px;height:120px;border:0"></iframe>
    <script>document.getElementById('pay').addEventListener('click', e => { e.preventDefault(); window.paid = (window.paid || 0) + 1; });</script>`,
  '/inner': '<button id=inner style="width:200px;height:60px">Inner pay</button>',
  '/order': 'ordered',
  '/r': '<script>window.log = []</script><div id=root></div>',
};
const server = http.createServer((req, res) => {
  const path = new URL(req.url, 'http://x').pathname;
  res.setHeader('content-type', 'text/html');
  res.end((PAGES[path] || '').replaceAll('PORT', String(server.address().port)));
});
await new Promise(done => server.listen(0, '127.0.0.1', done));
const port = server.address().port;

const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined,
  args: [`--host-resolver-rules=MAP shop.test 127.0.0.1, MAP pay.test 127.0.0.1`, '--site-per-process']});
const context = await browser.newContext({viewport: {width: 900, height: 700}, reducedMotion: 'reduce'});
const page = await context.newPage();
const session = await context.newCDPSession(page);

// ---- chrome.* as the driver uses it, on that session ----
const events = [];
const listener = list => ({addListener: fn => list.push(fn)});
for (const name of ['Runtime.bindingCalled', 'Page.javascriptDialogOpening']) {
  session.on(name, params => { for (const fn of events) fn({tabId: 1}, name, params); });
}
globalThis.chrome = {
  runtime: {getURL: file => new URL(file, here).href},
  storage: {session: {get: async () => ({})}, local: {get: async () => ({})}},
  tabs: {onRemoved: listener([]), onUpdated: listener([]), get: async id => ({id, url: page.url(), status: 'complete'})},
  debugger: {onDetach: listener([]), onEvent: listener(events), attach: async () => {}, detach: async () => {},
    sendCommand: (target, method, params) => session.send(method, params)},
};
globalThis.fetch = async url => ({text: () => fs.readFile(new URL(url), 'utf8')});
const {driver} = await import('./driver-cdp.js');
const signals = [];
driver.init({userSignal: (tab, payload) => signals.push(payload), paused: async () => false});

const TAB = 1;
let n = 0;
const nonce = () => `test-nonce-${String(++n).padStart(6, '0')}`;
const extra = () => ({tab: TAB, top: page.url()});
async function refOf(name) {
  const {lines} = await driver.read(TAB);
  const line = lines.find(l => l.includes(name));
  assert.ok(line, `${name} in ${lines.join(' | ')}`);
  return Number(line.match(/^\[(\d+)\]/)[1]);
}
const describe = async (target, id = nonce()) => ({id, ...await driver.describe(TAB, target, id, {...extra(), covered: false})});
const expectOf = (d, kind = 'click', withNearby = false) => ({digest: withNearby ? d.digest_nearby : d.digest, nonce: d.id, tab: TAB, kind, with_nearby: withNearby});
// A bound click as core.js sends one: bind (the check, then the guard), the input, unbind.
async function boundClick(ref, expect) {
  const target = await driver.point(TAB, ref);
  try {
    await driver.bind(TAB, {ref}, expect, extra());
    await driver.click(TAB, ref, target);
    return await driver.unbind(TAB);
  } catch (error) {
    await driver.unbind(TAB).catch(() => {});
    return error.message.split(':')[0];
  }
}
const state = () => page.evaluate(() => ({paid: window.paid || 0, seen: window.seen.slice()}));
const reset = () => page.evaluate(() => { window.paid = 0; window.seen = []; });
async function fresh() {
  await page.goto(`http://shop.test:${port}/pay`);
  await page.waitForLoadState('load');
}

const results = [];
async function check(name, fn) {
  try { await fn(); results.push(`ok - ${name}`); } catch (error) { results.push(`FAIL - ${name}: ${error.stack}`); }
}

// Attached first, so the overlay world (and the guard) start with each new document.
await page.goto('about:blank');
await driver.attach(TAB, []);
await fresh();

await check('describe reports structure only: origin and path, no field values, no query', async () => {
  const d = await describe({ref: await refOf('Pay now')});
  const s = d.description;
  assert.equal(s.armable, true);
  assert.equal(s.tag, 'button');
  assert.equal(s.role, 'button');
  assert.equal(s.name, 'Pay now');
  assert.equal(s.submits, true);
  assert.deepEqual(s.form, {action_host: `shop.test:${port}`, action_path: '/order', method: 'post',
    field_types: ['autocomplete:cc-number', 'submit', 'text']});
  assert.equal(s.url, `http://shop.test:${port}/pay`);
  assert.match(s.nearby, /Total 12\.99 EUR/);
  assert.deepEqual(s.script, ['Latin']);
  assert.match(d.digest, /^[0-9a-f]{64}$/);
  assert.notEqual(d.digest, d.digest_nearby);
  assert.doesNotMatch(JSON.stringify(s), /basket=7|#confirm/);
});

await check('an input without expect still works as before', async () => {
  await reset();
  const ref = await refOf('Pay now');
  await driver.click(TAB, ref, await driver.point(TAB, ref));
  assert.equal((await state()).paid, 1);
});

await check('a bound click on the unchanged element is done', async () => {
  await reset();
  const ref = await refOf('Pay now');
  const d = await describe({ref});
  assert.equal(await boundClick(ref, expectOf(d)), 'done');
  assert.equal((await state()).paid, 1);
});

await check('the listener order: the guard comes before the page\'s own window listener and stops it', async () => {
  // A swap between press and release: the page moves a cover over the button on pointerdown.
  await reset();
  const ref = await refOf('Pay now');
  const d = await describe({ref});
  await page.evaluate(() => document.getElementById('pay').addEventListener('pointerdown', () => {
    document.getElementById('cover').style.display = 'block'; }, {once: true}));
  assert.equal(await boundClick(ref, expectOf(d)), 'pressed');
  const {paid, seen} = await state();
  assert.equal(paid, 0);
  // The press reached the page; the release and the click on the cover did not, not even its
  // window capture listener, registered by the page's own first script.
  assert.deepEqual(seen, ['pointerdown:pay']);
  await page.evaluate(() => { document.getElementById('cover').style.display = 'none'; });
});

await check('the element swapped between describe and input: nothing is sent', async () => {
  await fresh();
  const ref = await refOf('Pay now');
  const d = await describe({ref});
  // A framework puts an identical copy in its place.
  await page.evaluate(() => { const old = document.getElementById('pay'); const copy = old.cloneNode(true);
    copy.addEventListener('click', e => { e.preventDefault(); window.paid = (window.paid || 0) + 1; }); old.replaceWith(copy); });
  await reset();
  const answer = await boundClick(ref, expectOf(d)).catch(error => error.message);
  assert.match(answer, /^(changed|ref \d+ is no longer on the page)/);
  assert.deepEqual(await state(), {paid: 0, seen: []});
});

await check('the price changed while waiting: refused when bound with nearby, done without', async () => {
  await fresh();
  const ref = await refOf('Pay now');
  const d = await describe({ref});
  await page.evaluate(() => { document.getElementById('price').textContent = 'Total 1299.00 EUR'; });
  await reset();
  assert.equal(await boundClick(ref, expectOf(d, 'click', true)), 'changed');
  assert.deepEqual(await state(), {paid: 0, seen: []});
  assert.equal(await boundClick(ref, expectOf(d, 'click', false)), 'done');
  assert.equal((await state()).paid, 1);
});

await check('a covered target is reported as covered', async () => {
  await fresh();
  const ref = await refOf('Pay now');
  await page.evaluate(() => { document.getElementById('cover').style.display = 'block'; });
  const aimed = await driver.point(TAB, ref);
  assert.ok(aimed.covered);
  const id = nonce();
  const d = await driver.describe(TAB, {ref}, id, {...extra(), covered: !!aimed.covered});
  assert.equal(d.description.covered, true);
  await page.evaluate(() => { document.getElementById('cover').style.display = 'none'; });
});

await check('a frame of another process is not armable, and its bound input sends nothing', async () => {
  await fresh();
  await page.frameLocator('#other').locator('#inner').waitFor();
  const box = await page.locator('#other').boundingBox();
  const at = {x: box.x + 100, y: box.y + 30};
  const d = await describe(at);
  assert.equal(d.description.armable, false);
  assert.equal(d.description.cross_origin_frame, true);
  await assert.rejects(driver.bind(TAB, at, {digest: '0'.repeat(64), nonce: d.id, tab: TAB, kind: 'click'}, extra()), /^Error: not_armed: /);
});

await check('a drop-down is described as one, and a bound choice is done; swapped, it is refused', async () => {
  await fresh();
  const ref = await refOf('combobox');
  const d = await describe({ref});
  assert.equal(d.description.select, true);
  const expect = expectOf(d, 'type');
  await driver.prepareType(TAB, ref, true);
  await driver.bind(TAB, {ref}, expect, extra());
  await driver.insertText(TAB, 'Lar');
  assert.equal(await driver.unbind(TAB), 'done');
  assert.equal(await page.evaluate(() => document.getElementById('size').value), 'Large');
  // Another drop-down in its place before the input.
  const d2 = await describe({ref});
  await page.evaluate(() => { const old = document.getElementById('size'); old.replaceWith(old.cloneNode(true)); });
  await assert.rejects(driver.bind(TAB, {ref}, expectOf(d2, 'type'), extra()), /changed|no longer on the page/);
});

await check('the person clicking while the guard is armed: not cancelled, and the input stops', async () => {
  await fresh();
  await reset();
  const ref = await refOf('Pay now');
  const d = await describe({ref});
  await driver.bind(TAB, {ref}, expectOf(d), extra());
  // The person's click on the link, stamped before the guard was armed (a busy page handles it
  // late): never cancelled.
  const link = await page.locator('#link').boundingBox();
  const past = Date.now() / 1000 - 1;
  for (const type of ['mousePressed', 'mouseReleased']) {
    await session.send('Input.dispatchMouseEvent', {type, x: link.x + 5, y: link.y + 5, button: 'left', clickCount: 1, timestamp: past});
  }
  const {seen} = await state();
  assert.ok(seen.includes('click:link'), seen.join());
  await assert.rejects(driver.click(TAB, ref, await driver.point(TAB, ref)), /took over/);
  await driver.unbind(TAB);
  assert.equal((await state()).paid, 0);
});

await check('a page loaded before the extension attached: the guard comes after the page\'s own window listener (stated limit), the check still runs', async () => {
  // A second tab, loaded first, attached after.
  const late = await context.newPage();
  await late.goto(`http://shop.test:${port}/pay`);
  const lateSession = await context.newCDPSession(late);
  chrome.debugger.sendCommand = (target, method, params) => (target.tabId === 2 ? lateSession : session).send(method, params);
  chrome.tabs.get = async id => ({id, url: (id === 2 ? late : page).url(), status: 'complete'});
  await driver.attach(2, []);
  const {lines} = await driver.read(2);
  const ref = Number(lines.find(l => l.includes('Pay now')).match(/^\[(\d+)\]/)[1]);
  const id = nonce();
  const d = await driver.describe(2, {ref}, id, {tab: 2, top: late.url(), covered: false});
  assert.equal(d.description.armable, true);
  await late.evaluate(() => document.getElementById('pay').addEventListener('pointerdown', () => {
    document.getElementById('cover').style.display = 'block'; }, {once: true}));
  const target = await driver.point(2, ref);
  await driver.bind(2, {ref}, {digest: d.digest, nonce: id, tab: 2, kind: 'click'}, {tab: 2, top: late.url()});
  await driver.click(2, ref, target);
  assert.equal(await driver.unbind(2), 'pressed');
  const seen = await late.evaluate(() => window.seen.slice());
  // The page's window listener ran first and saw the release: the limit. Its other handlers (the
  // click on the cover) did not run, and the input ends as changed.
  assert.ok(seen.includes('pointerup:cover'), seen.join());
  assert.equal(await late.evaluate(() => window.paid || 0), 0);
  // The check before the input still refuses a swapped element.
  const id2 = nonce();
  const d2 = await driver.describe(2, {ref}, id2, {tab: 2, top: late.url(), covered: false});
  await late.evaluate(() => { document.getElementById('price').textContent = 'Total 99 EUR'; });
  await assert.rejects(driver.bind(2, {ref}, {digest: d2.digest_nearby, nonce: id2, tab: 2, kind: 'click', with_nearby: true},
    {tab: 2, top: late.url()}), /^Error: changed: /);
  await late.close();
});

await check('Firefox\'s page script checks in the same task as its events: a swap is refused, nothing sent', async () => {
  // page.js and describe.js as Firefox loads them (here in a plain page: the rules are the same).
  const ff = await context.newPage();
  await ff.goto(`http://shop.test:${port}/pay`);
  for (const file of ['secret.js', 'probe.js', 'describe.js', 'page.js']) await ff.addScriptTag({content: await fs.readFile(new URL(file, here), 'utf8')});
  const result = await ff.evaluate(() => {
    const p = window.__webagentPage;
    const {lines} = p.read();
    const ref = Number(lines.find(l => l.includes('Pay now')).match(/^\[(\d+)\]/)[1]);
    const extra = {tab: 3, top: location.href};
    const d = p.describe({ref}, 'ff-nonce-0000000001', extra);
    const bound = {target: {ref}, expect: {digest: d.digest, nonce: 'ff-nonce-0000000001', tab: 3, kind: 'click'}, extra};
    p.click(ref, bound);
    const first = window.paid || 0;
    document.getElementById('price').textContent = 'Total 5 EUR';
    const d2 = p.describe({ref}, 'ff-nonce-0000000002', extra);
    document.getElementById('price').textContent = 'Total 500 EUR';
    let refused = '';
    try { p.click(ref, {...bound, expect: {digest: d2.digest_nearby, nonce: 'ff-nonce-0000000002', tab: 3, kind: 'click', with_nearby: true}}); }
    catch (error) { refused = error.message; }
    return {armable: d.description.armable, first, after: window.paid || 0, refused};
  });
  assert.equal(result.armable, true);
  assert.equal(result.first, 1);
  assert.equal(result.after, 1);
  assert.match(result.refused, /^changed: /);
  await ff.close();
});


// ---- The planner's review cases (0.17.0 round 1), each with its right answer ----
async function set(html) {
  await page.goto(`http://shop.test:${port}/r`);
  await page.evaluate(h => {
    document.getElementById('root').innerHTML = h;
    window.log = [];
    for (const t of ['click', 'change', 'submit', 'keyup', 'keydown']) document.addEventListener(t, e => {
      window.log.push(t + ':' + (e.target.id || e.target.tagName) + ':' + e.isTrusted); if (t === 'submit') e.preventDefault(); });
  }, html);
}
const log = () => page.evaluate(() => window.log.join(' '));
const submits = async () => (await log()).split(' ').filter(e => e.startsWith('submit:')).length;
async function idRef(selector) {
  await driver.read(TAB);
  const {root} = await session.send('DOM.getDocument', {depth: 0});
  const {nodeId} = await session.send('DOM.querySelector', {nodeId: root.nodeId, selector});
  return (await session.send('DOM.describeNode', {nodeId})).node.backendNodeId;
}
// As core.js describes a ref: aimed first.
const clickId = async selector => { const ref = await idRef(selector); await driver.point(TAB, ref); return boundClick(ref, expectOf(await describe({ref}))); };
// Bound typing as core.js sends it: bind, focus, bind, chunks, Enter; unbound on every way out.
async function typeB(ref, text, {submit = false, near = false, plain = false} = {}) {
  const d = plain ? null : await describe({ref});
  const ex = d && expectOf(d, 'type', near);
  try {
    if (ex) await driver.bind(TAB, {ref}, ex, extra());
    await driver.prepareType(TAB, ref, true);
    if (ex) await driver.bind(TAB, {ref}, ex, extra());
    for (const chunk of text.match(/[\s\S]{1,4}/g) || []) await driver.insertText(TAB, chunk);
    if (submit) await driver.key(TAB, 'Enter');
    return ex ? await driver.unbind(TAB) : 'plain';
  } catch (error) { await driver.unbind(TAB).catch(() => {}); return error.message.split(':')[0]; }
}
async function pressB(ref, key) {
  const ex = expectOf(await describe({ref}), 'press');
  try {
    await driver.bind(TAB, {ref}, ex, extra());
    await driver.focus(TAB, ref);
    await driver.bind(TAB, {ref}, ex, extra());
    await driver.key(TAB, key);
    return await driver.unbind(TAB);
  } catch (error) { await driver.unbind(TAB).catch(() => {}); return error.message.split(':')[0]; }
}
const FORM = '<form id=f action="/order" method=post><input id=a name=a aria-label=First><input id=b name=b aria-label=Second>'
  + '<button id=go>Send order</button></form><button id=out>Outside</button>';

await check('review 1, 2: typing in one field, then a bound click or bound typing in another, is done', async () => {
  await set(FORM);
  assert.equal(await typeB(await idRef('#a'), 'hello'), 'done');
  assert.equal(await clickId('#go'), 'done');
  assert.equal(await submits(), 1);
  await set(FORM);
  await typeB(await idRef('#a'), 'hello', {plain: true});
  assert.equal(await clickId('#out'), 'done', 'review 1b');
  await set(FORM);
  assert.equal(await typeB(await idRef('#a'), 'hello'), 'done');
  assert.equal(await typeB(await idRef('#b'), 'you'), 'done');
  assert.equal(await page.evaluate(() => document.getElementById('b').value), 'you');
});

await check('review 3, 4, 5: Enter in a form with a button submits once, bound or not; Tab is done', async () => {
  await set(FORM);
  assert.equal(await typeB(await idRef('#a'), 'hello', {submit: true}), 'done');
  assert.match(await log(), /click:go:true submit:f:true/);
  assert.equal(await submits(), 1);
  await set(FORM);
  assert.equal(await typeB(await idRef('#a'), 'hello', {submit: true, plain: true}), 'plain');
  assert.equal(await submits(), 1, 'review 3b');
  await set(FORM);
  assert.equal(await pressB(await idRef('#a'), 'Enter'), 'done');
  assert.equal(await submits(), 1);
  await set(FORM);
  assert.equal(await pressB(await idRef('#a'), 'Tab'), 'done');
  assert.match(await log(), /keyup:b:true/);
});

await check('review 6, 7: a label with for= ticks its box; the box itself too', async () => {
  await set('<label id=l for=c>I agree</label><p><input id=c type=checkbox></p>');
  assert.equal(await clickId('#l'), 'done');
  assert.equal(await page.evaluate(() => document.getElementById('c').checked), true);
  await set('<label id=l><input id=c type=checkbox>I agree</label>');
  assert.equal(await clickId('#c'), 'done');
  assert.equal(await page.evaluate(() => document.getElementById('c').checked), true);
});

await check('review 8, 9, 10: a span in a submit button, a wrapper round one and a point on it are described as the button', async () => {
  const BUTTON = '<form method=post action=/order><input type=password><button id=go><span id=s>Continue</span></button></form>';
  await set(BUTTON);
  const d = (await describe({ref: await idRef('#s')})).description;
  assert.deepEqual([d.tag, d.role, d.submits], ['button', 'button', true]);
  assert.equal(await clickId('#s'), 'done');
  assert.equal(await submits(), 1);
  await set('<form method=post action=/order><input type=password><div id=w style="display:inline-block;cursor:pointer" onclick="1">'
    + '<button id=go style="width:200px;height:50px">Continue</button></div></form>');
  // Described as core.js does: aimed first, so the aim's choice of the inner button counts.
  const wRef = await idRef('#w');
  await driver.point(TAB, wRef);
  const w = (await describe({ref: wRef})).description;
  assert.deepEqual([w.tag, w.role, w.submits], ['button', 'button', true]);
  assert.equal(await boundClick(wRef, expectOf(await describe({ref: wRef}))), 'done');
  await set(BUTTON);
  const box = await page.locator('#s').boundingBox();
  const p = (await describe({x: box.x + 5, y: box.y + 5})).description;
  assert.deepEqual([p.tag, p.submits], ['button', true]);
});

await check('review 11, 12: what is written in an editable area or a text area is never described', async () => {
  await set('<div>Around <div id=e contenteditable>my private message</div></div>');
  const d = (await describe({ref: await idRef('#e')})).description;
  assert.deepEqual([d.name, d.text], ['', '']);
  assert.doesNotMatch(d.nearby, /private/);
  await set('<section>Head <div contenteditable>private draft</div><textarea>private area default</textarea><button id=go>Send</button></section>');
  await page.evaluate(() => { document.querySelector('textarea').value = 'typed secret'; });
  const n = (await describe({ref: await idRef('#go')})).description.nearby;
  assert.doesNotMatch(n, /private|secret/);
  assert.match(n, /Head/);
});

await check('review 13: a link whose address changes on hover is refused at the press', async () => {
  await set('<a id=k href="#one">Go</a>');
  await page.evaluate(() => { const k = document.getElementById('k'); k.addEventListener('mouseover', () => { k.href = '#pay-all'; }); });
  assert.equal(await clickId('#k'), 'changed');
  assert.notEqual(await page.evaluate(() => location.hash), '#pay-all');
});

await check('review 14: a page busy for 3 s with the target swapped still refuses', async () => {
  await set('<button id=go style="width:200px;height:60px">Go</button><div id=cov style="display:none;position:fixed;inset:0"></div>');
  await page.evaluate(() => { document.getElementById('go').addEventListener('pointerdown', () => {
    document.getElementById('cov').style.display = 'block'; const end = performance.now() + 3000; while (performance.now() < end); }); });
  assert.equal(await clickId('#go'), 'pressed');
  assert.doesNotMatch(await log(), /click:go/);
});

await check('review 15: the person taking over between press and release still gets the release', async () => {
  await set('<button id=go style="width:200px;height:60px">Go</button>');
  const ref = await idRef('#go');
  const d = await describe({ref});
  const sent = [], old = chrome.debugger.sendCommand;
  chrome.debugger.sendCommand = async (t, m, p) => {
    if (m.startsWith('Input.')) sent.push(p.type);
    const result = await old(t, m, p);
    if (p?.type === 'mousePressed') await session.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'a', code: 'KeyA', windowsVirtualKeyCode: 65, timestamp: Date.now() / 1000 - 20});
    return result;
  };
  try { assert.match(await boundClick(ref, expectOf(d)), /took over/); } finally { chrome.debugger.sendCommand = old; }
  assert.deepEqual(sent, ['mouseMoved', 'mousePressed', 'mouseReleased']);
});

await check('review 16: Firefox checks the full digest before the first chunk only (editable area, a counter in nearby)', async () => {
  const ff = await context.newPage();
  await ff.goto(`http://shop.test:${port}/r`);
  for (const f of ['secret.js', 'probe.js', 'describe.js', 'page.js']) await ff.addScriptTag({content: await fs.readFile(new URL(f, here), 'utf8')});
  const out = await ff.evaluate(() => {
    const p = window.__webagentPage, res = [];
    for (const [html, near] of [['<div id=e contenteditable role=textbox aria-label="">x</div>', false],
      ['<section>Note <textarea id=e></textarea><span id=n>0/100</span></section>', true]]) {
      document.getElementById('root').innerHTML = html;
      const e = document.getElementById('e');
      e.addEventListener('input', () => { const n = document.getElementById('n'); if (n) n.textContent = (e.value || '').length + '/100'; });
      const ref = Number(p.read().lines.find(x => /textbox|textarea/i.test(x)).match(/^\[(\d+)\]/)[1]);
      p.prepareType(ref, true);
      const extra = {tab: 3, top: location.href}, nonce = 'ff-nonce-00000000' + res.length + '9';
      const d = p.describe({ref}, nonce, extra);
      const bound = {target: {ref}, expect: {nonce, digest: near ? d.digest_nearby : d.digest, with_nearby: near}, extra};
      try { for (const c of ['abcd', 'efgh', 'ijkl']) p.insertText(c, bound); res.push('done'); } catch (err) { res.push(err.message.slice(0, 40)); }
    }
    return res;
  });
  await ff.close();
  assert.deepEqual(out, ['done', 'done']);
});

await check('a whole ordinary form with every input bound: type, type, drop-down, tick a label, Tab, Enter; and ending with a click', async () => {
  const WHOLE = '<form id=f action="/order" method=post><input id=a name=a aria-label=Name><input id=b name=b aria-label=Street>'
    + '<select id=s aria-label=Size><option>Small</option><option>Large</option></select>'
    + '<label id=l for=c>I agree</label><input id=c type=checkbox name=c><input id=z name=z aria-label=Zip><button id=go>Pay</button></form>';
  for (const ending of ['enter', 'click']) {
    await set(WHOLE);
    assert.equal(await typeB(await idRef('#a'), 'Ann Lee'), 'done', ending);
    assert.equal(await typeB(await idRef('#b'), 'Main St 1'), 'done', ending);
    assert.equal(await typeB(await idRef('#s'), 'Lar'), 'done', ending);
    assert.equal(await clickId('#l'), 'done', ending);
    assert.equal(await pressB(await idRef('#c'), 'Tab'), 'done', ending);
    assert.equal(await typeB(await idRef('#z'), '12345'), 'done', ending);
    assert.equal(ending === 'enter' ? await pressB(await idRef('#z'), 'Enter') : await clickId('#go'), 'done', ending);
    assert.deepEqual(await page.evaluate(() => [a.value, b.value, s.value, c.checked, z.value]), ['Ann Lee', 'Main St 1', 'Large', true, '12345'], ending);
    assert.equal(await submits(), 1, ending);
  }
  // A click handler that renames its button before the submit: still submitted once.
  await set(FORM);
  await page.evaluate(() => { document.getElementById('go').addEventListener('click', e => { e.target.textContent = 'Sending…'; }); });
  assert.equal(await clickId('#go'), 'done');
  assert.equal(await submits(), 1, 'renamed on click');
});


// ---- The planner's review cases, round 2 ----
await check('review R1: a clickable card holding one link is described as the card it is clicked on', async () => {
  await set('<div id=w style="width:400px;height:200px;cursor:pointer;background:#eee"><a href="#help">Help</a></div>');
  await page.evaluate(() => { document.getElementById('w').addEventListener('click', () => window.log.push('card')); });
  const ref = await idRef('#w');
  await driver.point(TAB, ref);
  const d = await describe({ref});
  assert.deepEqual([d.description.tag, d.description.link], ['div', null]);
  assert.equal(await boundClick(ref, expectOf(d)), 'done');
  assert.match(await log(), /card/);
});

await check('review R2: a label split over inline tags stays whole words; boxes are spaced', async () => {
  const names = [];
  for (const html of ['De<b>lete</b> account', '<span>P</span><span>a</span><span>y</span>', '<div>Pay</div><div>now</div>', 'Pay<br>now']) {
    await set(`<button id=go>${html}</button>`);
    names.push((await describe({ref: await idRef('#go')})).description.name);
  }
  assert.deepEqual(names, ['Delete account', 'Pay', 'Pay now', 'Pay now']);
});

await check('review R3: after a finished bound typing the person\'s click and an unbound click reach the page', async () => {
  const PAGE = '<input id=a aria-label=A><button id=out style="width:100px;height:40px">Out</button>';
  await set(PAGE);
  assert.equal(await typeB(await idRef('#a'), 'hey'), 'done');
  await new Promise(done => setTimeout(done, 600));
  const box = await page.locator('#out').boundingBox();
  await page.mouse.click(box.x + 20, box.y + 20);
  assert.match(await log(), /click:out:true/);
  await set(PAGE);
  assert.equal(await typeB(await idRef('#a'), 'hey'), 'done');
  const ref = await idRef('#out');
  await driver.click(TAB, ref, await driver.point(TAB, ref));
  assert.match(await log(), /click:out:true/);
});

await check('review R4: Enter in a field is described as a click on the form\'s default button', async () => {
  await set('<form action="/search" method=get><input id=a aria-label=A><button id=go formaction="/pay-now" formmethod=post>Pay 500</button></form>');
  const d = (await describe({ref: await idRef('#a')})).description;
  assert.deepEqual([d.submits, d.form.action_path, d.form.method, d.search_field, d.submit_name], [true, '/pay-now', 'post', false, 'Pay 500']);
  await set('<form action="/search" method=get><input id=a aria-label=A></form>');
  const q = (await describe({ref: await idRef('#a')})).description;
  assert.deepEqual([q.submits, q.search_field, q.submit_name], [true, true, '']);
});

await check('review R5: a menu that opens on press and blocks the page: the release is refused and the answer says the press arrived', async () => {
  await set('<button id=go style="width:100px;height:40px">Menu</button>');
  await page.evaluate(() => { document.getElementById('go').addEventListener('pointerdown', () => {
    document.body.style.pointerEvents = 'none'; window.log.push('menu-open'); }); });
  assert.equal(await clickId('#go'), 'pressed');
  assert.match(await log(), /menu-open/);
  assert.doesNotMatch(await log(), /click:go/);
});


// ---- 0.17.1: Firefox checks again right before the activating step ----
await check('Firefox (0.17.1): a link changed on mousedown, a form address changed on keydown, a default button\'s formaction, a disabled default button', async () => {
  const ff = await context.newPage();
  await ff.goto(`http://shop.test:${port}/r`);
  for (const f of ['secret.js', 'probe.js', 'describe.js', 'page.js']) await ff.addScriptTag({content: await fs.readFile(new URL(f, here), 'utf8')});
  const out = await ff.evaluate(() => {
    const p = window.__webagentPage, root = document.getElementById('root'), res = {};
    let n = 0;
    const bind = (ref, html) => {
      const nonce = 'ff-a171-nonce-0000' + (++n);
      const extra = {tab: 3, top: location.href};
      const d = p.describe({ref}, nonce, extra);
      return {d, bound: {target: {ref}, expect: {nonce, digest: d.digest, with_nearby: false}, extra}};
    };
    const refOf = name => Number(p.read().lines.find(x => x.includes(name)).match(/^\[(\d+)\]/)[1]);
    const run = fn => { try { fn(); return 'done'; } catch (error) { return error.message.slice(0, 48); } };
    // A link whose address changes on mousedown.
    root.innerHTML = '<a id=k href="#one">Go there</a>';
    document.getElementById('k').addEventListener('mousedown', e => { e.target.href = '#pay-all'; });
    let b = bind(refOf('Go there'));
    res.link = [run(() => p.click(refOf('Go there'), b.bound)), location.hash];
    // A form address changed on keydown.
    const submitted = [];
    const form = html => {
      root.innerHTML = html;
      document.querySelector('form').addEventListener('submit', e => { e.preventDefault();
        submitted.push(e.submitter ? e.submitter.formAction.replace(location.origin, '') : 'none'); });
      const field = document.getElementById('a');
      const ref = refOf('Field');
      p.prepareType(ref, true);
      return {field, ref};
    };
    let f = form('<form action="/order" method=post><input id=a aria-label=Field><button>Pay</button></form>');
    f.field.addEventListener('keydown', () => { f.field.form.action = '/elsewhere'; });
    b = bind(f.ref);
    res.address = [run(() => p.key('Enter', b.bound)), submitted.length];
    // A default button with its own formaction: the submit uses it.
    f = form('<form action="/search" method=get><input id=a aria-label=Field><button formaction="/pay-now" formmethod=post>Pay</button></form>');
    b = bind(f.ref);
    res.formaction = [b.d.description.form.action_path, run(() => p.key('Enter', b.bound)), submitted.slice(-1)[0]];
    // A disabled default button: describe says it does not submit, and Enter sends nothing.
    submitted.length = 0;
    f = form('<form action="/order" method=post><input id=a aria-label=Field><input id=z aria-label=Other><button disabled>Pay</button></form>');
    b = bind(f.ref);
    res.disabled = [b.d.description.submits, run(() => p.key('Enter', b.bound)), submitted.length];
    return res;
  });
  await ff.close();
  assert.deepEqual(out.link, ['changed: the press reached the control and the p', '']);
  assert.deepEqual(out.address, ['changed: the press reached the control and the p', 0]);
  assert.deepEqual(out.formaction, ['/pay-now', 'done', '/pay-now']);
  assert.deepEqual(out.disabled, [false, 'done', 0]);
});

await check('Chrome (0.17.1): after a take-over between press and release, the person\'s next click and an unbound agent click reach the page', async () => {
  await set('<button id=go style="width:200px;height:60px">Go</button><button id=out style="width:100px;height:40px">Out</button>');
  const ref = await idRef('#go');
  const d = await describe({ref});
  const old = chrome.debugger.sendCommand;
  chrome.debugger.sendCommand = async (t, m, p) => {
    const result = await old(t, m, p);
    if (p?.type === 'mousePressed') await session.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'a', code: 'KeyA', windowsVirtualKeyCode: 65, timestamp: Date.now() / 1000 - 20});
    return result;
  };
  try { assert.match(await boundClick(ref, expectOf(d)), /took over/); } finally { chrome.debugger.sendCommand = old; }
  const box = await page.locator('#out').boundingBox();
  await page.mouse.click(box.x + 20, box.y + 20);
  assert.match(await log(), /click:out:true/);
  await page.evaluate(() => { window.log = []; });
  const out = await idRef('#out');
  await driver.click(TAB, out, await driver.point(TAB, out));
  assert.match(await log(), /click:out:true/);
});


// ---- 0.17.1 round 2: what Enter submits, the same in describe, Chrome and Firefox ----
const ENTER_CASES = [];
for (const t of ['text', 'search', 'email', 'tel', 'url', 'password', 'number', 'date', 'datetime-local', 'month', 'week', 'time',
  'checkbox', 'radio', 'range', 'color', 'file']) {
  ENTER_CASES.push([`${t} with a button`, `<form id=f action=/order method=post><input id=a type=${t} aria-label=Field><button>Pay 500</button></form>`]);
  ENTER_CASES.push([`${t} alone`, `<form id=f action=/order method=post><input id=a type=${t} aria-label=Field></form>`]);
}
for (const t of ['submit', 'image', 'reset', 'button']) {
  ENTER_CASES.push([`${t} input in a form`, `<form id=f action=/order method=post><input aria-label=Field><input id=a type=${t} value=Go aria-label=Go><button>Pay 500</button></form>`]);
  ENTER_CASES.push([`${t} input outside a form`, `<form id=f action=/order method=post><input aria-label=Field></form><input id=a type=${t} value=Go aria-label=Go>`]);
}
ENTER_CASES.push(['sign-in with an image button', '<form id=f action=/order method=post><input id=a aria-label=Field><input type=password aria-label=Secret><input id=img type=image alt="Sign in"></form>']);
ENTER_CASES.push(['image button before a button', '<form id=f action=/order method=post><input id=a aria-label=Field><input id=img type=image alt="Sign in" formaction=/img><button id=b2 formaction=/b2>Other</button></form>']);
ENTER_CASES.push(['button outside with form=', '<form id=f action=/order method=post><input id=a aria-label=Field><input type=password aria-label=Secret></form><button id=out form=f>Pay 500</button>']);
ENTER_CASES.push(['two text fields, no button', '<form id=f action=/order method=post><input id=a aria-label=Field><input aria-label=Other></form>']);
ENTER_CASES.push(['user and password, no button', '<form id=f action=/order method=post><input id=a aria-label=Field><input type=password aria-label=Secret></form>']);
ENTER_CASES.push(['text and checkbox, no button', '<form id=f action=/order method=post><input id=a aria-label=Field><input type=checkbox aria-label=Box></form>']);
ENTER_CASES.push(['button in a disabled fieldset', '<form id=f action=/order method=post><input id=a aria-label=Field><fieldset disabled><button>Pay 500</button></fieldset></form>']);
ENTER_CASES.push(['disabled button', '<form id=f action=/order method=post><input id=a aria-label=Field><button disabled>Pay 500</button></form>']);

await check('Enter on every field type: describe\'s enter_submits is what real Chrome does, and Firefox does the same', async () => {
  const wrong = [];
  for (const [name, html] of ENTER_CASES) {
    await set(html);
    await page.evaluate(() => { document.addEventListener('submit', e => { window.log.push('by:' + (e.submitter?.id || e.submitter?.tagName || 'none')); }); });
    const ref = await idRef('#a');
    const d = (await describe({ref})).description;
    await driver.focus(TAB, ref);
    await driver.key(TAB, 'Enter');
    await new Promise(done => setTimeout(done, 60));
    const chrome = await submits();
    const pressed = / input /.test(name + ' ');
    if (!pressed && Number(d.enter_submits) !== chrome) wrong.push(`${name}: described ${d.enter_submits}, Chrome ${chrome}`);
    if (d.enter_submits && d.submit_name !== 'Pay 500' && /with a button/.test(name)) wrong.push(`${name}: submit_name ${d.submit_name}`);
    if (d.type !== 'checkbox' && d.type !== 'radio' && d.type !== 'range' && /^(text|search|email|tel|url|password|number|date|datetime-local|month|week|time) /.test(name)
      && d.submits !== d.enter_submits) wrong.push(`${name}: submits ${d.submits}`);
    ENTER_CASES.find(c => c[0] === name)[2] = (await log()).split(' ').filter(e => /^(submit|by):/.test(e) || (/^click:/.test(e) && (!/^click:a:/.test(e) || / input /.test(name + ' ')))).map(e => e.split(':').slice(0, 2).join(':')).join(' ');
  }
  assert.deepEqual(wrong, []);
  // Firefox's page.js on the same forms.
  const ff = await context.newPage();
  await ff.goto(`http://shop.test:${port}/r`);
  for (const f of ['secret.js', 'probe.js', 'describe.js', 'page.js']) await ff.addScriptTag({content: await fs.readFile(new URL(f, here), 'utf8')});
  const firefox = await ff.evaluate(cases => cases.map(([name, html, chrome]) => {
    document.getElementById('root').innerHTML = html;
    const seen = [];
    // Compared: every click (the default button's too, since 0.18.0), what is submitted and by which button.
    // Chrome's click on a colour or file field itself opens a picker; Firefox does nothing there (docs).
    const note = e => { if (e.type === 'click' && e.target.id === 'a' && !/ input /.test(name + ' ')) return;
      seen.push(e.type + ':' + (e.target.id || e.target.tagName));
      if (e.type === 'submit') { seen.push('by:' + (e.submitter?.id || e.submitter?.tagName || 'none')); e.preventDefault(); } };
    for (const t of ['click', 'submit']) document.addEventListener(t, note);
    const field = document.getElementById('a');
    field.focus();
    window.__webagentPage.key('Enter', null);
    for (const t of ['click', 'submit']) document.removeEventListener(t, note);
    return seen.join(' ') === chrome ? null : `${name}: Firefox ${seen.join(' ')}, Chrome ${chrome}`;
  }).filter(Boolean), ENTER_CASES);
  await ff.close();
  assert.deepEqual(firefox, []);
});

await check('Enter on a checkbox in a form with a Pay button: free to tick, but its Enter is judged as the button', async () => {
  await set('<form id=f action=/pay method=post><input id=c type=checkbox aria-label=Agree><button>Pay 500</button></form>');
  const ref = await idRef('#c');
  const d = (await describe({ref})).description;
  assert.deepEqual([d.submits, d.enter_submits, d.submit_name, d.form.action_path], [false, true, 'Pay 500', '/pay']);
  assert.equal(await pressB(ref, 'Enter'), 'done');
  assert.equal(await submits(), 1);
});

// ---- 0.18.0 ----
const FF = async html => {
  const ff = await context.newPage();
  await ff.goto(`http://shop.test:${port}/r`);
  for (const f of ['secret.js', 'probe.js', 'describe.js', 'page.js']) await ff.addScriptTag({content: await fs.readFile(new URL(f, here), 'utf8')});
  return ff;
};
const BUTTON_PAGES = [
  ['a page that acts only on the button\'s click handler', '<form id=f action=/pay method=post><input id=a aria-label=Name><button id=go type=submit>Pay 500</button></form><script>document.getElementById("go").addEventListener("click", e => { window.log.push("handler:go"); })</script>'],
  ['a click handler that cancels the click', '<form id=f action=/pay method=post><input id=a aria-label=Name><button id=go>Pay 500</button></form><script>document.getElementById("go").addEventListener("click", e => { window.log.push("handler:go"); e.preventDefault(); })</script>'],
  ['a normal form', '<form id=f action=/pay method=post><input id=a aria-label=Name><button id=go>Pay 500</button></form>'],
];
const runScripts = () => { for (const old of document.querySelectorAll('#root script')) { const n = document.createElement('script'); n.textContent = old.textContent; old.replaceWith(n); } };
await check('Firefox\'s Enter clicks the default button as Chrome does: its handler runs, a cancelled click submits nothing, once with that submitter', async () => {
  const chrome = [];
  for (const [, html] of BUTTON_PAGES) {
    await set(html);
    await page.evaluate(runScripts);
    await page.evaluate(() => document.addEventListener('submit', e => window.log.push('by:' + (e.submitter?.id || 'none'))));
    const ref = await idRef('#a');
    await driver.focus(TAB, ref);
    await driver.key(TAB, 'Enter');
    await new Promise(done => setTimeout(done, 60));
    chrome.push((await log()).split(' ').filter(e => /^(click|submit|by|handler):/.test(e)).map(e => e.split(':').slice(0, 2).join(':')).join(' '));
  }
  assert.deepEqual(chrome, ['handler:go click:go submit:f by:go', 'handler:go click:go', 'click:go submit:f by:go']);
  const ff = await FF();
  const firefox = await ff.evaluate(([pages, run]) => pages.map(([, html]) => {
    document.getElementById('root').innerHTML = html;
    window.log = [];
    new Function(run)();
    const note = e => { window.log.push(e.type + ':' + (e.target.id || e.target.tagName)); if (e.type === 'submit') { window.log.push('by:' + (e.submitter?.id || 'none')); e.preventDefault(); } };
    for (const t of ['click', 'submit']) document.addEventListener(t, note);
    document.getElementById('a').focus();
    window.__webagentPage.key('Enter', null);
    for (const t of ['click', 'submit']) document.removeEventListener(t, note);
    return window.log.join(' ');
  }), [BUTTON_PAGES, `(${runScripts})()`]);
  await ff.close();
  assert.deepEqual(firefox, chrome);
});

await check('F1: names that shadow built-ins (a form field getRootNode or querySelectorAll, a document image querySelectorAll) leave the description right', async () => {
  const pages = [
    '<form id=f action="/pay" method=post><input id=a aria-label=First><input name=getRootNode type=hidden value=x><button id=go>Pay 500</button></form>',
    '<form id=f action="/pay" method=post><input id=a aria-label=First><input name=querySelectorAll type=hidden value=x><button id=go>Pay 500</button></form>',
    '<img name=querySelectorAll src=""><img name=getRootNode src=""><form id=f action="/pay" method=post><input id=a aria-label=First><button id=go>Pay 500</button></form>',
  ];
  for (const html of pages) {
    await set(html);
    const ref = await idRef('#a');
    const d = (await describe({ref})).description;
    assert.deepEqual([d.enter_submits, d.submit_name, d.form.action_path, d.form.method], [true, 'Pay 500', '/pay', 'post'], html);
    assert.equal(await pressB(ref, 'Enter'), 'done', html);
    assert.equal(await submits(), 1, html);
  }
  const ff = await FF();
  const firefox = await ff.evaluate(list => list.map(html => {
    document.getElementById('root').innerHTML = html;
    let sent = '';
    const note = e => { sent += 'submit by ' + (e.submitter?.id || 'none') + ';'; e.preventDefault(); };
    document.addEventListener('submit', note);
    document.getElementById('a').focus();
    window.__webagentPage.key('Enter', null);
    document.removeEventListener('submit', note);
    return sent;
  }), pages);
  await ff.close();
  assert.deepEqual(firefox, ['submit by go;', 'submit by go;', 'submit by go;']);
});

await check('Firefox: Enter and the Enter rule for a form inside a same-origin frame (audit of 0.18.0)', async () => {
  const ff = await FF();
  const out = await ff.evaluate(async () => {
    document.getElementById('root').innerHTML = '<iframe id=fr srcdoc="<form id=f action=/pay method=post><input id=a aria-label=Name><button id=go>Pay 500</button></form>"></iframe>';
    const fr = document.getElementById('fr');
    await new Promise(done => fr.addEventListener('load', done, {once: true}));
    const doc = fr.contentDocument;
    const field = doc.getElementById('a');
    const rule = window.__webagentDescribe.enterSubmit(field);
    let sent = '';
    doc.addEventListener('submit', e => { sent += 'submit by ' + (e.submitter?.id || 'none') + ';'; e.preventDefault(); });
    field.focus();
    let error = null;
    try { window.__webagentPage.key('Enter', null); } catch (e) { error = e.message; }
    return {submits: rule.submits, button: rule.button?.id, sent, error};
  });
  await ff.close();
  assert.deepEqual(out, {submits: true, button: 'go', sent: 'submit by go;', error: null});
});

await check('Firefox, form in a same-origin frame: Enter with no button, describe, and a bound type with submit (audit of 0.18.0)', async () => {
  const ff = await FF();
  const out = await ff.evaluate(async () => {
    const frame = async html => {
      document.getElementById('root').innerHTML = `<iframe id=fr srcdoc="${html}"></iframe>`;
      const fr = document.getElementById('fr');
      await new Promise(done => fr.addEventListener('load', done, {once: true}));
      const doc = fr.contentDocument;
      doc.sent = '';
      doc.addEventListener('submit', e => { doc.sent += 'submit by ' + (e.submitter?.id || 'none') + ';'; e.preventDefault(); });
      return doc;
    };
    const refOf = name => Number(window.__webagentPage.read().lines.join('\n').match(new RegExp('\\[(\\d+)\\][^\\n]*"' + name + '"'))[1]);
    const result = {};
    // One text field and no button: Enter submits once.
    let doc = await frame('<form id=f action=/s><input id=a aria-label=Search></form>');
    doc.getElementById('a').focus();
    try { window.__webagentPage.key('Enter', null); result.nobutton = doc.sent; } catch (e) { result.nobutton = 'ERR ' + e.message; }
    // describe on the field.
    doc = await frame('<form id=f action=/pay method=post><input id=a aria-label=Name><button id=go>Pay 500</button></form>');
    const ref = refOf('Name');
    const nonce = 'test-nonce-ff-frame';
    let d;
    try { d = window.__webagentPage.describe({ref}, nonce, {}); result.describe = [d.description.enter_submits, d.description.submit_name]; }
    catch (e) { result.describe = 'ERR ' + e.message; }
    // A bound type with submit, page unchanged.
    const bound = {target: {ref}, extra: {}, expect: {nonce, digest: d?.digest, with_nearby: false}};
    try {
      window.__webagentPage.prepareType(ref, true);
      window.__webagentPage.insertText('hey', bound);
      window.__webagentPage.key('Enter', bound);
      result.bound = [doc.getElementById('a').value, doc.sent];
    } catch (e) { result.bound = 'ERR ' + e.message; }
    return result;
  });
  await ff.close();
  assert.deepEqual(out, {nobutton: 'submit by none;', describe: [true, 'Pay 500'], bound: ['hey', 'submit by go;']});
});

await check('F2: an error inside the guard\'s check refuses the event; the person\'s own click still reaches the page', async () => {
  await fresh();
  await reset();
  const ref = await refOf('Pay now');
  const d = await describe({ref});
  const {frameTree} = await session.send('Page.getFrameTree');
  const {executionContextId} = await session.send('Page.createIsolatedWorld', {frameId: frameTree.frame.id, worldName: 'webagent-overlay'});
  const broke = await session.send('Runtime.evaluate', {contextId: executionContextId, returnByValue: true,
    expression: 'window.__webagentDescribe.recheck = () => { throw new Error("broken by the page"); }; typeof window.__webagentArm'});
  assert.equal(broke.result.value, 'object');
  assert.notEqual(await boundClick(ref, expectOf(d)), 'done');
  assert.equal((await state()).paid, 0);
  // The person's click, outside any armed window, is never judged by the broken check.
  const box = await page.locator('#link').boundingBox();
  for (const type of ['mousePressed', 'mouseReleased']) {
    await session.send('Input.dispatchMouseEvent', {type, x: box.x + 5, y: box.y + 5, button: 'left', clickCount: 1});
  }
  assert.ok((await state()).seen.includes('click:link'));
  // Firefox: an error in the check before the events is a refusal (changed), and none is sent.
  const ff = await FF();
  const answer = await ff.evaluate(() => {
    document.getElementById('root').innerHTML = '<button id=b onclick="window.hit=1">Pay</button>';
    const D = window.__webagentDescribe;
    const id = 'test-nonce-ff-f2';
    const read = window.__webagentPage.read().lines.join('\n');
    const ref = Number(read.match(/\[(\d+)\] button "Pay"/)[1]);
    const out = window.__webagentPage.describe({ref}, id, {});
    D.recheck = () => { throw new TypeError('broken by the page'); };
    try { window.__webagentPage.click(ref, {target: {ref}, extra: {}, expect: {nonce: id, digest: out.digest, with_nearby: false}}); return 'sent'; }
    catch (e) { return e.message.slice(0, 40) + (window.hit ? ' HIT' : ''); }
  });
  await ff.close();
  assert.match(answer, /^changed: the target/, answer);
});

await browser.close();
server.close();
console.log(results.join('\n'));
if (results.some(line => line.startsWith('FAIL'))) process.exit(1);
