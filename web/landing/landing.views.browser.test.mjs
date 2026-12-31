// Past a threshold the wheel moves the landing page one whole view, never less; and the demos of the shop's payment
// link, the building office's early move-in and the backup models play as their sample stories say.
import test from 'node:test';
import assert from 'node:assert/strict';
import { browser, open } from './landing.fixture.mjs';

// Signals arrive as a trackpad sends them: rising, then a long fading tail, on the browser's own clock.
const swipe = (page, dir, peak = 70) => page.evaluate(async ([way, top]) => {
  const parts = [];
  for (let size = 4; size < top; size *= 2.2) parts.push(Math.round(size));
  for (let size = top; size >= 1; size *= 0.93) parts.push(Math.round(size));
  const start = performance.now();
  for (let next = 0; next < parts.length;) {
    const due = Math.min(parts.length, Math.floor((performance.now() - start) / 16) + 1);
    let sum = 0;
    for (; next < due; next += 1) sum += parts[next];
    if (sum) {
      const event = new WheelEvent('wheel', { deltaY: sum * way, bubbles: true, cancelable: true });
      Object.defineProperty(event, 'timeStamp', { value: start + (next - 1) * 16 });
      document.body.dispatchEvent(event);
    }
    await new Promise((resolve) => setTimeout(resolve, 4));
  }
}, [dir, peak]);
const settled = (page, view) => page.waitForFunction((name) => {
  const same = window.lastY === scrollY && window.viewNow() === name;
  window.lastY = scrollY;
  window.stillFor = same ? (window.stillFor || 0) + 1 : 0;
  return window.stillFor > 12;
}, view, { timeout: 15000, polling: 60 }).catch(async () => assert.equal(await page.evaluate(() => window.viewNow()), view));

test('A swipe moves one view, a small push stays, and the page never rests between two views', { timeout: 120000 }, async () => {
  const page = await open(1440, 900);
  await swipe(page, 1, 9);
  await settled(page, 'street');
  assert.equal(await page.evaluate(() => scrollY), 0, 'a small push leaves the page where it is');
  for (const view of ['Musician', 'Musician, minimized', 'Restaurant', 'Restaurant, minimized']) { await swipe(page, 1); await settled(page, view); }
  // With the chat minimized, the lightest push down turns to the next demo.
  await page.evaluate(() => document.body.dispatchEvent(new WheelEvent('wheel', { deltaY: 8, bubbles: true, cancelable: true })));
  await settled(page, 'Vet clinic');
  // Anything else that leaves the page between two views, such as the scroll rail, ends on the nearest one.
  const top = (id) => page.evaluate((name) => document.getElementById(name).getBoundingClientRect().top + scrollY - document.querySelector('.nav').offsetHeight, id);
  await page.evaluate((y) => scrollTo({ top: y - 200, behavior: 'instant' }), await top('faq'));
  await settled(page, 'faq');
  assert.ok(Math.abs(await page.evaluate(() => scrollY) - await top('faq')) <= 1);
  await swipe(page, 1); await settled(page, 'pricing');
  await swipe(page, 1); await settled(page, 'pricing');
  await swipe(page, -1); await settled(page, 'faq');
  // A header link puts the focus in its section; moving on from there is not undone.
  await page.locator('.nav a[href="#pricing"]').first().click();
  await settled(page, 'pricing');
  await swipe(page, -1); await settled(page, 'faq');
  assert.deepEqual(page.failed, []);
  await page.close();
});

test('Reduced motion keeps ordinary scrolling, also up from Pricing', { timeout: 30000 }, async () => {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' }), page = await open(1440, 900, context);
  await page.evaluate(() => document.querySelector('#pricing').scrollIntoView({ behavior: 'instant' }));
  await page.waitForTimeout(500);
  const from = await page.evaluate(() => scrollY);
  await page.mouse.move(700, 850);
  await page.mouse.wheel(0, -300);
  await page.waitForTimeout(800);
  assert.ok(Math.abs(from - 300 - await page.evaluate(() => scrollY)) <= 2);
  assert.deepEqual(page.failed, []);
  await context.close();
});

const say = (page, slide, text) => page.evaluate(([at, words]) => {
  const form = document.querySelector(`${at} .comp`);
  form.querySelector('input').value = words;
  form.requestSubmit();
}, [slide, text]);
const has = (page, where, text) => page.waitForFunction(([at, words]) => document.querySelector(at)?.textContent.includes(words), [where, text], { timeout: 30000 });
const press = (page, where) => page.evaluate((at) => document.querySelector(at).click(), where);

test("The shop's payment link opens the checkout note only when it is pressed, and the note goes away", { timeout: 60000 }, async () => {
  const page = await open(1440, 900), on = () => page.evaluate(() => document.querySelector('#co').classList.contains('on'));
  await say(page, '.s-shop', 'Buy one online');
  await page.waitForSelector('.s-shop .plink', { state: 'attached', timeout: 20000 });
  await page.waitForTimeout(2500);
  assert.equal(await on(), false, 'the link does not open by itself');
  await press(page, '.s-shop .plink');
  await page.waitForFunction(() => document.querySelector('#co').classList.contains('on'));
  await page.waitForFunction(() => !document.querySelector('#co').classList.contains('on'), null, { timeout: 8000 });
  assert.deepEqual(page.failed, []);
  await page.close();
});

test('In the Apartments demo a person joins in a side shelf, and the application is saved to the building files', { timeout: 90000 }, async () => {
  const page = await open(1440, 900);
  await say(page, '.s-lofts', 'Can I talk to a person?');
  await page.waitForSelector('.s-lofts .gcm button', { state: 'attached', timeout: 20000 });
  await page.evaluate(() => [...document.querySelectorAll('.s-lofts .gcm button')].find((button) => button.textContent === 'Ask for help').click());
  await has(page, '.s-lofts .sh-l', 'What would you like');
  assert.doesNotMatch(await page.textContent('.s-lofts .log'), /What would you like to know/, 'the person writes in the shelf, not in the chat');
  await page.evaluate(() => { const box = document.querySelector('.s-lofts .shelf input'); box.value = 'I want to move in on Friday'; box.closest('form').requestSubmit(); });
  await has(page, '.s-lofts .log', 'saved it to the building files');
  assert.match(await page.textContent('.s-lofts .kf li'), /Bob/);
  assert.deepEqual(page.failed, []);
  await page.close();
});

test('In the Admin demo a broken main model waits for a backup, and only the card says so', { timeout: 60000 }, async () => {
  const page = await open(1440, 900);
  await press(page, '#mp-play');
  await has(page, '#mp-ev', 'No backup set');
  await has(page, '#mp-ev', 'Answered');
  assert.match(await page.textContent('#mp-ev'), /Backup added/);
  assert.doesNotMatch(await page.textContent('.s-admin .log'), /connection|failed|backup/i);
  assert.deepEqual(page.failed, []);
  await page.close();
});

test("The paper shop's Request help button brings Rosa into the side shelf, not into the chat", { timeout: 60000 }, async () => {
  const page = await open(1440, 900);
  await press(page, '.s-shop .rh');
  await page.waitForFunction(() => document.querySelectorAll('.s-shop .sh-l > div:not(.typing)').length > 0, null, { timeout: 20000 });
  const first = await page.evaluate(() => document.querySelector('.s-shop .sh-l > div:not(.typing) p').textContent);
  assert.ok(first.length > 5);
  assert.ok(!(await page.textContent('.s-shop .log')).includes(first), 'the person writes in the shelf only');
  assert.deepEqual(page.failed, []);
  await page.close();
});

// A real finger: the browser makes the pointer events, and sends pointercancel only when it scrolls by itself.
async function phone(width, height) {
  const context = await browser.newContext({ viewport: { width, height }, hasTouch: true, isMobile: true }), page = await open(width, height, context);
  const wire = await context.newCDPSession(page);
  page.drag = async (x, y, far, steps = 8, pause = 16) => {
    await wire.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    for (let i = 1; i <= steps; i += 1) {
      await wire.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: y - (far * i) / steps }] });
      await page.waitForTimeout(pause);
    }
    await wire.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  };
  page.zoom = (scale) => wire.send('Emulation.setPageScaleFactor', { pageScaleFactor: scale });
  page.done = () => context.close();
  return page;
}

test('A finger moves one view, a short slow drag stays, and lists scroll by themselves', { timeout: 90000 }, async () => {
  const page = await phone(390, 844);
  await page.drag(200, 800, 20, 8, 60);
  await settled(page, 'street');
  await page.drag(200, 800, 70); await settled(page, 'Musician');
  await page.drag(30, 800, 70); await settled(page, 'Musician, minimized');
  await page.drag(30, 800, 24, 8, 50); await settled(page, 'Restaurant');
  await page.evaluate(() => document.querySelector('.nav a[href="#faq"]').click());
  await settled(page, 'faq');
  const list = await page.evaluate(() => { const box = document.querySelector('#faq .fq-list'), r = box.getBoundingClientRect(); return { x: r.x + 60, y: r.bottom - 50, height: box.clientHeight, row: box.querySelector('button').offsetHeight }; });
  assert.ok(list.height >= list.row * 2, 'at least two whole questions show');
  await page.drag(list.x, list.y, 90);
  await settled(page, 'faq');
  assert.ok(await page.evaluate(() => document.querySelector('#faq .fq-list').scrollTop) > 20, 'the list scrolls inside');
  assert.deepEqual(page.failed, []);
  await page.done();
});

test('A swipe that starts on a street door moves the page and does not open the door; a tap does', { timeout: 90000 }, async () => {
  const page = await phone(390, 844);
  await page.evaluate(() => { window.opened = 0; for (const target of [window, document]) target.addEventListener('scene-demo', () => { window.opened += 1; }, true); });
  await page.waitForFunction(() => document.querySelector('.wo.q-music')?.textContent.length > 0, null, { timeout: 15000 });
  await page.evaluate(() => document.querySelectorAll('.lots button')[7].click());
  // While the line is still typing the door has no chip over it, which would be a button of its own.
  await page.waitForFunction(() => document.querySelector('.wo.q-lofts')?.textContent.length > 4 && document.querySelector('.dmo.b-lofts:not(.on)'), null, { timeout: 15000 });
  const door = () => page.locator('.dmo.b-lofts').evaluate((chip) => { const r = chip.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; });
  let at = await door();
  await page.drag(at.x, at.y, 90);
  await settled(page, 'Musician');
  await page.waitForTimeout(2500);
  assert.equal(await page.evaluate(() => window.viewNow()), 'Musician');
  assert.equal(await page.evaluate(() => window.opened), 0);
  await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
  await settled(page, 'street');
  at = await door();
  await page.touchscreen.tap(at.x, at.y);
  await settled(page, 'Apartments');
  assert.deepEqual(page.failed, []);
  await page.done();
});

test('While zoomed in, the wheel and one finger are left to the browser', { timeout: 60000 }, async () => {
  const page = await phone(390, 844);
  await page.zoom(2);
  await page.waitForFunction(() => visualViewport.scale > 1.9);
  const taken = () => page.evaluate(() => {
    const event = new WheelEvent('wheel', { deltaY: 300, bubbles: true, cancelable: true });
    document.body.dispatchEvent(event);
    return event.defaultPrevented;
  });
  assert.equal(await taken(), false);
  await page.evaluate(() => { window.moves = []; addEventListener('touchmove', (event) => window.moves.push(event.defaultPrevented)); });
  await page.drag(200, 700, 90);
  await page.waitForTimeout(900);
  const moves = await page.evaluate(() => window.moves);
  assert.ok(moves.length && moves.every((held) => !held), JSON.stringify(moves));
  assert.notEqual(await page.evaluate(() => window.viewNow()), 'Musician');
  await page.zoom(1);
  await page.waitForFunction(() => visualViewport.scale < 1.01);
  await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
  await settled(page, 'street');
  await page.drag(200, 700, 90);
  await settled(page, 'Musician');
  await page.done();
});

for (const [width, height] of [[844, 390], [683, 320], [375, 553]]) {
  test(`In a ${width}x${height} window all of the street, Safety and FAQ can be reached`, { timeout: 90000 }, async () => {
    const page = await phone(width, height);
    // Swipes through the page and keeps, for each part, whether it was ever whole on screen at rest.
    const seen = new Set(), parts = () => page.evaluate(() => {
      const top = document.querySelector('.nav').offsetHeight - 1, on = (el) => { const r = el.getBoundingClientRect(); return r.height > 0 && r.top >= top && r.bottom <= innerHeight + 1; };
      const list = [['street end', document.querySelector('.first .counter')], ...[...document.querySelectorAll('#sf-q button,#faq .fq-list button')].map((b) => [b.textContent, b])];
      return list.filter(([, el]) => on(el)).map(([name]) => name);
    });
    const rest = () => page.waitForFunction(() => { const same = window.lastY === scrollY; window.lastY = scrollY; window.stillFor = same ? (window.stillFor || 0) + 1 : 0; return window.stillFor > 10; }, null, { timeout: 15000, polling: 60 });
    const look = async () => { for (const name of await parts()) seen.add(name); };
    await rest(); await look();
    for (let i = 0; i < 4 && (await page.evaluate(() => window.viewNow())) !== 'Musician'; i += 1) { await page.drag(20, height - 30, 90); await page.waitForTimeout(200); await rest(); await look(); }
    assert.equal(await page.evaluate(() => window.viewNow()), 'Musician');
    assert.ok(seen.has('street end'), 'the bottom of the street shows');
    await page.evaluate(() => document.querySelector('.nav a[href="#safety"]').click());
    await page.waitForTimeout(400); await rest(); await look();
    for (let i = 0; i < 24 && (await page.evaluate(() => window.viewNow())) !== 'pricing'; i += 1) {
      const at = await page.evaluate(() => { const box = [...document.querySelectorAll('.fq-list')].find((l) => { const r = l.getBoundingClientRect(); return r.top < innerHeight - 60 && r.bottom > 140; }), r = box?.getBoundingClientRect(); return r ? { x: r.x + 40, y: Math.min(innerHeight, r.bottom) - 20 } : { x: 40, y: innerHeight - 30 }; });
      await page.drag(at.x, at.y, 60); await page.waitForTimeout(200); await rest(); await look();
    }
    assert.equal(await page.evaluate(() => window.viewNow()), 'pricing');
    const all = await page.evaluate(() => [...document.querySelectorAll('#sf-q button,#faq .fq-list button')].map((b) => b.textContent));
    assert.deepEqual(all.filter((name) => !seen.has(name)), []);
    assert.deepEqual(page.failed, []);
    await page.done();
  });
}
