// What the extension reads, pictures and types in fields that hold a secret (0.20.0), on real pages: the
// real Chrome driver on Chromium's own DevTools session, and Firefox's page.js in the page.
// PLAYWRIGHT_MODULE=… node web/browser-extension/secret.browser.test.mjs
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs/promises';

const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const here = new URL('.', import.meta.url);
const box = '<input maxlength=1 value=7 style="width:20px">';
const PAGES = {
  '/names': `<input name=otp_code value=777111><input id=userOtp value=777112><input placeholder="Verification code" value=777113>
    <label for=l>Security code</label><input id=l value=777114><label>PIN <input value=777115></label><span id=s>CVC</span><input aria-labelledby=s value=777116>
    <input name=code value=777117><input name=token value=777118><input autocomplete=one-time-code value=777119>
    <input name=otp role=group value=777120><input name=otp type=number value=777121><div contenteditable role=textbox aria-label="One-time code">777122</div>
    <input name=city value=Paris><input name=code placeholder="Discount code" value=SPRING><input name=postcode value=AB12><textarea name=code>let it</textarea>`,
  '/boxes': `<input name=city value=Paris>${box.repeat(6)}`,
  '/sudoku': box.repeat(81),
  '/closed': `<input name=city value=Paris><div id=host></div><script>host.attachShadow({mode:'closed'}).innerHTML='<label>Login code <input value=777111></label>'</script>`,
  '/open': `<div id=host></div><script>host.attachShadow({mode:'open'}).innerHTML='<input name=otp value=777111>'</script>`,
  '/frame': '<input name=city value=Paris><iframe src="/inner" width=400 height=100></iframe>',
  '/inner': '<input name=otp_code value=777111><input name=street value=Main>',
  '/shown': '<input id=p type=password value=777111><button onclick="p.type=\'text\'">Show</button>',
  '/renamed': '<input id=otp value=777111>',
};
const MORE = {
  '/around': `<label>Verification code ${box.repeat(6)}</label><label><input type=radio> Text me a code <input name=otp value=777111></label>
    <div role=button tabindex=0>Card number <input name=cardnumber value=777112></div><h2>Your PIN <input name=pin value=777113></h2><a href="#">Pay <input name=cvc value=777114></a>
    <span id=w>Word <input name=otp value=777115></span><button aria-labelledby=w>x</button><div onclick="1" style="cursor:pointer">Open <span contenteditable aria-label="One-time code">777116</span></div>`,
  '/slots': `<div id=a><input name=otp value=777111></div><div id=b><input name=otp value=777112></div><div id=c><input name=otp value=777113></div>
    <div role=button aria-owns=o>Use <span hidden>not shown</span></div><input id=o name=otp value=777114>
    <div onclick="1" style="cursor:pointer">Exp <select autocomplete=cc-exp-month><option>777115</select></div><script>
    a.attachShadow({mode:'open'}).innerHTML='<button>Card <slot></slot></button>';b.attachShadow({mode:'open'}).innerHTML='<label><input type=radio>Text me <slot></slot></label>';
    c.attachShadow({mode:'closed'}).innerHTML='<h2>Code <slot></slot></h2>'</script>`,
  '/dates': '<input type=date name=birthday value=2027-05-17><input type=time name=at value=13:45><input name=city value=Paris>',
  '/roles': `<input name=otp role=button value=777111><input name=otp role=link value=777112><input name=otp role=switch value=777113><input disabled role=presentation name=otp value=777114>
    <textarea disabled role=none name=otp>777115</textarea><div role=group contenteditable aria-label="One-time code">777116</div><textarea role=group name=otp>777117</textarea>
    <select size=3 autocomplete=cc-exp-month><option>7771181<option selected>7771182</select><select autocomplete=cc-exp-year><option>7771183</select>`,
  '/closed-shown': `<div id=host></div><script>const r=host.attachShadow({mode:'closed'});r.innerHTML='<input type=password value=777111>';window.show=()=>{r.firstChild.type='text'}</script>`,
  '/forms': `<form>${box.repeat(6)}</form>`.repeat(3),
  '/hidden-boxes': box.repeat(6) + `<div style="display:none">${box.repeat(12)}</div>`,
};
Object.assign(PAGES, MORE);
const server = http.createServer((req, res) => {
  res.setHeader('content-type', 'text/html');
  res.end(`<!doctype html><style>body{margin:0}</style>${PAGES[new URL(req.url, 'http://x').pathname] || ''}`);
});
await new Promise(done => server.listen(0, '127.0.0.1', done));
const base = `http://shop.test:${server.address().port}`;
const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined, args: ['--host-resolver-rules=MAP shop.test 127.0.0.1']});
let failures = 0;
const check = async (name, fn) => {
  try { await fn(); console.log('ok -', name); } catch (error) { failures += 1; console.log('not ok -', name, '\n  ', error.message); }
};

const listener = {addListener() {}};
let session, page;
globalThis.chrome = {
  runtime: {getURL: file => new URL(file, here).href},
  storage: {session: {get: async () => ({})}, local: {get: async () => ({})}},
  tabs: {onRemoved: listener, onUpdated: listener, get: async id => ({id, url: page.url(), status: 'complete'})},
  debugger: {onDetach: listener, onEvent: listener, attach: async () => {}, detach: async () => {},
    sendCommand: (_, method, params) => session.send(method, params)},
};
globalThis.fetch = async url => ({text: () => fs.readFile(new URL(url), 'utf8')});
const {driver} = await import('./driver-cdp.js');
driver.init({userSignal() {}, paused: async () => false});
const scripts = await Promise.all(['secret.js', 'probe.js', 'describe.js', 'testing.js', 'page.js', 'overlay.js'].map(file => fs.readFile(new URL(file, here), 'utf8')));
const ALLOWED = {sites: ['shop.test'], blocked: []};
let tab = 0;

// Each browser: open(path), read() → its text, prepare(part of a line) → whether the caption shows dots.
const chrome = {
  async open(path) { tab += 1; await page.goto(base + path); await driver.attach(tab, []); },
  async read() { return (await driver.read(tab)).lines; },
  async prepare(ref) { return driver.prepareType(tab, ref, true); },
};
const firefox = {
  async open(path) { await page.goto(base + path); for (const content of scripts) await page.addScriptTag({content}); },
  async read() { return page.evaluate(() => window.__webagentPage.read().lines); },
  async prepare(ref) { return page.evaluate(its => window.__webagentPage.prepareType(its, true), ref); },
};
const refOf = (lines, part) => Number(lines.find(line => line.includes(part)).match(/^\[(\d+)\]/)[1]);

for (const [name, its, width] of [['Chrome', chrome, 900], ['Firefox', firefox, 390]]) {
  const context = await browser.newContext({viewport: {width, height: 700}});
  page = await context.newPage();
  session = await context.newCDPSession(page);
  const masked = () => page.evaluate(() => window.__webagentOverlay.mask({sites: ['shop.test'], blocked: []}));

  await check(`${name}: codes known by name, label and placeholder are dots, other fields are not`, async () => {
    await its.open('/names');
    const text = (await its.read()).join('\n');
    assert.doesNotMatch(text, /7771/, text);
    for (const plain of ['Paris', 'SPRING', 'AB12']) assert.match(text, new RegExp(plain));
    assert.match(text, /let it|textbox ""/);
  });
  await check(`${name}: the caption shows dots for a code and letters for a city`, async () => {
    await its.open('/names');
    const lines = await its.read();
    assert.equal(await its.prepare(refOf(lines, 'Verification code')), true);
    assert.equal(await its.prepare(refOf(lines, 'Discount code')), false);
  });
  await check(`${name}: a row of boxes is a code, a sudoku is not`, async () => {
    await its.open('/boxes');
    const lines = await its.read();
    assert.doesNotMatch(lines.join('\n'), /"7"/);
    assert.equal(lines.filter(line => line.includes('"•"')).length, 6);
    assert.equal(await its.prepare(refOf(lines, '•')), true);
    await its.open('/sudoku');
    assert.equal((await its.read()).filter(line => line.includes('"7"')).length, 81);
  });
  await check(`${name}: in shadow roots and frames`, async () => {
    for (const path of ['/open', '/frame', '/closed']) {
      await its.open(path);
      const text = (await its.read()).join('\n');
      assert.doesNotMatch(text, /777111/, path);
      if (path === '/frame') assert.match(text, /Paris[^]*Main/);
    }
  });
  await check(`${name}: a password the page turned into plain letters, and a field that changed its name, stay secret`, async () => {
    await its.open('/shown');
    await page.click('button');
    await page.waitForTimeout(50);
    assert.doesNotMatch((await its.read()).join('\n'), /777111/);
    await its.open('/renamed');
    await its.read();
    await page.evaluate(() => { document.querySelector('input').id = 'city'; });
    assert.doesNotMatch((await its.read()).join('\n'), /777111/);
  });
  await check(`${name}: nothing a code field holds is in another element's name, whatever its role`, async () => {
    for (const path of ['/around', '/roles', '/slots']) {
      await its.open(path);
      const text = (await its.read()).join('\n');
      assert.doesNotMatch(text, /7771|code 7|\b7 7\b/, text);
      if (path === '/around') for (const plain of ['Text me a code', 'Card number', 'Your PIN', 'Word']) assert.match(text, new RegExp(plain), text);
    }
  });
  await check(`${name}: dates are no secret; boxes count by form and as shown`, async () => {
    await its.open('/dates');
    const text = (await its.read()).join('\n');
    assert.doesNotMatch(text, /•/, text);
    assert.match(text, /2027[^]*Paris/);
    for (const [path, count] of [['/forms', 18], ['/hidden-boxes', 6]]) {
      await its.open(path);
      assert.equal((await its.read()).filter(line => line.includes('"•"')).length, count, path);
    }
  });
  await check(`${name}: a card's month is chosen with dots in the caption`, async () => {
    await its.open('/roles');
    assert.equal(await its.prepare(refOf((await its.read()).filter(line => line.includes('combobox')), 'combobox')), true);
  });
  if (its === chrome) await check('Chrome: a password in a closed part stays secret when its page shows it', async () => {
    await its.open('/closed-shown');
    await its.read();
    await page.evaluate(() => window.show());
    assert.doesNotMatch((await its.read()).join('\n'), /777111/);
    assert.match((await driver.shot(tab, ALLOWED)).refused, /closed/);
  });
  if (its === firefox) {
    await check('a picture covers every code field, and nothing else', async () => {
      await its.open('/names');
      assert.equal((await masked()).boxes, 12);
      await its.open('/boxes');
      assert.equal((await masked()).boxes, 6);
      await its.open('/sudoku');
      assert.equal((await masked()).boxes, 0);
      await its.open('/frame');
      assert.equal((await masked()).boxes, 1);
    });
  } else {
    await check('Chrome: its picture too, and none where a closed part holds a code', async () => {
      await its.open('/names');
      const shot = await driver.shot(tab, ALLOWED);
      assert.equal(shot.covered, 12, JSON.stringify(shot).slice(0, 200));
      await its.open('/closed');
      assert.match((await driver.shot(tab, ALLOWED)).refused, /closed/);
    });
  }
  await context.close();
}
await browser.close();
server.close();
process.exit(failures ? 1 : 0);
