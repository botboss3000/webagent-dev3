// popup.html's buttons (0.14.0): Take over and Hand back, each said in plain words, the message it
// sends, and touch-sized buttons at phone width. The extension API is a stub.
// PLAYWRIGHT_MODULE=… node web/browser-extension/popup.browser.test.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const html = await fs.readFile(new URL('./popup.html', import.meta.url), 'utf8');
const script = await fs.readFile(new URL('./popup.js', import.meta.url), 'utf8');

const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined});
let failures = 0;
const check = async (name, fn) => {
  try { await fn(); console.log('ok -', name); } catch (error) { failures += 1; console.log('not ok -', name, '\n  ', error.message); }
};
for (const [width, height] of [[300, 500], [390, 844]]) {
  const page = await browser.newPage({viewport: {width, height}, hasTouch: width < 350 ? false : true});
  await page.route('**/*', route => {
    const url = route.request().url();
    if (url.endsWith('/popup.js')) return route.fulfill({contentType: 'text/javascript', body: script});
    return route.fulfill({contentType: 'text/html', body: html});
  });
  const open = async (state, sites = {wants: false, granted: true}) => {
    await page.addInitScript(([given, sites]) => {
      window.sentMessages = [];
      let current = given;
      window.chrome = {runtime: {
        getManifest: () => ({host_permissions: sites.wants ? ['<all_urls>'] : []}),
        sendMessage: async message => {
          window.sentMessages.push(message.type);
          if (message.type === 'take-over') current = {...current, paused: true};
          if (message.type === 'hand-back') current = {...current, paused: false};
          return message.type === 'link-state' ? current : {};
        }},
      permissions: {contains: async () => sites.granted, request: async () => { sites.granted = true; return true; }},
      windows: {getCurrent: async () => ({id: 1})}};
    }, [state, sites]);
    await page.goto('http://popup.test/popup.html');
    await page.waitForTimeout(200);
  };
  const tag = `[${width}px]`;
  const linked = {user_id: 'u1', username: 'Sam', origin: 'https://app.test', paused: false};
  await check(`${tag} linked: Take over is shown and said in plain words; it sends take-over`, async () => {
    await open(linked);
    assert.equal(await page.isVisible('#take-over'), true);
    assert.equal(await page.isVisible('#hand-back'), false);
    const said = await page.textContent('#explain');
    assert.match(said, /Take over: stops the agent at once, before its next step/);
    assert.doesNotMatch(said, /Hand back/);
    await page.click('#take-over');
    await page.waitForTimeout(100);
    assert.ok((await page.evaluate(() => window.sentMessages)).includes('take-over'));
    assert.equal(await page.isVisible('#hand-back'), true);
    assert.equal(await page.isVisible('#take-over'), false);
    assert.match(await page.textContent('#explain'), /Hand back to agent: lets the agent carry on/);
  });
  await check(`${tag} Firefox's Allow on websites is explained on the first render, and not once it is hidden`, async () => {
    await open(linked, {wants: true, granted: false});
    assert.equal(await page.isVisible('#sites'), true);
    assert.match(await page.textContent('#explain'), /Allow on websites: lets this extension read/);
    await page.click('#sites');
    await page.waitForTimeout(100);
    assert.equal(await page.isVisible('#sites'), false);
    assert.doesNotMatch(await page.textContent('#explain'), /Allow on websites/);
  });
  await check(`${tag} not linked: no Take over`, async () => {
    await open({});
    assert.equal(await page.isVisible('#take-over'), false);
  });
  if (width >= 390) {
    await check(`${tag} buttons are touch-sized and fit the width`, async () => {
      await open(linked);
      for (const id of ['take-over', 'chat', 'unlink']) {
        const b = await page.locator('#' + id).boundingBox();
        assert.ok(b.height >= 44, `${id} ${b.height} high`);
        assert.ok(b.x >= 0 && b.x + b.width <= width, `${id} inside the width`);
      }
    });
  }
  await page.close();
}
await browser.close();
if (failures) { console.log(`${failures} failed`); process.exit(1); }
console.log('all passed');
