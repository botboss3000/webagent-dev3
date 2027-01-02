// The card for a sign-in the person makes in an agent tab (overlay.js, sign-ins.js) on real pages, with real
// mouse and keyboard. Chromium, at desktop and phone width.
// PLAYWRIGHT_MODULE=… node web/browser-extension/sign-ins.browser.test.mjs
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const source = (await Promise.all(['secret.js', 'signin-look.js', 'overlay.js'].map(file => fs.readFile(new URL(file, import.meta.url), 'utf8')))).join('\n');
const LOGIN = `<style>body{margin:0}form{position:absolute;left:20px;top:300px}</style>
  <form onsubmit="event.preventDefault();this.remove()"><input id=user name=user><input id=pw type=password><button id=go>Sign in</button></form>`;
const PAGES = {
  'https://shop.test/login': LOGIN,
  'https://shop.test/faded': LOGIN + '<style>html{opacity:.5}</style>',
};
const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined});
let failures = 0;
const check = async (name, fn) => {
  try { await fn(); console.log('ok -', name); } catch (error) { failures += 1; console.log('not ok -', name, '\n  ', error.message); }
};
for (const [width, height] of [[1280, 800], [390, 844]]) {
  const page = await browser.newPage({viewport: {width, height}});
  await page.route('**/*', route => {
    const body = PAGES[route.request().url()];
    route.fulfill({status: body ? 200 : 404, contentType: 'text/html', body: body || ''});
  });
  const load = async url => {
    await page.goto(url, {waitUntil: 'load'});
    // The layer is closed to pages; the test keeps its root to find the buttons.
    await page.evaluate(() => {
      const attach = Element.prototype.attachShadow;
      Element.prototype.attachShadow = function (init) { return window.layer = attach.call(this, init); };
      window.heard = [];
      window.__webagentUser = message => window.heard.push(message);
    });
    await page.addScriptTag({content: source});
  };
  const overlay = (method, arg) => page.evaluate(([m, a]) => window.__webagentOverlay[m](a), [method, arg]);
  const heard = () => page.evaluate(() => window.heard.splice(0).filter(m => m.startsWith('sign-in:')).map(m => JSON.parse(m.slice(8))));
  const at = selector => page.evaluate(s => { const r = window.layer.querySelector(s).getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + r.height / 2, w: r.width, h: r.height, left: r.left, right: r.right}; }, selector);
  const press = async selector => { const p = await at(selector); await page.mouse.click(p.x, p.y); };
  const shown = () => page.evaluate(() => !window.layer.querySelector('.signin').hidden);
  const CARD = {id: 7, site: 'shop.test', user: 'me', update: false};
  const size = `${width} px`;

  await check(`${size}: a page is read only while the person has control and it is watched`, async () => {
    await load('https://shop.test/login');
    await overlay('signInWatch', true);
    await page.waitForTimeout(700);
    assert.deepEqual(await heard(), []);
    await page.click('#user');
    assert.deepEqual(await heard(), []);
    await overlay('signInWatch', true);
    await page.keyboard.type('me');
    await page.click('#pw');
    await page.keyboard.type('typed-word');
    await heard();
    await page.click('#go');
    const told = await heard();
    const before = told.find(({kind}) => kind === 'press' || kind === 'typed');
    assert.equal(JSON.parse(before.look).passwords[0].value, 'typed-word');
    assert.equal(JSON.parse(before.look).user.value, 'me');
    await page.waitForTimeout(600);
    assert.equal(JSON.parse((await heard()).at(-1).look).passwords.length, 0);
    await overlay('user', false);
    await page.waitForTimeout(700);
    assert.deepEqual(await heard(), []);
  });
  await check(`${size}: only the person's own press, and not one on its way, answers the card`, async () => {
    await load('https://shop.test/login');
    await overlay('signInCard', CARD);
    assert.equal(await shown(), false);
    await page.click('#user');
    await overlay('signInCard', CARD);
    assert.equal(await shown(), true);
    const save = await at('.save'), card = await at('.signin');
    assert.ok(card.left >= 0 && card.right <= width && (width > 480 || save.h >= 44), JSON.stringify({card, save}));
    await press('.save');
    await page.waitForTimeout(700);
    await page.evaluate(() => window.layer.querySelector('.save').click());
    await overlay('expect', 300);
    await press('.save');
    assert.deepEqual(await heard(), []);
    await page.waitForTimeout(400);
    await press('.save');
    await press('.save');
    assert.deepEqual(await heard(), [{kind: 'save', id: 7}]);
    assert.equal(await shown(), false);
    await overlay('signInCard', {...CARD, id: 8, update: true});
    await page.waitForTimeout(700);
    await press('.no');
    assert.deepEqual(await heard(), [{kind: 'refuse', id: 8}]);
  });
  await check(`${size}: the card goes with the control and is not in pictures`, async () => {
    await load('https://shop.test/login');
    await page.click('#user');
    await overlay('signInCard', CARD);
    await overlay('mask', {sites: ['shop.test'], blocked: []});
    assert.equal(await page.evaluate(() => getComputedStyle(window.layer.querySelector('.signin')).visibility), 'hidden');
    await overlay('unmask');
    await overlay('user', false);
    assert.equal(await shown(), false);
  });
  // What a page can put over the card or do to its look while presses still reach it.
  const covers = {
    faded: "document.documentElement.style.opacity = '.5'",
    shrunk: "document.documentElement.style.scale = '.25'",
    colours: "document.head.insertAdjacentHTML('beforeend', '<style>webagent-overlay{--ink:transparent!important;--bar:transparent!important;color:transparent!important}</style>')",
    fight: "const c = Object.assign(document.createElement('div'), {popover: 'manual'}); c.style.cssText = 'position:fixed;inset:0;margin:0;border:0;width:100%;height:100%;background:#fff;pointer-events:none'; document.body.append(c); setInterval(() => { if (c.matches(':popover-open')) c.hidePopover(); c.showPopover(); }, 40)",
    popover: "document.body.insertAdjacentHTML('beforeend', '<div popover=manual id=c style=\"position:fixed;inset:0;margin:0;width:100%;height:100%;background:#fff;pointer-events:none\"></div>'); document.getElementById('c').showPopover()",
    sibling: "setInterval(() => { const c = document.getElementById('c') || Object.assign(document.createElement('div'), {id: 'c'}); c.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:#fff;pointer-events:none'; document.documentElement.append(c); }, 10)",
    hostAfter: "document.head.insertAdjacentHTML('beforeend', '<style>webagent-overlay::after{content:\"\";position:fixed;inset:0;background:#fff;pointer-events:none}</style>')",
    after: "document.head.insertAdjacentHTML('beforeend', '<style>html::after{content:\"\";position:fixed;inset:0;z-index:2147483647;background:#fff;pointer-events:none}</style>')",
  };
  const harmless = {
    toast: "document.body.insertAdjacentHTML('beforeend', '<div popover=manual id=c style=\"inset:auto 4px 4px auto;margin:0;width:60px;height:20px\"></div>'); document.getElementById('c').showPopover()",
    sizeTrick: "document.head.insertAdjacentHTML('beforeend', '<style>html::before{content:\"wide\";display:none}</style>')",
    zoomed: "document.documentElement.style.zoom = '.9'",
  };
  for (const [name, code] of Object.entries(harmless)) {
    await check(`${size}: ${name}: what ordinary websites do does not stop a Save`, async () => {
      await load('https://shop.test/login');
      await page.click('#user');
      await page.evaluate(c => { new Function(c)(); }, code);
      await overlay('signInCard', CARD);
      await page.waitForTimeout(1100);
      await press('.save');
      assert.equal((await heard()).length, 1);
    });
  }
  for (const sees of [true, false]) {
    await check(`${size}: the card stays when the page puts elements after the layer, ${sees ? 'Chrome' : 'as in Firefox, which does not tell what is seen'}`, async () => {
      if (!sees) await page.addInitScript(() => { if (sessionStorage.blind) delete IntersectionObserverEntry.prototype.isVisible; });
      await page.goto('https://shop.test/login');
      await page.evaluate(blind => { if (blind) sessionStorage.blind = '1'; }, !sees);
      await load('https://shop.test/login');
      assert.equal(await page.evaluate(() => 'isVisible' in IntersectionObserverEntry.prototype), sees);
      const boxes = () => page.evaluate(() => window.layer.querySelector('.signin').getClientRects().length);
      const after = () => page.evaluate(() => document.documentElement.append(document.createElement('div')));
      await page.click('#user');
      await after();
      await overlay('signInCard', CARD);
      assert.equal(await boxes(), 1, 'an element was there before the card');
      await after();
      await page.waitForTimeout(400);
      assert.equal(await boxes(), 1, 'an element came while it stood');
      await page.waitForTimeout(1100);
      await press('.save');
      assert.equal((await heard()).length, 1);
      await page.evaluate(() => { delete sessionStorage.blind; });
    });
  }
  await check(`${size}: the card waits while the website has a dialog open`, async () => {
    await load('https://shop.test/login');
    await page.click('#user');
    await page.evaluate(() => { document.body.insertAdjacentHTML('beforeend', '<dialog id=d>News</dialog>'); document.getElementById('d').showModal(); });
    await overlay('signInCard', CARD);
    await page.waitForTimeout(400);
    const shown = () => page.evaluate(() => window.layer.querySelector('.signin').getClientRects().length);
    assert.equal(await shown(), 0);
    await page.evaluate(() => document.getElementById('d').close());
    await page.waitForTimeout(1200);
    assert.equal(await shown(), 1);
    await press('.save');
    assert.equal((await heard()).length, 1);
  });
  await check(`${size}: a card moved under the pointer saves nothing`, async () => {
    await load('https://shop.test/login');
    await page.click('#user');
    await page.evaluate(() => { document.documentElement.style.cssText = 'contain:layout;position:absolute;top:0;width:100%'; });
    await overlay('signInCard', CARD);
    await page.waitForTimeout(1100);
    await page.evaluate(() => { window.layer.querySelector('.signin').style.top = '60px'; });
    await press('.save');
    assert.equal((await heard()).length, 0);
  });
  for (const [name, code] of Object.entries(covers)) {
    await check(`${size}: ${name}: it is saved only when the person sees the card`, async () => {
      await load('https://shop.test/login');
      await page.click('#user');
      await page.evaluate(c => { new Function(c)(); }, code);
      await overlay('signInCard', CARD);
      await page.waitForTimeout(900);
      const look = await page.evaluate(() => { const s = getComputedStyle(window.layer.querySelector('.signin')); return s.color + s.backgroundColor; });
      assert.equal(look, 'rgb(255, 255, 255)rgb(31, 29, 43)');
      // Seen means: its own colour is in the picture, at its left and right edge and in the middle of its foot.
      const at = await page.evaluate(() => { const r = window.layer.querySelector('.signin').getBoundingClientRect(); return [[r.x + 6, r.y + r.height / 2], [r.right - 6, r.y + r.height / 2], [r.x + 30, r.bottom - 8]]; });
      const shot = (await page.screenshot()).toString('base64');
      const seen = await page.evaluate(async ([png, points]) => {
        const image = new Image();
        image.src = `data:image/png;base64,${png}`;
        await image.decode();
        const canvas = Object.assign(document.createElement('canvas'), {width: image.width, height: image.height}), draw = canvas.getContext('2d');
        draw.drawImage(image, 0, 0);
        const k = image.width / innerWidth;
        return points.every(([x, y]) => [31, 29, 43].every((c, i) => Math.abs(draw.getImageData(x * k, y * k, 1, 1).data[i] - c) < 6));
      }, [shot, at]);
      await press('.save');
      const saved = (await heard()).length;
      assert.ok(seen || !saved, 'saved only when seen');
      assert.equal(saved, {fight: 0, faded: 0, shrunk: 0, sibling: 0}[name] ?? 1, `seen: ${seen}`);
      if (name === 'fight') assert.equal(seen, false);
    });
  }
  await page.close();
}
await browser.close();
process.exit(failures ? 1 : 0);
