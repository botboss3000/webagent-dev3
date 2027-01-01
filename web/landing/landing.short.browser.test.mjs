// In a window too short for a whole section, swiping still reaches every part of the landing page.
import test from 'node:test';
import assert from 'node:assert/strict';
import { phone } from './landing.fixture.mjs';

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
    // On the small phone each swipe moves a list 45 px, about 22 swipes in all; a page that is stuck still ends here.
    const picked = () => page.evaluate(() => document.querySelector('#sf-q [aria-selected=true]').textContent);
    let held = '';
    for (let i = 0; i < 40 && (await page.evaluate(() => window.viewNow())) !== 'pricing'; i += 1) {
      const at = await page.evaluate(() => { const box = [...document.querySelectorAll('.fq-list')].find((l) => { const r = l.getBoundingClientRect(); return r.top < innerHeight - 60 && r.bottom > 140; }), r = box?.getBoundingClientRect(); return r ? { x: r.x + 40, y: Math.min(innerHeight, r.bottom) - 20 } : { x: 40, y: innerHeight - 30 }; });
      await page.drag(at.x, at.y, 60); await page.waitForTimeout(200); await rest(); await look();
      held ||= await picked();
    }
    if (width === 375) assert.equal(await picked(), held, 'the examples stop playing once the list is scrolled');
    assert.equal(await page.evaluate(() => window.viewNow()), 'pricing');
    const all = await page.evaluate(() => [...document.querySelectorAll('#sf-q button,#faq .fq-list button')].map((b) => b.textContent));
    assert.deepEqual(all.filter((name) => !seen.has(name)), []);
    assert.deepEqual(page.failed, []);
    await page.done();
  });
}

// The distance between two stops comes from the window's height: it stays above zero however low the window is.
test('In a window barely taller than the header the stops are still found, several of them in Safety', { timeout: 60000 }, async () => {
  const page = await phone(683, 320), head = await page.evaluate(() => document.querySelector('.nav').offsetHeight);
  for (const past of [60, 76, 82]) {
    await page.setViewportSize({ width: 683, height: head + past });
    await page.waitForTimeout(700);
    const stops = await page.evaluate(() => views().filter((view) => view.el?.id === 'safety').length);
    assert.ok(stops > 1 && stops < 100, `${past} px under the header: ${stops} stops`);
  }
  await page.done();
});

test('From a picked answer a swipe up always moves on, at any window height', { timeout: 120000 }, async () => {
  const page = await phone(683, 340), stuck = [];
  const still = () => page.waitForFunction(() => { const same = window.lastY === scrollY; window.lastY = scrollY; window.stillFor = same ? (window.stillFor || 0) + 1 : 0; return window.stillFor > 6; }, null, { timeout: 15000, polling: 50 });
  // Picks a request, and says how far past its answer the section ends.
  const pick = async (height) => {
    await page.setViewportSize({ width: 683, height });
    await page.evaluate(() => document.querySelector('.nav a[href="#safety"]').click());
    await page.waitForTimeout(300); await still();
    await page.evaluate(() => document.querySelectorAll('#sf-q button')[1].click());
    await page.waitForTimeout(300); await still();
    return page.evaluate(() => document.querySelector('#safety').getBoundingClientRect().bottom - innerHeight);
  };
  // The heights where the end of the section is only a few pixels past the answer, found by trying.
  const ends = [];
  let height = 340;
  for (const past of [12, 8, 7, 6, 5, 2]) {
    let end = await pick(height);
    for (let i = 0; i < 6 && Math.abs(end - past) >= 1; i += 1) { height += end > 0.5 ? Math.round(end - past) : -10; end = await pick(height); }
    ends.push(Math.round(end));
    const from = await page.evaluate(() => scrollY);
    await page.drag(20, 280, -90);
    await page.waitForTimeout(300); await still();
    if (from - await page.evaluate(() => scrollY) <= 12) stuck.push(`${past} at ${height}`);
  }
  assert.deepEqual(stuck, []);
  assert.ok(ends.some((end) => end >= 5 && end <= 8), `the close stops were tried: ${ends}`);
  // Coming up from the FAQ reaches the start of Safety too.
  await page.setViewportSize({ width: 844, height: 390 });
  await page.waitForTimeout(500); await still();
  await page.evaluate(() => document.querySelector('.nav a[href="#faq"]').click());
  await page.waitForTimeout(300); await still();
  const fromStart = () => page.evaluate(() => Math.round(document.querySelector('#safety').getBoundingClientRect().top - document.querySelector('.nav').offsetHeight));
  const way = [await fromStart()];
  for (let i = 0; i < 8 && way.at(-1) < -2; i += 1) { await page.drag(20, 250, -90); await page.waitForTimeout(300); await still(); way.push(await fromStart()); }
  assert.ok(Math.abs(way.at(-1)) < 3, `the way up: ${way}`);
  assert.deepEqual(page.failed, []);
  await page.done();
});
