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
  clickables: `<div id=a style="cursor:pointer">Open orders</div>
    <div id=b onclick="1">Archive</div>
    <div id=c style="cursor:pointer"><span id=c1>Nested</span> <span id=c2 style="cursor:pointer">text</span></div>
    <div id=d style="cursor:pointer">${'long '.repeat(30)}</div>
    <button id=e style="cursor:pointer">Real button</button>
    <a href="#" id=f><span id=f1 style="cursor:pointer">In a link</span></a>
    <div id=g style="cursor:pointer;display:none">Hidden</div>
    <div id=h style="cursor:pointer"><button>Has a control</button></div>
    <p id=i>Plain text</p>`,
  modal: `<button id=out>Behind</button><dialog id=dlg><p>Sure?</p><button id=in>Yes</button></dialog>
    <script>document.getElementById('dlg').showModal()</script>`,
  ariaModal: `<button id=out>Behind</button><div role=dialog aria-modal=true id=dlg><button id=in>Yes</button></div>`,
  roles: `<main><div id=a style="cursor:pointer">In main</div></main>
    <div role=region><div id=b onclick="1"><span role=img aria-label="star">*</span> With icon</div></div>
    <div role=dialog><div id=c style="cursor:pointer">In dialog</div></div>
    <div role=presentation id=d style="cursor:pointer">Presentation</div>
    <div role=button><div id=e style="cursor:pointer">In a button</div></div>`,
  nested: `<div id=card onclick="1" style="width:300px;height:120px;position:relative">Order 5
    <div id=del onclick="1" style="position:absolute;left:100px;top:30px;width:100px;height:60px">Delete</div></div>`,
  names: `<div id=a style="cursor:pointer">Shown<span style="display:none"> secret</span></div>
    <div id=b style="cursor:pointer;width:30px;height:30px" aria-label="Close"></div>
    <div id=c style="cursor:pointer;width:30px;height:30px" title="Menu"></div>`,
  closedModals: `<div aria-modal=true role=dialog id=o0 style="opacity:0;position:fixed;inset:0"><button>Hidden 1</button></div>
    <div aria-modal=true role=dialog id=off style="position:fixed;left:-2000px;top:0;width:300px;height:200px"><button>Hidden 2</button></div>
    <div aria-modal=true role=dialog id=pe style="pointer-events:none;position:fixed;left:0;top:0;width:300px;height:200px"><button>Hidden 3</button></div>
    <button id=main>Main page</button>`,
  stacked: `<div aria-modal=true role=dialog id=low style="position:fixed;left:20px;top:20px;width:300px;height:200px;background:#eee;z-index:2"><button>Low</button></div>
    <div aria-modal=true role=dialog id=high style="position:fixed;left:40px;top:40px;width:300px;height:200px;background:#ccc;z-index:5"><button>High</button></div>
    <div aria-modal=true role=dialog id=under style="position:fixed;left:40px;top:40px;width:300px;height:200px;background:#aaa;z-index:1"><button>Under</button></div>`,
  menuOutside: `<div aria-modal=true role=dialog id=dlg style="position:fixed;left:20px;top:20px;width:400px;height:200px;background:#eee;z-index:3">
      <input id=date aria-label=Date></div>
    <div role=listbox id=list style="position:absolute;left:30px;top:150px;width:200px;height:200px;background:#fff;z-index:10">
      <div role=option>Monday</div></div>
    <div id=page style="position:absolute;left:0;top:400px">Page behind</div>`,
  // Fixed elements: only one over the middle of the window, without dialog markup and with page
  // text outside it, is a cover (cover()); an app inside a fixed root, a cookie bar and a sticky
  // header are not.
  appRoot: `<div id=root style="position:fixed;inset:0;overflow:auto"><h1>Inbox</h1>
    <p>Three new messages from the team about the plan and the budget for next year.</p><button>Compose</button></div>`,
  cookieBar: `<h1>News</h1><p>Today the council agreed on the new park and the library opening hours.</p>
    <div style="position:fixed;left:0;right:0;bottom:0;padding:8px">We use cookies. <button>Accept</button></div>`,
  stickyHeader: `<header style="position:sticky;top:0"><a href="#h">Home</a></header>
    <main style="height:3000px"><p>Our products are made by hand in small batches and shipped weekly.</p></main>`,
  coverAd: `<h1>Recipes</h1><p>Slow-cooked beans with garlic and rosemary, served with fresh bread.</p>
    <div id=wrap style="position:fixed;inset:0;background:rgba(0,0,0,.5)"><div style="position:absolute;left:30%;top:30%;width:40%;background:#fff">
    <h3>Newsletter abonnieren</h3><p>Erhalten Sie jede Woche neue Rezepte direkt in Ihr Postfach geschickt und gratis.</p>
    <p id=close>Schließen</p><button>Anmelden</button></div></div>`,
  coverInApp: `<div style="position:fixed;inset:0"><h1>Dashboard</h1><p>Sales went up this month in every region except the north.</p>
    <p style="margin-top:40vh">Orders by region, updated every hour from the shop.</p>
    <div id=ad style="position:fixed;inset:20% 20%;background:#fff;z-index:5"><span>×</span></div></div>`,
  coverPointerLeaf: `<h1>Recipes</h1><p>Slow-cooked beans with garlic and rosemary, served with fresh bread.</p>
    <div id=wrap style="position:fixed;inset:0;background:rgba(0,0,0,.5)"><div style="position:absolute;left:30%;top:30%;width:40%;background:#fff">
    <p>Erhalten Sie jede Woche neue Rezepte direkt in Ihr Postfach geschickt und gratis.</p>
    <span id=x style="cursor:pointer">Schließen</span> <span>Später</span></div></div>`,
  sidebarApp: `<nav style="position:fixed;left:0;top:0;bottom:0;width:200px"><a href="#i">Inbox</a> <a href="#s">Sent</a>
    <p>Folders and labels for every account you have linked here.</p></nav>
    <main style="position:fixed;left:200px;right:0;top:0;bottom:0;overflow:auto"><h1>Inbox</h1><p>Three new messages from the team.</p></main>`,
  ariaCover: `<p>Long page text that sits behind the dialog and stays out of the way of the reader.</p>
    <div role=dialog aria-modal=true style="position:fixed;inset:20%;background:#fff"><span>Close</span></div>`,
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
  await check(`${tag} clickables: pointer or onclick, short text, no role, outermost only`, async () => {
    await load(PAGES.clickables);
    const found = await page.evaluate(() => window.__webagentProbe.clickables().map(el => el.id + ':' + window.__webagentProbe.clickableName(el)));
    assert.deepEqual(found, ['a:Open orders', 'b:Archive', 'c:Nested text']);
  });
  const modalOf = () => page.evaluate(() => { const m = window.__webagentProbe.modal(); return m && [m.el.id, ...m.extras.map(e => e.id)]; });
  const found = () => page.evaluate(() => window.__webagentProbe.clickables().map(el => el.id + ':' + window.__webagentProbe.clickableName(el)));
  await check(`${tag} modal: an open <dialog> from showModal, or aria-modal; none otherwise`, async () => {
    await load(PAGES.free);
    assert.equal(await modalOf(), null);
    await page.setContent(PAGES.modal); await page.addScriptTag({content: probe});
    assert.deepEqual(await modalOf(), ['dlg']);
    await load(PAGES.ariaModal);
    assert.deepEqual(await modalOf(), ['dlg']);
  });
  await check(`${tag} modal: closed aria-modal (transparent, off-screen, click-through) hides nothing`, async () => {
    await load(PAGES.closedModals); assert.equal(await modalOf(), null);
  });
  await check(`${tag} modal: of stacked aria-modal dialogs the one on top`, async () => {
    await load(PAGES.stacked); assert.deepEqual(await modalOf(), ['high']);
  });
  await check(`${tag} modal: an option list the dialog opened in <body> is read with it`, async () => {
    await load(PAGES.menuOutside); assert.deepEqual(await modalOf(), ['dlg', 'list']);
  });
  await check(`${tag} clickables: inside main, a region or a dialog; holding an icon; not inside a button`, async () => {
    await load(PAGES.roles);
    assert.deepEqual(await found(), ['a:In main', 'b:* With icon', 'c:In dialog', 'd:Presentation']);
  });
  await check(`${tag} clickables: nested ones are both listed; the card is never pressed on Delete`, async () => {
    await load(PAGES.nested);
    assert.deepEqual(await found(), ['card:Order 5 Delete', 'del:Delete']);
    const r = await page.evaluate(() => window.__webagentProbe.aim(document.getElementById('card')));
    // A1's rule: a free point of the card, or refused; never a point where Delete would be pressed.
    if (r.x != null) assert.equal(await at(r), 'card', JSON.stringify(r));
    else assert.ok(r.inner || r.covered, JSON.stringify(r));
  });
  await check(`${tag} clickables: named by visible text, else aria-label or title`, async () => {
    await load(PAGES.names);
    assert.deepEqual(await found(), ['a:Shown', 'b:Close', 'c:Menu']);
  });
  const covered = () => page.evaluate(() => {
    const p = window.__webagentProbe; p.clickables(); const c = p.cover();
    return c && {el: c.el.id, leaves: c.leaves.map(l => l.textContent.trim())};
  });
  await check(`${tag} cover: an app in a fixed root is not a cover`, async () => {
    await load(PAGES.appRoot); assert.equal(await covered(), null);
  });
  await check(`${tag} cover: a cookie bar and a sticky header are not covers`, async () => {
    await load(PAGES.cookieBar); assert.equal(await covered(), null);
    await load(PAGES.stickyHeader); assert.equal(await covered(), null);
  });
  await check(`${tag} cover: an unmarked box over the page, its plain-text Close in any language`, async () => {
    await load(PAGES.coverAd);
    assert.deepEqual(await covered(), {el: 'wrap', leaves: ['Schließen']});
  });
  await check(`${tag} cover: a box inside an app's fixed root`, async () => {
    await load(PAGES.coverInApp);
    assert.deepEqual(await covered(), {el: 'ad', leaves: ['×']});
  });
  await check(`${tag} cover: a second read of the same page finds the same leaves`, async () => {
    await load(PAGES.coverAd);
    assert.deepEqual(await covered(), {el: 'wrap', leaves: ['Schließen']});
    assert.deepEqual(await covered(), {el: 'wrap', leaves: ['Schließen']});
    await load(PAGES.coverInApp);
    assert.deepEqual(await covered(), {el: 'ad', leaves: ['×']});
    assert.deepEqual(await covered(), {el: 'ad', leaves: ['×']});
  });
  await check(`${tag} cover: a leaf with a pointer cursor is listed once, by clickables, on every read`, async () => {
    await load(PAGES.coverPointerLeaf);
    for (let read = 0; read < 2; read++) {
      const got = await page.evaluate(() => {
        const p = window.__webagentProbe; const listed = p.clickables().map(e => e.textContent.trim()); const c = p.cover();
        return {listed, leaves: c && c.leaves.map(l => l.textContent.trim())};
      });
      assert.deepEqual(got, {listed: ['Schließen'], leaves: ['Später']}, 'read ' + read);
    }
  });
  await check(`${tag} cover: a fixed main panel beside a fixed sidebar is not a cover`, async () => {
    await load(PAGES.sidebarApp); assert.equal(await covered(), null);
  });
  await check(`${tag} cover: a real dialog is a modal, not a cover`, async () => {
    await load(PAGES.ariaCover); assert.equal(await covered(), null);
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
  // A control in a same-origin child frame (0.13.0): the point is in the top page's coordinates
  // (the frame's border and padding counted), and something of the top page over the frame covers it.
  const FRAME = 'style="position:absolute;left:20px;top:60px;width:300px;height:150px;border:7px solid;padding:5px"';
  const INNER = '<button id=t style="position:absolute;left:30px;top:40px;width:120px;height:40px">Inner</button>';
  const framed = async (extra = '', style = FRAME) => {
    await load(`<iframe id=f ${style} srcdoc='${INNER}'></iframe>${extra}`);
    await page.waitForFunction(() => document.getElementById('f').contentDocument?.getElementById('t'));
    return page.evaluate(() => {
      const el = document.getElementById('f').contentDocument.getElementById('t');
      el.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
      const r = window.__webagentProbe.aim(el);
      const frame = document.getElementById('f').getBoundingClientRect();
      // What the top page has at the point, and what the frame's own document has there.
      const top = r.x == null ? null : document.elementFromPoint(r.x, r.y)?.id;
      const inside = r.x == null ? null
        : document.getElementById('f').contentDocument.elementFromPoint(r.x - frame.left - 12, r.y - frame.top - 12)?.id;
      return {...r, top, inside};
    });
  };
  await check(`${tag} control in a frame: aimed through the frame, border and padding counted`, async () => {
    const r = await framed();
    assert.ok(r.x != null && !r.covered, JSON.stringify(r)); assert.equal(r.top, 'f'); assert.equal(r.inside, 't');
  });
  await check(`${tag} control in a frame the top page covers: refused as covered`, async () => {
    const r = await framed('<div id=cover style="position:absolute;left:0;top:40px;width:400px;height:220px;background:#c00a"></div>');
    assert.equal(r.x, undefined); assert.equal(r.covered, 'a div element');
  });
  for (const [name, transform] of [['squashed', 'scaleY(.5)'], ['skewed', 'skewX(20deg)'], ['mirrored', 'scaleX(-1)'],
    ['turned over', 'rotate(180deg)']]) {
    await check(`${tag} control in a frame ${name} (${transform}): refused`, async () => {
      const r = await framed('', `style="position:absolute;left:340px;top:60px;width:300px;height:150px;border:0;transform:${transform}"`);
      assert.equal(r.x, undefined); assert.equal(r.covered, 'a frame drawn at another size');
    });
  }
  await check(`${tag} control in a frame inside a mirrored wrapper: refused`, async () => {
    await load(`<div style="transform:scaleX(-1);width:600px"><iframe id=f ${FRAME} srcdoc='${INNER}'></iframe></div>`);
    await page.waitForFunction(() => document.getElementById('f').contentDocument?.getElementById('t'));
    const r = await page.evaluate(() => window.__webagentProbe.aim(document.getElementById('f').contentDocument.getElementById('t')));
    assert.equal(r.x, undefined); assert.equal(r.covered, 'a frame drawn at another size');
  });
  await check(`${tag} control in a frame drawn at another size: refused`, async () => {
    const r = await framed('', 'style="position:absolute;left:20px;top:60px;width:300px;height:150px;border:0;transform:scale(.5);transform-origin:0 0"');
    assert.equal(r.x, undefined); assert.equal(r.covered, 'a frame drawn at another size');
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
