// probe.js on real pages: where a click is aimed (or why it is refused) and which DOM changes count
// after an action. Loads probe.js into fixture pages in Chromium, at desktop and phone width.
// PLAYWRIGHT_MODULE=… node web/browser-extension/probe.browser.test.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const probe = await fs.readFile(new URL('./probe.js', import.meta.url), 'utf8');

const PAGES = {
  free: '<button id=t style="margin:40px">Pay</button>',
  dialog: `<button id=t style="position:absolute;left:40px;top:40px;width:160px;height:50px">Pay</button>
    <div role=dialog style="position:fixed;inset:0;background:#0006">Cookies</div>`,
  half: `<button id=t style="position:absolute;left:40px;top:40px;width:200px;height:60px">Half</button>
    <div style="position:absolute;left:20px;top:30px;width:150px;height:90px;background:#ccc"></div>`,
  label: `<style>.cb input{position:absolute;opacity:0;width:0;height:0}.cb span{display:inline-block;width:24px;height:24px;border:2px solid}</style>
    <label class=cb><input type=checkbox id=t><span></span> Agree</label>`,
  wrap: '<div style="width:150px">Words before <a id=t href="#">the long wrapping link text</a> after.</div>',
  menuitem: '<ul role=menu><li role=menuitem id=t style="width:200px"><a href="#" id=inner style="display:block;padding:8px">Orders</a></li></ul>',
  tree: `<div role=treeitem id=t style="width:200px"><a href="#a" style="display:block;height:40px">One</a>
    <a href="#b" style="display:block;height:40px">Two</a><a href="#c" style="display:block;height:40px">Three</a></div>`,
  card: `<div role=button id=t style="width:300px;height:200px;border:1px solid;position:relative">Card
    <button style="position:absolute;left:100px;top:70px;width:100px;height:60px">Delete</button></div>`,
  cardBanner: `<div role=button id=t style="position:absolute;left:0;top:0;width:300px;height:200px;border:1px solid">Card
    <button id=del style="position:absolute;left:100px;top:70px;width:100px;height:60px;z-index:2">Delete</button></div>
    <div style="position:absolute;left:0;top:0;width:302px;height:202px;background:#ccc;z-index:1">Banner</div>`,
  termsLabel: `<style>input{position:absolute;opacity:0;width:0;height:0}</style>
    <label><input type=checkbox id=t><a href="#">Terms</a></label>`,
  paddedTab: '<div role=tablist><span role=tab id=t style="display:inline-block;padding:8px 16px"><a id=inner href="#">Orders</a></span></div>',
  photoCard: `<div role=button id=t style="position:relative;width:300px;height:200px">
    <img alt="Order 5" style="width:300px;height:200px;display:block" src="data:image/gif;base64,R0lGODlhAQABAAAAACw=">
    <button id=del style="position:absolute;left:100px;top:70px;width:100px;height:60px">Delete</button></div>`,
  namedTab: '<span role=tab id=t aria-label="Order history" style="display:inline-block;padding:8px 16px"><a id=inner href="#">Orders</a></span>',
  smooth: '<style>html{scroll-behavior:smooth}</style><div style="height:3000px"></div><button id=t>Below</button>',
  zero: '<button id=t style="width:0;height:0;padding:0;border:0"></button>',
};

const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined});
let failures = 0;
const check = async (name, fn) => {
  try { await fn(); console.log('ok -', name); } catch (error) { failures += 1; console.log('not ok -', name, '\n  ', error.message); }
};

for (const [width, height] of [[1280, 800], [390, 844]]) {
  const page = await browser.newPage({viewport: {width, height}});
  const load = async html => {
    await page.setContent(`<!doctype html><meta name=viewport content="width=device-width">${html}`);
    await page.addScriptTag({content: probe});
  };
  // As page.js point(): scroll instantly into view, then aim.
  const aim = () => page.evaluate(() => {
    const el = document.getElementById('t');
    el.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
    const result = window.__webagentProbe.aim(el);
    const chosen = window.__webagentProbe.chosen(el);
    return {...result, chosen: chosen.id || chosen.tagName};
  });
  const at = (p) => page.evaluate(({x, y}) => document.elementFromPoint(x, y)?.closest('[id]')?.id, p);
  const tag = `${width}px`;

  await check(`${tag} free button: aimed at it`, async () => {
    await load(PAGES.free); const r = await aim();
    assert.ok(r.x != null && !r.covered); assert.equal(await at(r), 't');
  });
  await check(`${tag} button under a fixed dialog: refused, named by role only`, async () => {
    await load(PAGES.dialog); const r = await aim();
    assert.equal(r.covered, 'a dialog'); assert.equal(r.x, undefined);
  });
  await check(`${tag} half-covered button: a free point is chosen`, async () => {
    await load(PAGES.half); const r = await aim();
    assert.ok(r.x != null); assert.equal(await at(r), 't');
  });
  await check(`${tag} transparent checkbox: aimed through its label`, async () => {
    await load(PAGES.label); const r = await aim();
    assert.ok(r.x != null);
    const label = await page.evaluate(({x, y}) => document.elementFromPoint(x, y).closest('label')?.control?.id, r);
    assert.equal(label, 't');
  });
  await check(`${tag} link wrapping over two lines: a point on one of its boxes`, async () => {
    await load(PAGES.wrap); const r = await aim();
    assert.ok(r.x != null); assert.equal(await at(r), 't');
  });
  await check(`${tag} menu item filled by one link: clickable, the link is pressed`, async () => {
    await load(PAGES.menuitem); const r = await aim();
    assert.ok(r.x != null && !r.inner); assert.equal(r.chosen, 'inner');
  });
  await check(`${tag} tree item whose points hit several child links: refused`, async () => {
    await load(PAGES.tree); const r = await aim();
    assert.equal(r.inner, 'a link'); assert.equal(r.x, undefined);
  });
  await check(`${tag} card with a Delete button at its centre: the card, not Delete`, async () => {
    await load(PAGES.card); const r = await aim();
    assert.ok(r.x != null); assert.equal(await at(r), 't'); assert.equal(r.chosen, 't');
  });
  await check(`${tag} card covered by a banner except its Delete button: refused, Delete not chosen`, async () => {
    await load(PAGES.cardBanner); const r = await aim();
    assert.equal(r.x, undefined); assert.ok(r.covered, JSON.stringify(r)); assert.equal(r.chosen, 't');
  });
  await check(`${tag} checkbox whose label is only a "Terms" link: refused`, async () => {
    await load(PAGES.termsLabel); const r = await aim();
    assert.equal(r.x, undefined); assert.equal(r.inner, 'a link');
  });
  await check(`${tag} padded tab around one link: the link is chosen at the centre`, async () => {
    await load(PAGES.paddedTab); const r = await aim();
    assert.ok(r.x != null); assert.equal(r.chosen, 'inner'); assert.equal(await at(r), 'inner');
  });
  await check(`${tag} photo card with a centred Delete: Delete not chosen`, async () => {
    await load(PAGES.photoCard); const r = await aim();
    assert.notEqual(r.chosen, 'del'); if (r.x != null) assert.equal(await at(r), 't');
  });
  await check(`${tag} tab with its own different aria-label: the link is not chosen`, async () => {
    await load(PAGES.namedTab); const r = await aim();
    assert.notEqual(r.chosen, 'inner');
  });
  await check(`${tag} smooth-scrolling page, button below the fold: the first aim is clickable`, async () => {
    await load(PAGES.smooth); const r = await aim();
    assert.ok(r.x != null, JSON.stringify(r)); assert.equal(await at(r), 't');
  });
  await check(`${tag} control without size: refused as hidden`, async () => {
    await load(PAGES.zero); const r = await aim();
    assert.equal(r.hidden, true);
  });
  await check(`${tag} changes: the overlay host's own changes do not count, the page's do`, async () => {
    await load(PAGES.free);
    const counts = await page.evaluate(async () => {
      const host = document.createElement('webagent-overlay');
      document.documentElement.append(host);
      window.__webagentProbe.watch();
      host.style.left = '3px'; host.setAttribute('data-x', '1');
      await new Promise(r => setTimeout(r, 50));
      const overlayOnly = window.__webagentProbe.changes().count;
      document.body.append(document.createElement('p'));
      await new Promise(r => setTimeout(r, 50));
      return [overlayOnly, window.__webagentProbe.changes().count];
    });
    assert.deepEqual(counts, [0, 1]);
  });
  await check(`${tag} changes: a new document has no watch`, async () => {
    await load(PAGES.free);
    await page.evaluate(() => window.__webagentProbe.watch());
    await page.goto('data:text/html,<button>New page</button>');
    await page.addScriptTag({content: probe});
    assert.equal(await page.evaluate(() => window.__webagentProbe.changes()), null);
  });
  await page.close();
}
await browser.close();
if (failures) { console.log(`${failures} failed`); process.exit(1); }
console.log('all passed');
