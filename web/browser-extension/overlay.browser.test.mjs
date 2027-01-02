// overlay.js's screenshot cover on real pages (0.12.0): what mask() covers, when masked() says the
// cover does not hold, and that unmask() leaves nothing. Chromium, at desktop and phone width.
// PLAYWRIGHT_MODULE=… node web/browser-extension/overlay.browser.test.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const overlay = (await Promise.all(['secret.js', 'overlay.js'].map(file => fs.readFile(new URL(file, import.meta.url), 'utf8')))).join('\n');
const probeSource = await fs.readFile(new URL('./probe.js', import.meta.url), 'utf8');

const ALLOWED = {sites: ['shop.test'], blocked: ['app.test']};
const PAGES = {
  'http://shop.test/page': `<style>body{margin:0}</style>
    <input id=pw type=password style="position:absolute;left:20px;top:20px;width:120px;height:24px">
    <input id=card autocomplete=cc-number style="position:absolute;left:20px;top:60px;width:120px;height:24px">
    <input id=name style="position:absolute;left:20px;top:100px;width:120px;height:24px">
    <iframe id=other src="http://other.test/frame" style="position:absolute;left:160px;top:20px;width:100px;height:80px;border:0"></iframe>
    <iframe id=app src="http://app.test/frame" style="position:absolute;left:160px;top:120px;width:100px;height:60px;border:0"></iframe>
    <iframe id=same src="http://shop.test/inner" style="position:absolute;left:20px;top:200px;width:200px;height:100px;border:0"></iframe>`,
  'http://shop.test/inner': '<style>body{margin:0}</style><input id=ipw type=password style="position:absolute;left:10px;top:10px;width:80px;height:20px">',
  'http://other.test/frame': '<p>Other site</p>',
  'http://app.test/frame': '<p>App</p>',
  'http://shop.test/turned': `<style>body{margin:0}</style>
    <iframe id=half src="http://shop.test/card" style="position:absolute;left:0;top:0;width:200px;height:100px;border:0;transform:scale(.5);transform-origin:0 0"></iframe>
    <div style="position:absolute;left:0;top:150px;transform:rotate(180deg)"><iframe id=turn src="http://shop.test/card" style="width:200px;height:100px;border:0;display:block"></iframe></div>
    <div style="position:absolute;left:150px;top:260px;transform:translate(10px,10px)"><iframe id=moved src="http://shop.test/card" style="width:200px;height:100px;border:0;display:block"></iframe></div>`,
  'http://shop.test/card': '<style>body{margin:0}</style><select id=exp autocomplete=cc-exp-month style="position:absolute;left:150px;top:70px;width:40px;height:20px"><option>01</select>',
  'http://shop.test/faded': '<style>body *, webagent-overlay{opacity:.01 !important}</style><input type=password style="position:absolute;left:20px;top:20px">',
  'http://shop.test/after': `<input type=password style="position:absolute;left:20px;top:20px">`,
  'http://shop.test/tall': '<input type=password style="position:absolute;left:0;top:0;width:100px;height:3000px">',
  'http://shop.test/slotted': `<style>body{margin:0}</style><div id=wrap style="position:absolute;left:0;top:0"><iframe id=slot src="http://shop.test/card" style="width:200px;height:100px;border:0;display:block"></iframe></div>
    <script>wrap.attachShadow({mode:'open'}).innerHTML='<div style="transform:rotate(180deg)"><slot></slot></div>'</script>`,
  'http://shop.test/plain': '<style>body{margin:0}</style><div id=under style="position:fixed;inset:0;background:#eee"></div>',
  'http://shop.test/modal': '<dialog id=d><input type=password></dialog><script>d.showModal()</script>',
  'http://shop.test/above': `<input type=password style="position:absolute;left:20px;top:20px">
    <script>const o=document.createElement('div');o.style.cssText='position:fixed;inset:0;z-index:2147483647';
    setTimeout(()=>document.documentElement.append(o),50)</script>`,
};

const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined});
let failures = 0;
const check = async (name, fn) => {
  try { await fn(); console.log('ok -', name); } catch (error) { failures += 1; console.log('not ok -', name, '\n  ', error.message); }
};

for (const [width, height] of [[1280, 800], [390, 844]]) {
  const page = await browser.newPage({viewport: {width, height}});
  await page.route('**/*', route => {
    const url = route.request().url().replace(/\/$/, '');
    route.fulfill({status: PAGES[url] ? 200 : 404, contentType: 'text/html', body: PAGES[url] || ''});
  });
  const load = async url => {
    await page.goto(url, {waitUntil: 'load'});
    await page.addScriptTag({content: overlay});
    await page.waitForTimeout(100);
  };
  // mask() also gives each box's place (0.18.0, for browser_test pixels): one per box drawn.
  const count = put => { assert.equal(put.rects.length, put.boxes); assert.ok(put.rects.every(r => r.width > 0 && r.height > 0)); return {boxes: put.boxes}; };
  const call = (method, arg) => page.evaluate(([m, a]) => window.__webagentOverlay[m](a), [method, arg]);
  // What is at a point: the overlay's host while covered, the page's own element otherwise.
  const at = (x, y) => page.evaluate(([px, py]) => {
    const el = document.elementFromPoint(px, py);
    return el?.tagName === 'WEBAGENT-OVERLAY' ? 'cover' : el?.id || el?.tagName;
  }, [x, y]);
  const tag = `${width}px`;

  await check(`${tag} covers secret fields, other sites' and the app's frames, and secrets in an allowed frame`, async () => {
    await load('http://shop.test/page');
    assert.deepEqual(count(await call('mask', ALLOWED)), {boxes: 5});
    assert.equal(await call('masked', ALLOWED), true);
    assert.equal(await at(80, 32), 'cover');            // password
    assert.equal(await at(80, 72), 'cover');            // card number
    assert.equal(await at(80, 112), 'name');            // an ordinary field stays visible
    assert.equal(await at(210, 60), 'cover');           // other.test frame
    assert.equal(await at(210, 150), 'cover');          // the app's own host in a frame
    assert.equal(await at(70, 220), 'cover');           // password inside the shop.test frame
    assert.equal(await at(180, 280), 'same');           // the rest of the shop.test frame is shown
    await call('unmask');
    assert.equal(await at(80, 32), 'pw');
    assert.equal(await call('masked', ALLOWED), 'the page replaced the cover');
  });
  await check(`${tag} a page that moves after the cover was drawn is caught`, async () => {
    await load('http://shop.test/page');
    await call('mask', ALLOWED);
    await page.evaluate(() => { document.getElementById('pw').style.top = '300px'; });
    assert.equal(await call('masked', ALLOWED), 'the page moved while it was being covered');
    await call('unmask');
  });
  await check(`${tag} a secret field in a modal dialog (above everything) is refused`, async () => {
    await load('http://shop.test/modal');
    assert.match((await call('mask', ALLOWED)).refused, /shown above everything else/);
  });
  await check(`${tag} a page element drawn over the cover is caught`, async () => {
    await load('http://shop.test/above');
    await page.waitForTimeout(150);
    // Added before the cover: the cover goes after it, so it lies below the cover.
    await call('mask', ALLOWED);
    assert.equal(await call('masked', ALLOWED), true);
    // Added after it, at the same z-index, in <body>: still below (the cover is last of all).
    await page.evaluate(() => { const o = document.createElement('div');
      o.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:#fff'; document.body.append(o); });
    assert.equal(await call('masked', ALLOWED), true);
    // In the top layer (a popover) over a box: drawn above any z-index.
    await page.evaluate(() => { const o = document.createElement('div'); o.popover = 'manual';
      o.style.cssText = 'inset:0;width:100vw;height:100vh;margin:0'; document.body.append(o); o.showPopover(); });
    assert.match(await call('masked', ALLOWED), /shown above everything else/);
    await call('unmask');
  });
  await check(`${tag} a frame on a listed site the call may not use is covered`, async () => {
    await load('http://shop.test/page');
    assert.deepEqual(count(await call('mask', {sites: [], blocked: ['app.test']})), {boxes: 5});
    assert.equal(await at(180, 280), 'cover');
    await call('unmask');
  });
  await check(`${tag} a frame that is scaled or turned is covered whole; a moved one is looked into`, async () => {
    await load('http://shop.test/turned');
    assert.deepEqual(count(await call('mask', ALLOWED)), {boxes: 3});
    assert.equal(await call('masked', ALLOWED), true);
    assert.equal(await at(20, 20), 'cover');           // the scaled frame's corner, far from its field
    assert.equal(await at(20, 170), 'cover');          // the turned frame, anywhere in it
    assert.equal(await at(170, 280), 'moved');         // translated frame: only its field is covered
    assert.equal(await at(330, 350), 'cover');         // its cc-exp-month select
    await call('unmask');
  });
  await check(`${tag} a frame shown through a slot inside a turned box is covered whole`, async () => {
    await load('http://shop.test/slotted');
    assert.deepEqual(count(await call('mask', ALLOWED)), {boxes: 1});
    assert.equal(await at(20, 20), 'cover');
    await call('unmask');
  });
  await check(`${tag} page CSS that fades everything does not fade the cover`, async () => {
    await load('http://shop.test/faded');
    await call('mask', ALLOWED);
    assert.equal(await call('masked', ALLOWED), true);
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('webagent-overlay')).opacity), '1');
    // The host's own `all:initial !important` wins over page rules on it.
    await page.addStyleTag({content: 'webagent-overlay{filter:opacity(0) !important;clip-path:inset(50%) !important}'});
    assert.equal(await call('masked', ALLOWED), true);
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('webagent-overlay')).filter), 'none');
    await call('unmask');
    // A fade on <html> fades the cover with it: refused, never passed.
    await load('http://shop.test/faded');
    await page.addStyleTag({content: 'html{opacity:.5}'});
    await call('mask', ALLOWED);
    assert.equal(await call('masked', ALLOWED), 'the page changes how the cover is drawn');
    await call('unmask');
  });
  await check(`${tag} a click-through element put after the cover is caught`, async () => {
    await load('http://shop.test/after');
    await call('mask', ALLOWED);
    await page.evaluate(() => { const o = document.createElement('div');
      o.style.cssText = 'position:fixed;inset:0;z-index:2147483647;pointer-events:none;background:#fff'; document.documentElement.append(o); });
    assert.equal(await call('masked', ALLOWED), 'the page put something after the cover');
    await call('unmask');
  });
  await check(`${tag} a box taller than the window is checked on its part inside it`, async () => {
    await load('http://shop.test/tall');
    await call('mask', ALLOWED);
    assert.equal(await call('masked', ALLOWED), true);
    await page.evaluate(() => { const o = document.createElement('div');
      o.style.cssText = 'position:fixed;left:0;top:0;width:100px;height:100%;z-index:2147483647'; document.body.append(o);
      document.querySelector('webagent-overlay').before(o); document.documentElement.append(document.querySelector('webagent-overlay')); });
    assert.equal(await call('masked', ALLOWED), true);   // the page element sits below the cover
    await call('unmask');
  });
  await check(`${tag} the cover takes itself away when unmask never comes`, async () => {
    await load('http://shop.test/page');
    await call('mask', ALLOWED);
    await page.evaluate(() => window.__webagentOverlay.mask({sites: ['shop.test'], blocked: ['app.test']}, 200));
    await page.waitForTimeout(400);
    assert.equal(await at(80, 32), 'pw');
    assert.equal(await call('masked', ALLOWED), 'the page replaced the cover');
  });
  await check(`${tag} painted answers true on a shown page`, async () => {
    await load('http://shop.test/page');
    assert.equal(await page.evaluate(() => window.__webagentOverlay.painted(2000)), true);
  });
  await check(`${tag} painted answers false when the page draws nothing (a minimised window)`, async () => {
    await load('http://shop.test/page');
    assert.equal(await page.evaluate(() => { window.requestAnimationFrame = () => 0; return window.__webagentOverlay.painted(300); }), false);
  });
  // ---- The bar's buttons and take-over (0.14.0) ----
  // The bar is in a closed shadow root: its buttons are found through the debugger, as a person sees them.
  const cdp = await page.context().newCDPSession(page);
  const box = async cls => {
    const {root} = await cdp.send('DOM.getDocument', {depth: -1, pierce: true});
    const find = node => (node.attributes || []).join(' ').includes(`class ${cls}`) ? node
      : [...(node.children || []), ...(node.shadowRoots || [])].map(find).find(Boolean);
    const node = find(root);
    const model = await cdp.send('DOM.getBoxModel', {backendNodeId: node.backendNodeId}).catch(() => null);
    if (!model) return null;
    const [x1, y1, x2, , , y3] = model.model.border;
    return {x: x1, y: y1, width: x2 - x1, height: y3 - y1, cx: (x1 + x2) / 2, cy: (y1 + y3) / 2};
  };
  const loadBar = async () => {
    await page.goto('http://shop.test/plain', {waitUntil: 'load'});
    await page.evaluate(() => { window.sent = []; window.__webagentUser = p => window.sent.push(p); });
    await page.addScriptTag({content: overlay});
    await page.evaluate(() => window.__webagentOverlay.agent({name: 'Ada', initial: 'A', accent: '#7c5cff', onAccent: '#fff', background: '#1f1d2b', ink: '#fff'}));
    await page.waitForTimeout(100);
  };
  const sent = () => page.evaluate(() => window.sent.splice(0));
  await check(`${tag} Take over on the bar hands control to the person; Hand back returns it`, async () => {
    await loadBar();
    const take = await box('take');
    assert.ok(take && take.width > 0, 'Take over shown');
    await page.mouse.click(take.cx, take.cy);
    assert.deepEqual(await sent(), ['took-over']);
    assert.equal(await box('take'), null, 'Take over hidden while the person has control');
    const back = await box('back');
    assert.ok(back && back.width > 0, 'Hand back shown');
    await page.mouse.click(back.cx, back.cy);
    assert.deepEqual(await sent(), ['resume']);
  });
  await check(`${tag} the bar makes way: no control in a fixed bottom row is refused as covered`, async () => {
    // Reviewer's case: a row of 36x30 buttons in a fixed bottom bar (Send, Accept, Next often sit there).
    await page.goto('http://shop.test/plain', {waitUntil: 'load'});
    await page.evaluate(() => {
      document.body.style.margin = '0';
      const row = document.createElement('div');
      row.style.cssText = 'position:fixed;left:0;right:0;bottom:0;height:44px;display:flex;align-items:center;justify-content:center;gap:4px';
      for (let i = 0; i < Math.floor(innerWidth / 42); i++) {
        const b = document.createElement('button'); b.id = 'b' + i; b.textContent = 'B' + i;
        b.style.cssText = 'width:36px;height:30px'; row.append(b);
      }
      document.body.append(row);
      window.sent = []; window.__webagentUser = p => window.sent.push(p);
    });
    await page.addScriptTag({content: overlay});
    await page.addScriptTag({content: probeSource});
    await page.evaluate(() => window.__webagentOverlay.agent({name: 'Ada', initial: 'A', accent: '#7c5cff', onAccent: '#fff', background: '#1f1d2b', ink: '#fff'}));
    await page.waitForTimeout(100);
    const refused = await page.evaluate(() => [...document.querySelectorAll('button[id^=b]')]
      .map(b => [b.id, window.__webagentProbe.aim(b)]).filter(([, a]) => a.x == null).map(([id, a]) => `${id}: ${a.covered}`));
    assert.deepEqual(refused, []);
    // Each aim's point is now the button itself, and a press there reaches the page, not Take over.
    const last = await page.evaluate(() => { const b = document.querySelector('button[id^=b]:last-of-type'); const a = window.__webagentProbe.aim(b);
      b.onclick = () => { window.pressed = b.id; }; return a; });
    await page.evaluate(() => window.__webagentOverlay.expect(800));
    await page.mouse.click(last.x, last.y);
    assert.equal(await page.evaluate(() => window.pressed), await page.evaluate(() => document.querySelector('button[id^=b]:last-of-type').id));
    assert.deepEqual(await sent(), []);
    // The person's Take over still works where the bar went.
    const take = await box('take');
    await page.mouse.click(take.cx, take.cy);
    assert.deepEqual(await sent(), ['took-over']);
  });
  await check(`${tag} a control under the bar at both edges is refused naming the agent's own bar`, async () => {
    await page.goto('http://shop.test/plain', {waitUntil: 'load'});
    await page.evaluate(() => { document.body.style.margin = '0'; const b = document.createElement('button'); b.id = 'tall';
      b.style.cssText = `position:fixed;left:0;top:0;width:${innerWidth}px;height:${innerHeight}px`; document.body.append(b);
      window.__webagentUser = () => {}; });
    await page.addScriptTag({content: overlay});
    await page.addScriptTag({content: probeSource});
    await page.evaluate(() => window.__webagentOverlay.agent({name: 'Ada', initial: 'A', accent: '#7c5cff', onAccent: '#fff', background: '#1f1d2b', ink: '#fff'}));
    await page.waitForTimeout(100);
    // The window's whole area is one button: points are tried beside the bar, so it is reachable.
    const a = await page.evaluate(() => window.__webagentProbe.aim(document.getElementById('tall')));
    assert.ok(a.x != null || /agent's own bar/.test(a.covered), JSON.stringify(a));
  });
  await check(`${tag} the bar lets clicks through except on its buttons, and stays small`, async () => {
    await loadBar();
    const take = await box('take'), bar = await box('bar');
    // Left of the buttons, on the bar's text: the page gets the point.
    assert.equal(await at(bar.x + 30, bar.cy), 'under');
    assert.equal(await at(take.cx, take.cy), 'cover');
    assert.ok(bar.width <= width * 0.92 + 1, `bar ${bar.width} wide`);
    if (width < 500) {
      assert.ok(take.height >= 44, `Take over ${take.height} high at phone width`);
      assert.ok(bar.height <= 64, `bar ${bar.height} high`);
    }
  });
  await check(`${tag} on a busy page the agent's announced input is its own; the person's later input takes over`, async () => {
    await loadBar();
    const block = ms => page.evaluate(m => { setTimeout(() => { const t = Date.now(); while (Date.now() - t < m); }, 0); }, ms);
    // The agent: announced, then the page blocks 1.5 s, and its click is handled long after the window.
    await call('expect', 800);
    await block(1500);
    await page.waitForTimeout(20);
    await page.mouse.click(5, 5);
    await page.waitForTimeout(300);
    assert.deepEqual(await sent(), [], 'the agent click took over');
    // The person: the window has passed while the page is still blocked.
    await call('expect', 800);
    await block(1500);
    await page.waitForTimeout(1000);
    await page.mouse.click(5, 5);
    await page.waitForTimeout(800);
    assert.deepEqual(await sent(), ['took-over']);
  });
  await check(`${tag} the person's input on a busy page stays theirs when a later announcement comes first`, async () => {
    await loadBar();
    const block = ms => page.evaluate(m => { setTimeout(() => { const t = Date.now(); while (Date.now() - t < m); }, 0); }, ms);
    await call('expect', 800);
    await block(1500);
    await page.waitForTimeout(1000);
    // The person's click (stamped at 1 s), then the agent's next announcement, both waiting on the page.
    const clicked = page.mouse.click(5, 5);
    await page.waitForTimeout(50);
    const announced = call('expect', 800);
    await clicked; await announced;
    await page.waitForTimeout(300);
    assert.deepEqual(await sent(), ['took-over']);
  });
  await page.close();
}
await browser.close();
if (failures) { console.log(`${failures} failed`); process.exit(1); }
console.log('all passed');
