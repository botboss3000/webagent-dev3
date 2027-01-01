// Two businesses on the landing page's street with a story of their own: the hair salon's looks and places,
// and the restaurant dealing with a guest's own AI assistant. Last, the street going on after a visit to a demo.
import test from 'node:test';
import assert from 'node:assert/strict';
import { open } from './landing.fixture.mjs';

for (const [width, height, fit] of [[1440, 900, 'side'], [1280, 720, 'side'], [820, 1180, 'over'], [390, 844, 'over'], [390, 664, 'below']]) {
  test(`On the street the hair salon has looks to pick and three places at ${width}x${height}`, { timeout: 60000 }, async () => {
    const page = await open(width, height), street = page.locator('.hero');
    await page.waitForFunction(() => document.querySelectorAll('.hd').length === 12);
    await page.evaluate(() => document.querySelector('.lots').children[5].click());
    await page.waitForFunction(() => { const bubble = document.querySelector('.bb.b-salon'); return bubble && getComputedStyle(bubble).visibility === 'visible' && Number(bubble.style.opacity) === 1; }, null, { timeout: 15000 });
    await street.getByRole('button', { name: 'Bold look' }).click();
    await page.waitForTimeout(3200);
    const seen = await page.evaluate(() => {
      const box = (selector) => { const { left, top, right, bottom } = document.querySelector(selector).getBoundingClientRect(); return { left, top, right, bottom }; };
      return { look: document.querySelector('.hero').dataset.look, fit: document.querySelector('.desk').dataset.fit, bubble: box('.bb.b-salon'), desk: box('.dk'), line: box('.say'),
        paper: ['.bb.b-salon', '.dk-p u'].map((selector) => getComputedStyle(document.querySelector(selector)).backgroundColor), wide: document.documentElement.scrollWidth,
        staff: getComputedStyle(document.querySelector('.stf.b-salon .sta')).backgroundColor, font: getComputedStyle(document.querySelector('.wo.q-salon')).fontFamily, plain: getComputedStyle(document.querySelector('.say'), '::before').content };
    });
    assert.equal(seen.look, 'bold', 'a picked look stays');
    assert.equal(seen.fit, fit);
    assert.equal(seen.paper[0], seen.paper[1], 'the bubble and the little pages wear the same look');
    assert.ok(seen.desk.left >= 0 && seen.desk.right <= width && seen.desk.bottom <= height && seen.desk.top >= seen.line.bottom, JSON.stringify(seen));
    assert.ok(seen.desk.right <= seen.bubble.left || seen.desk.left >= seen.bubble.right || seen.desk.bottom <= seen.bubble.top || seen.desk.top >= seen.bubble.bottom, `nothing overlaps: ${JSON.stringify(seen)}`);
    assert.equal(seen.staff, seen.paper[0], 'and so do the staff messages');
    assert.match(seen.font, /Space Grotesk/, 'the line takes the lettering');
    assert.equal(seen.plain, 'none', 'and stays plain text, as in the other scenes');
    assert.equal(seen.wide, width);
    await street.getByRole('button', { name: 'In the page: see it in the demo' }).click();
    await page.waitForFunction(() => window.viewNow() === 'Hair salon', null, { timeout: 10000 });
    assert.deepEqual(await page.evaluate(() => { const { place, w } = document.querySelector('.s-salon .chat').dataset; return [place, w]; }), ['page', 'dark']);
    await page.close();
  });
}

// A guest's own AI assistant deals with the restaurant (docs/outside-agents.md): on the street it asks and
// brings back the answer, and in the demo it gets a guest's tools and the booking waits for the guest's yes.
for (const [width, height] of [[1280, 720], [390, 844]]) {
  test(`A guest's AI assistant asks the restaurant and books only with the guest's yes at ${width}x${height}`, { timeout: 60000 }, async () => {
    const page = await open(width, height);
    await page.waitForFunction(() => document.querySelectorAll('.hd').length === 12);
    await page.evaluate(() => document.querySelector('.lots').children[1].click());
    const bubble = (text) => page.waitForFunction((want) => document.querySelector('.bb.b-resto small')?.textContent === want, text, { timeout: 20000 });
    await bubble('Your AI assistant asks Basil & Ember');
    await bubble('Basil & Ember answers your AI assistant');
    assert.equal(await page.evaluate(() => document.querySelector('#s-out').textContent.startsWith('Basil & Ember answers your AI assistant:')), true, 'a screen reader hears who speaks');
    const press = (selector, text = '') => page.evaluate(([where, words]) => [...document.querySelectorAll('.s-resto ' + where)].find((button) => button.textContent.includes(words)).click(), [selector, text]);
    const log = (text) => page.waitForFunction((want) => document.querySelector('.s-resto .log').textContent.includes(want), text, { timeout: 15000 });
    const booked = () => page.evaluate(() => document.querySelectorAll('#tables .new').length);
    // Its door now leads to the demo with the assistant already in the chat.
    await page.locator('.dmo.on.b-resto').waitFor({ timeout: 15000 });
    await page.evaluate(() => document.querySelector('.dmo').click());
    await page.waitForFunction(() => !document.querySelector('.door-in') && window.viewNow() === 'Restaurant', null, { timeout: 15000 });
    assert.equal(await page.evaluate(() => document.querySelector('.s-resto .seg [aria-pressed=true]').dataset.role), 'ai');
    assert.match(await page.evaluate(() => document.querySelector('#resto-can').textContent), /A2A or MCP/);
    const header = await page.evaluate(() => ['.seg', '.mini', '.chat'].map((part) => { const { left, top, right, bottom } = document.querySelector('.s-resto ' + part).getBoundingClientRect(); return { left, top, right, bottom }; }));
    const [roles, mini, chat] = header;
    assert.ok(roles.top >= mini.bottom || roles.bottom <= mini.top || roles.left >= mini.right || roles.right <= mini.left, `the switch keeps clear of the minimize button: ${JSON.stringify(header)}`);
    if (width < 860) assert.ok(roles.left >= chat.left && roles.right <= chat.right, `the switch stays inside the chat: ${JSON.stringify(header)}`);
    await press('.chips button', 'burrata');
    await log("Sam's assistant gets a guest's tools");
    await press('.chips button', 'Table for 4');
    await page.waitForSelector('.s-resto .gc button', { state: 'attached' });
    assert.equal(await booked(), 0, 'nothing is booked before the yes');
    await press('.gc button', 'Approve');
    await log("Sam said yes, so it's booked: 4 at 7:30 tonight.");
    assert.equal(await booked(), 1);
    assert.deepEqual(page.failed, []);
    await page.close();
  });
}

test('A visitor\'s own question at the restaurant ends the assistant\'s errand: its door opens the demo as a guest', { timeout: 60000 }, async () => {
  const page = await open(1280, 720);
  await page.waitForFunction(() => document.querySelectorAll('.hd').length === 12);
  await page.evaluate(() => document.querySelector('.lots').children[1].click());
  await page.waitForFunction(() => document.querySelector('.bb.b-resto small')?.textContent === 'Basil & Ember answers your AI assistant', null, { timeout: 20000 });
  await page.locator('#s-in').fill('Anything gluten-free?');
  await page.locator('#s-in').press('Enter');
  await page.waitForFunction(() => document.querySelector('.bb.b-resto small')?.textContent === 'The host at Basil & Ember', null, { timeout: 15000 });
  await page.locator('.dmo.on.b-resto').waitFor({ timeout: 15000 });
  await page.evaluate(() => document.querySelector('.dmo').click());
  await page.waitForFunction(() => !document.querySelector('.door-in') && window.viewNow() === 'Restaurant', null, { timeout: 15000 });
  assert.equal(await page.evaluate(() => document.querySelector('.s-resto .seg [aria-pressed=true]').dataset.role), 'guest');
  assert.deepEqual(page.failed, []);
  await page.close();
});

// On a busy device the first frame after coming back is dated before the moment the street started again.
// Time ran backwards then: the door just used, still open, was drawn with a negative size, which stopped the street for good.
test('The street goes on after coming back through a door, also when the first frame is dated before its start', { timeout: 60000 }, async () => {
  const page = await open(1280, 720);
  await page.waitForFunction(() => document.querySelector('.wo.q-music')?.textContent.length > 0, null, { timeout: 15000 });
  // Kept at full motion: with less, as on a slow computer, the door is shut before anybody comes back.
  await page.evaluate(() => { window.WebAgentMotion.set(3); window.WebAgentMotion.set = () => {}; document.querySelectorAll('.lots button')[7].click(); });
  await page.locator('.dmo.on.b-lofts').click({ timeout: 40000 });
  await page.waitForFunction(() => !document.querySelector('.door-in') && window.viewNow() === 'Apartments', null, { timeout: 15000 });
  await page.waitForTimeout(300);
  await page.evaluate(() => {
    const now = performance.now.bind(performance);
    performance.now = () => now() + 150;
    scrollTo({ top: 0, behavior: 'instant' });
    document.querySelectorAll('.lots button')[10].click();
  });
  await page.locator('.dmo.on.b-lib').waitFor({ timeout: 20000 }).catch(() => assert.fail(`the street stands still: ${page.failed}`));
  assert.deepEqual(page.failed, []);
  await page.close();
});
