// The landing page moves one whole view for each press of Down or Up, and on a computer every
// section below the demos fills the screen exactly, with nothing left to scroll after Pricing. Pricing shows the
// app's own plan cards.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { CONTENT, LEVELS } from '../components/plan-cards/plan-fixture.mjs';
import { WEB, browser, open, server, setPlansDown } from './landing.fixture.mjs';

const VIEWS = ['street',
  ...['Musician', 'Restaurant', 'Vet clinic', 'Apartments', 'Local shop', 'Hair salon', 'Admin'].flatMap((name) => [name, `${name}, minimized`]),
  'More demos', 'safety', 'faq', 'pricing'];

async function walk(page, key, views) {
  for (const view of views) {
    await page.keyboard.press(key);
    await page.waitForFunction((name) => {
      const same = window.lastY === scrollY && window.viewNow() === name;
      window.lastY = scrollY;
      window.stillFor = same ? (window.stillFor || 0) + 1 : 0;
      return window.stillFor > 2 && !document.getAnimations().some((animation) => animation.effect?.target?.matches?.('body > section'));
    }, view, { timeout: 15000, polling: 60 }).catch(async () => {
      assert.equal(await page.evaluate(() => window.viewNow()), view, `${key} should show ${view}`);
      assert.fail(`${key}: ${view} never came to rest`);
    });
  }
}

const [WIDTH, HEIGHT] = (process.env.LANDING_SIZE || '1440x900').split('x').map(Number);
test('Down and Up move one whole view at a time through the page', { timeout: 150000 }, async () => {
  const page = await open(WIDTH, HEIGHT);
  await walk(page, 'ArrowDown', VIEWS.slice(1));
  await walk(page, 'ArrowUp', VIEWS.slice(-7, -1).reverse());
  assert.deepEqual(page.failed, []);
  await page.close();
});

test('A second press during a jump goes on to the view after it', { timeout: 60000 }, async () => {
  const page = await open(1440, 900);
  const rest = (view) => page.waitForFunction((name) => {
    const same = window.lastY === scrollY && window.viewNow() === name;
    window.lastY = scrollY;
    window.stillFor = same ? (window.stillFor || 0) + 1 : 0;
    return window.stillFor > 5 && !document.getAnimations().some((animation) => animation.effect?.target?.matches?.('body > section'));
  }, view, { timeout: 8000, polling: 60 }).catch(async () => assert.equal(await page.evaluate(() => window.viewNow()), view));
  await page.evaluate(() => {
    const safety = document.querySelector('#safety');
    scrollTo({ top: safety.getBoundingClientRect().top + scrollY - document.querySelector('.nav').offsetHeight, behavior: 'instant' });
  });
  await rest('safety');
  for (const [key, view] of [['ArrowDown', 'pricing'], ['ArrowUp', 'safety'], ['ArrowDown', 'pricing'], ['ArrowUp', 'safety']]) {
    await page.keyboard.press(key);
    await page.waitForFunction((from) => Math.abs(scrollY - from) > 20, await page.evaluate(() => scrollY), { polling: 'raf' });
    await page.keyboard.press(key);
    await rest(view);
  }
  // Between the demos and Safety the page jumps: it is at its new place at once, and the sections are moved to look like
  // a scroll. The second press comes most of the way through: at the start they are off by just one view, which hides a mistake.
  for (const [key, view] of [['ArrowUp', 'Admin, minimized'], ['ArrowDown', 'More demos'], ['ArrowDown', 'faq']]) {
    await page.keyboard.press(key);
    if (view !== 'More demos') {
      await page.waitForFunction((again) => {
        const moving = document.getAnimations().filter((animation) => animation.effect?.target?.matches?.('body > section'));
        for (const animation of moving) animation.currentTime = 500;
        if (moving.length) document.body.dispatchEvent(new KeyboardEvent('keydown', { key: again, bubbles: true, cancelable: true }));
        return moving.length > 0;
      }, key, { polling: 'raf', timeout: 5000 });
    }
    await rest(view);
  }
  assert.deepEqual(page.failed, []);
  await page.close();
});

test('A demo stands square on with its chat open and with it minimized', { timeout: 60000 }, async () => {
  const page = await open(1440, 900);
  for (const view of VIEWS.slice(1, 5)) {
    await walk(page, 'ArrowDown', [view]);
    // The wheel eases into place after the page has stopped, for longer when the computer is busy.
    await page.waitForFunction(() => /^translate3d\(0px, 0px, 0px\) rotate\(0deg\)/.test([...document.querySelectorAll('.slide')].find((slide) => !slide.inert).style.transform), null, { timeout: 8000 })
      .catch(() => assert.fail(`${view} is still turned`));
  }
  await page.close();
});

test('The app is fetched ahead in the background, without running it', { timeout: 40000 }, async () => {
  const page = await browser.newPage(), asked = [], failed = [];
  page.on('response', (response) => {
    const { pathname } = new URL(response.url());
    asked.push(pathname);
    if (!response.ok()) failed.push(pathname);
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  assert.ok(!asked.includes('/app'), 'the landing page comes first');
  // A visitor about to press the button does not wait for the pause.
  await page.hover('.nav a[href="/app"]');
  for (let count = -1; count !== asked.length || !asked.includes('/web/chat/chat.js');) {
    count = asked.length;
    await page.waitForTimeout(700);
  }
  for (const path of ['/web/shell/shell.js', '/web/shell/shell.css', '/web/chat/session/session.js', '/web/pages/sessions/js/sessions-page.js']) {
    assert.ok(asked.includes(path), `${path} is fetched`);
  }
  assert.equal(asked.filter((path) => path === '/web/shell/shell.js').length, 1, 'each file once');
  assert.deepEqual(asked.filter((path) => path.startsWith('/api/')), ['/api/v3/plans'], 'the app does not run, and Pricing only reads the public plans');
  assert.deepEqual(failed.filter((path) => path.startsWith('/web/')), [], 'every named file exists');
  await page.close();
});

test('A visitor who saves data is not sent the app until they ask', { timeout: 30000 }, async () => {
  const page = await browser.newPage(), asked = [];
  page.on('request', (request) => asked.push(new URL(request.url()).pathname));
  await page.addInitScript(() => Object.defineProperty(navigator, 'connection', { value: { saveData: true, effectiveType: '4g' } }));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForTimeout(4500);
  assert.ok(!asked.includes('/app'));
  await page.close();
});

test('The keys keep their own job in a text box and on a slider', { timeout: 30000 }, async () => {
  const page = await open(1440, 900);
  await page.evaluate(() => document.querySelector('#pricing').scrollIntoView({ behavior: 'instant' }));
  const slider = page.locator('#plans input[type=range]');
  await slider.focus();
  const before = await page.evaluate(() => [scrollY, +document.querySelector('#plans input[type=range]').value]);
  await page.keyboard.press('ArrowUp');
  const after = await page.evaluate(() => [scrollY, +document.querySelector('#plans input[type=range]').value]);
  assert.deepEqual(after, [before[0], before[1] + 1]);
  await page.locator('#fq-ask input').fill('is it safe');
  // The page settles on the section the box is in.
  await page.waitForTimeout(1200);
  const at = await page.evaluate(() => scrollY);
  await page.keyboard.press('ArrowDown');
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => scrollY), at);
  await page.close();
});

test("Pricing shows the app's plans: real limits, the proposed Pro, and the way into the app", { timeout: 40000 }, async () => {
  const page = await open(1440, 900);
  await page.waitForSelector('.plan-card');
  const cards = await page.evaluate(() => [...document.querySelectorAll('.plan-card')].map((card) => ({ name: card.querySelector('.plan-name').textContent, mark: card.querySelector('.plan-mark')?.textContent || '',
    people: card.querySelector('.plan-lines li:nth-child(2) b').textContent, goes: card.querySelector('.plan-button').getAttribute('href') })));
  const people = (id) => LEVELS.find((plan) => plan.id === id).limits.agent_users + ' people';
  assert.deepEqual(cards, [{ name: 'Free', mark: '', people: people('free'), goes: '/app' }, { name: 'Plus', mark: '', people: people('plus'), goes: '/app#/plans' }, { name: 'Pro', mark: 'Proposed', people: '5,000 people', goes: '/app#/plans' }]);
  assert.equal(await page.locator('.price h2').textContent(), CONTENT.title, 'one title for both pages');
  assert.equal(await page.locator('.silk-lines-canvas').count(), 3, 'each lower section has its silk lines');
  assert.deepEqual(page.failed, []);
  await page.close();
  // Without the plans the page still works and says where they are.
  setPlansDown(true);
  try {
    const without = await open(1440, 900);
    await without.waitForSelector('#plans a[href="/app#/plans"]');
    assert.deepEqual(without.failed, []);
    await without.close();
  } finally { setPlansDown(false); }
});

for (const [width, height] of [[1366, 768], [1920, 1080], [2560, 1440]]) {
  test(`Each section fills a ${width}x${height} screen exactly`, { timeout: 30000 }, async () => {
    const page = await open(width, height);
    for (const id of ['safety', 'faq', 'pricing']) {
      const fit = await page.evaluate(async (name) => {
        const section = document.getElementById(name), header = document.querySelector('.nav').offsetHeight;
        scrollTo({ top: section.getBoundingClientRect().top + scrollY - header, behavior: 'instant' });
        await new Promise((resolve) => setTimeout(resolve, 150));
        const parts = [...section.querySelector('.wrap').children].map((part) => part.getBoundingClientRect().bottom);
        const handle = document.querySelector('#rail .th').getBoundingClientRect();
        return { view: window.viewNow(), line: document.querySelector('#rail').getBoundingClientRect().bottom - handle.top - handle.height / 2, whole: Math.max(...parts) <= innerHeight,
          left: document.documentElement.scrollHeight - innerHeight - Math.round(scrollY) };
      }, id);
      assert.equal(fit.view, id, 'no other section shows');
      assert.ok(fit.whole, `${id} shows whole`);
      if (id !== 'pricing') continue;
      assert.ok(await page.evaluate(() => { const box = document.querySelector('#pricing'); return box.scrollHeight - box.clientHeight; }) <= 1, 'Pricing has no empty height of its own to scroll');
      assert.ok(fit.left <= 1, `nothing to scroll after Pricing, found ${fit.left}px`);
      assert.ok(Math.abs(fit.line) <= 1, `the scroll rail ends at Pricing, found ${fit.line}px of line below the handle`);
    }
    await page.close();
  });
}

async function visitor() {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } }), failed = [];
  return { context, failed, async visit() {
    const page = await open(1440, 900, context);
    page.on('pageerror', (error) => failed.push(String(error)));
    return page;
  } };
}
const level = (wanted) => (page) => page.waitForFunction((n) => window.WebAgentMotion.level === n, wanted, { timeout: 20000, polling: 50 });
const street = (page) => page.evaluate(() => document.querySelector('#street').toDataURL());
const shown = (page) => page.evaluate(() => [...document.querySelectorAll('.slide:not(.xtra):not(.gone)')].filter((slide) => slide.style.visibility !== 'hidden').length);

test('A device that cannot keep up stays with the simple page, now and on the next visit', { timeout: 60000 }, async () => {
  const { context, failed, visit } = await visitor(), page = await visit();
  // Every frame costs 90 ms, whatever computer runs this test.
  await page.evaluate(() => {
    const drag = () => { const end = performance.now() + 90; while (performance.now() < end); requestAnimationFrame(drag); };
    drag();
  });
  await page.waitForFunction(() => JSON.parse(localStorage.getItem('webagent-landing-step') || '{}').level === 1, null, { timeout: 40000, polling: 200 });
  await page.close();
  const again = await visit();
  // The street stands still while the question types itself and is answered over it.
  await again.waitForFunction(() => document.querySelector('.gh .wo')?.textContent.length > 3);
  const before = await street(again);
  await again.waitForFunction(() => document.querySelector('.bb')?.style.visibility === 'visible', null, { timeout: 15000 });
  assert.ok(await street(again) === before, 'the street should stand still');
  assert.equal(await again.evaluate(() => window.WebAgentMotion.level), 1);
  // Then the staff message comes in below it.
  const staff = () => again.waitForFunction(() => [...document.querySelectorAll('.stf')].some((message) => message.style.visibility === 'visible' && message.innerText.includes('Staff only')), null, { timeout: 15000 });
  await staff();
  // The next business still arrives, and Down still goes from slide to slide, one at a time.
  await again.keyboard.press('ArrowRight');
  // The last business fades away first, with its staff message, and only then is the next one painted.
  await again.waitForFunction(() => [...document.querySelectorAll('.stf')].every((message) => message.style.visibility !== 'visible'), null, { timeout: 5000 });
  assert.ok(await street(again) !== before, 'the next business should be on show');
  await walk(again, 'ArrowDown', VIEWS.slice(1, 4));
  assert.equal(await shown(again), 1);
  assert.deepEqual(failed, []);
  await context.close();
});

test('The page wakes up step by step while it runs smoothly, and goes back one step when it does not', { timeout: 60000 }, async () => {
  const { context, failed, visit } = await visitor(), page = await visit();
  assert.equal(await page.evaluate(() => { window.WebAgentMotion.judge = () => 0; return window.WebAgentMotion.level; }), 1);
  await level(2)(page);
  const before = await street(page);
  await page.waitForTimeout(300);
  assert.ok(await street(page) !== before, 'the street should move from the second step on');
  await level(3)(page);
  await walk(page, 'ArrowDown', VIEWS.slice(1, 2));
  assert.equal(await page.evaluate(() => document.querySelector('#stage').dataset.act), '3');
  assert.ok(await shown(page) > 1, 'the neighbouring slides should stand beside the first');
  await page.evaluate(() => { window.WebAgentMotion.judge = () => 2; dispatchEvent(new Event('scroll')); });
  await level(2)(page);
  await page.evaluate(() => { window.WebAgentMotion.judge = () => 0; });
  await page.waitForTimeout(1500);
  assert.equal(await page.evaluate(() => window.WebAgentMotion.level), 2, 'it should not try the last step again');
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('webagent-landing-step')).level), 2);
  assert.equal(await shown(page), 1);
  assert.deepEqual(failed, []);
  await context.close();
});

test('On the still street each line has its own lettering and one cursor, and the silk keeps its shape', { timeout: 60000 }, async () => {
  const { context, failed } = await visitor(), page = await context.newPage();
  page.on('pageerror', (error) => failed.push(String(error)));
  await page.addInitScript(() => {
    localStorage.setItem('webagent-landing-step', JSON.stringify({ level: 1, at: Date.now() }));
    window.__street = (api) => { window.street = api; };
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForFunction(() => window.street?.CY.length === 12);
  await page.evaluate(() => { window.WebAgentMotion.judge = () => 2; window.WebAgentMotion.set(1); });
  const fonts = new Set(), silk = new Set();
  for (let index = 0; index < 12; index += 1) {
    if (index) {
      await page.evaluate((n) => document.querySelector('.lots').children[n].click(), index);
      // It fades: for a moment the last business is still there, partly see-through.
      if (index === 1) await page.waitForFunction(() => { const seen = Number(getComputedStyle(document.querySelector('#street')).opacity); return seen > 0 && seen < 1 && document.querySelector('.hd.lit').dataset.h === 'music'; }, null, { timeout: 3000, polling: 'raf' });
    }
    await page.waitForFunction((n) => document.querySelector('.hd.lit')?.dataset.h === window.street.CY[n].id && !document.querySelector('#street').getAnimations().length && document.querySelector('#street').width > 0, index);
    // The business after this one is prepared in the meantime, and its cursor must not show over this line.
    await page.waitForFunction((n) => { const { CY, lot, at } = window.street; return CY[n].word && lot(at + 1).word; }, index);
    const line = await page.evaluate(() => {
      const words = [...document.querySelectorAll('.gh .wo')].filter((word) => getComputedStyle(word).visibility === 'visible'), style = getComputedStyle(words[0]);
      return { count: words.length, own: words[0].classList.contains(document.querySelector('#s-in').className), font: `${style.fontStyle} ${style.fontWeight} ${style.fontFamily}` };
    });
    assert.deepEqual([line.count, line.own], [1, true], `one cursor at business ${index}`);
    fonts.add(line.font);
    // Where the first strand of silk crosses a few columns on the right, found by its color against the sky.
    silk.add(await page.evaluate(() => {
      const canvas = document.querySelector('#street'), pen = canvas.getContext('2d'), top = Math.round(document.querySelector('.say').getBoundingClientRect().bottom - canvas.getBoundingClientRect().top);
      return [1180, 1240, 1300].map((x) => {
        const { data } = pen.getImageData(x, top, 1, 130), luma = (y) => data[y * 4] + data[y * 4 + 1] + data[y * 4 + 2];
        for (let y = 2; y < 130; y += 1) if (Math.abs(luma(y) - luma(y - 2)) > 60) return y;
        return -1;
      }).join();
    }));
  }
  assert.equal(fonts.size, 12, [...fonts].join(' | '));
  const heights = [...silk].map((shape) => shape.split(',').map(Number));
  assert.ok(heights.flat().every((y) => y > 0), JSON.stringify(heights));
  for (const shape of heights) shape.forEach((y, i) => assert.ok(Math.abs(y - heights[0][i]) <= 2, `the silk should not change shape: ${JSON.stringify(heights)}`));
  assert.deepEqual(failed, []);
  await context.close();
});

test('Smooth motion, one hiccup and a 30 frame limit are not taken for a slow device', { timeout: 20000 }, async () => {
  const page = await open(1440, 900);
  const judged = await page.evaluate(() => {
    const many = (gap, count) => Array(count).fill(gap), { judge } = window.WebAgentMotion;
    return {
      smooth: judge(many(16.7, 90)), hiccup: judge([...many(16.7, 75), 250]), limited: judge(many(33.3, 45)),
      slow: judge([...many(33.3, 20), ...many(50, 17)]), crawling: judge(many(120, 13)), frozen: judge([650]), resting: judge([]),
    };
  });
  assert.deepEqual(judged, { smooth: 0, hiccup: 0, limited: 0, slow: 1, crawling: 2, frozen: 2, resting: 0 });
  await page.close();
});

for (const [width, height] of [[1440, 900], [390, 844]]) {
  test(`The hair salon's chat moves between floating, side panel and a box in the page at ${width}x${height}`, { timeout: 60000 }, async () => {
    const page = await open(width, height);
    for (let i = 0; i < 40 && !(await page.evaluate(() => window.viewNow() === 'Hair salon')); i++) { await page.keyboard.press('ArrowDown'); await page.waitForTimeout(900); }
    // A key pressed during the last bit of scrolling would stop the page just short of the demo.
    const settled = async () => {
      await page.evaluate(() => { window.stillFor = 0; });
      await page.waitForFunction(() => { const same = window.lastY === scrollY; window.lastY = scrollY; window.stillFor = same ? window.stillFor + 1 : 0; return window.stillFor > 5; }, null, { polling: 60 });
    };
    // A real press at the button's place. locator.click() scrolls the page itself while a busy demo still moves, and lands on another demo.
    const press = async (button) => {
      await page.waitForFunction((el) => {
        const r = el.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2, same = window.lastX === x + ',' + y;
        window.lastX = x + ',' + y;
        return same && r.width > 0 && el.contains(document.elementFromPoint(x, y));
      }, await button.elementHandle(), { polling: 100, timeout: 15000 });
      const at = await button.evaluate((el) => { const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; });
      await page.mouse.click(at.x, at.y);
    };
    await settled();
    const pick = async (name) => {
      await press(page.locator('.s-salon .plc').getByRole('button', { name }));
      // The chat glides to its place: measure once it has stopped there.
      await page.waitForTimeout(700);
      await page.waitForFunction(() => !document.querySelector('.s-salon .chat').getAnimations().length);
      return page.evaluate(() => {
        const box = (selector) => document.querySelector(selector).getBoundingClientRect();
        const [chat, site, bar] = ['.s-salon .chat', '.s-salon .mw', '.s-salon .adr'].map(box);
        return { left: chat.left - site.left, right: site.right - chat.right, bottom: site.bottom - chat.bottom, top: chat.top - bar.bottom, text: box('.s-salon .s-p').right > chat.left };
      });
    };
    const phone = width < 600, near = (value, want) => assert.ok(Math.abs(value - want) < 1.5, `${value} should be ${want}`);
    const panel = await pick('Side panel');
    // A phone gets the floating window, as on a real website.
    if (phone) assert.ok(panel.right > 5 && panel.top > 30);
    else { near(panel.right, 0); near(panel.bottom, 0); near(panel.top, 0); assert.equal(panel.text, false, 'the page makes room'); }
    const placed = await pick('In the page');
    assert.ok(placed.left > 5 && placed.right > (phone ? 5 : 300) && placed.bottom > 5);
    assert.equal(await page.locator('.s-salon .mini').isVisible(), false, 'nothing to minimize it to');
    await page.evaluate(() => document.activeElement.blur());
    await page.keyboard.press('ArrowDown');
    await page.waitForFunction(() => window.viewNow() === 'Admin', null, { timeout: 8000 }).catch(async () => assert.equal(await page.evaluate(() => window.viewNow()), 'Admin'));
    await settled();
    await page.keyboard.press('ArrowUp');
    await page.waitForFunction(() => window.viewNow() === 'Hair salon', null, { timeout: 8000 }).catch(async () => assert.equal(await page.evaluate(() => window.viewNow()), 'Hair salon'));
    await settled();
    const floating = await pick('Floating');
    assert.ok(floating.right > 5 && floating.bottom > 5 && floating.top > 5);
    await press(page.locator('.s-salon .mini'));
    await page.waitForFunction(() => window.viewNow() === 'Hair salon, minimized');
    assert.deepEqual(page.failed, []);
    await page.close();
  });
}

// The demos show the app's own approval card: built by
// web/chat/core/approval-card.js, which the chat panel imports too, loaded only when one is shown,
// its buttons answering on the page alone, and the app's card styles reaching nothing else.
test('The approval card is the app\'s own, loads when needed, sends nothing and keeps its styles to itself', { timeout: 60000 }, async () => {
  const shared = await readFile(path.join(WEB, 'chat/core/approval-card.js'), 'utf8');
  const panel = await readFile(path.join(WEB, 'chat/core/chat-action-panel.js'), 'utf8');
  const landing = await readFile(path.join(WEB, 'landing/guard-cards.js'), 'utf8');
  assert.match(shared, /export function buildApprovalCard\(/);
  assert.match(panel, /import \{[^}]*buildApprovalCard[^}]*\} from '\.\/approval-card\.js'/, 'the app builds its card there');
  assert.match(landing, /import \{buildApprovalCard\} from '\/web\/chat\/core\/approval-card\.js'/, 'the landing page builds it there too');
  assert.doesNotMatch(landing, /chat-action-(heading|approve)|Did you ask for this|label:'Approve/, 'no copy of its markup or words');
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } }), asked = [], sent = [];
  page.on('request', (request) => {
    const where = new URL(request.url()).pathname;
    asked.push(where);
    // The page fetches the app's files ahead in the background (app-ahead.js) and Pricing reads the plans; anything else is a send.
    if (request.method() !== 'GET' || !/^\/(web\/.*|app|config\/web\/plans(-mock)?\.json|api\/v3\/plans)?$/.test(where)) sent.push(request.method() + ' ' + where);
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForTimeout(600);
  assert.ok(!asked.includes('/web/landing/guard-cards.js') && !asked.includes('/web/landing/guard-cards.css'), 'not loaded with the page');
  const card = '.slide[data-name="Admin"] .gcm';
  const book = () => page.evaluate(() => { const form = document.querySelector('.slide[data-name="Admin"] .comp'); form.querySelector('input').value = 'Book Tuesday at 3'; form.requestSubmit(); });
  await page.evaluate(() => {
    document.querySelector('.slide[data-name="Admin"] .seg button[data-role="staff"]').click();
    const choice = document.querySelector('#g-book');
    choice.value = 'require_approval';
    choice.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await book();
  await page.waitForSelector(`${card} .chat-action`, { state: 'attached', timeout: 15000 });
  for (const file of ['/web/landing/guard-cards.js', '/web/chat/core/approval-card.js', '/web/landing/guard-cards.css', '/web/chat/panels/panels.css']) assert.ok(asked.includes(file), `${file} is loaded when the card shows`);
  assert.match(await page.textContent(`${card} .chat-action`), /Need approval:/);
  // Deny: the card shows the answer and nothing goes out.
  await page.evaluate((at) => document.querySelector(`${at} .chat-action-deny`).click(), card);
  await page.waitForTimeout(800);
  assert.match(await page.textContent(`${card} .gc-said`), /^Denied/);
  assert.ok(await page.evaluate((at) => document.querySelector(`${at} .chat-action-approve`).disabled, card), 'an answered card takes no second answer');
  assert.deepEqual(sent, [], 'answering makes no request, and nothing was ever sent');
  // Every element an app card rule matches sits inside a demo card.
  const stray = await page.evaluate(() => {
    const host = [...document.styleSheets].find((s) => s.href?.endsWith('/web/landing/guard-cards.css'));
    const sheet = [...host.cssRules].find((r) => r.href?.endsWith('panels.css')).styleSheet;
    const out = new Set();
    const walk = (rules) => { for (const rule of rules) { if (rule.cssRules?.length && !rule.selectorText) walk(rule.cssRules); else if (rule.selectorText) {
      let hits = []; try { hits = [...document.querySelectorAll(rule.selectorText)]; } catch {}
      for (const el of hits) if (!el.closest('.gc')) out.add(rule.selectorText.slice(0, 80)); } } };
    walk(sheet.cssRules);
    return [...out];
  });
  assert.deepEqual(stray, [], 'the app card styles reach nothing outside the cards');
  await page.close();
});

// Asking for the same approval again replaces the unanswered card, so one change cannot be approved twice.
test('A demo shows one open card per approval, and an answered change is not offered again', { timeout: 60000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const sl = '.slide[data-name="Admin"]';
  const say = (text) => page.evaluate(([sl, text]) => { const f = document.querySelector(sl + ' .comp'); f.querySelector('input').value = text; f.requestSubmit(); }, [sl, text]);
  await page.evaluate((sl) => document.querySelector(sl + ' .seg button[data-role="staff"]').click(), sl);
  await say('Set notebooks to 20');
  await say('Set notebooks to 20');
  // Both replies have played (each says why it waits) before the card is answered.
  await page.waitForFunction((sl) => (document.querySelector(sl + ' .log').textContent.match(/so it waits for your yes/g) || []).length === 2 && document.querySelector(sl + ' .gcm .chat-action'), sl, { timeout: 30000 });
  assert.equal(await page.locator(sl + ' .gcm').count(), 1, 'one card');
  await page.evaluate((sl) => document.querySelector(sl + ' .gcm .chat-action-approve').click(), sl);
  await page.waitForFunction((sl) => /Updated: 20 notebooks in stock\./.test(document.querySelector(sl + ' .log').textContent), sl, { timeout: 30000 });
  await say('Set notebooks to 20');
  await page.waitForFunction((sl) => /Notebooks are already at 20\./.test(document.querySelector(sl + ' .log').textContent), sl, { timeout: 30000 });
  assert.equal(await page.locator(sl + ' .gcm').count(), 1, 'no new card once it is answered');
  await page.close();
});

test('A street door goes in to that business\'s demo: its See demo chip once the answer is there, or the door itself at any time', async () => {
  const page = await open(WIDTH, HEIGHT);
  // Clicks at the measured middle of the chip's place; the chip is placed there, hidden, as soon as the line starts.
  const press = async (id) => {
    const at = await page.locator(`.dmo.b-${id}`).evaluate((chip) => { const r = chip.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; });
    await page.mouse.click(at.x, at.y);
  };
  const lands = (name) => page.waitForFunction((n) => !document.querySelector('.door-in') && window.viewNow() === n, name, { timeout: 15000 })
    .catch(async () => assert.fail(`${name} demo did not come in; showing ${await page.evaluate(() => window.viewNow())}`));
  // Northgate: the chip shows once the answer is there, before the staff message, and pressing it goes in.
  // The street takes a dot only once it has begun, with the first line typing.
  await page.waitForFunction(() => document.querySelector('.wo.q-music')?.textContent.length > 0, null, { timeout: 15000 });
  await page.evaluate(() => document.querySelectorAll('.lots button')[7].click());
  await page.locator('.dmo.on.b-lofts').waitFor({ timeout: 40000 });
  assert.equal(await page.locator('.dmo').getAttribute('aria-label'), 'See demo: Northgate Lofts');
  assert.ok(await page.evaluate(() => document.querySelector('.bb.b-lofts')?.textContent.includes('cats') && !document.querySelector('.stf.b-lofts.a')), 'the chip comes after the answer and before the staff message');
  await press('lofts');
  await lands('Apartments');
  // The library, under More demos: its door, pressed while the question is still typing, before any chip.
  await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
  await page.evaluate(() => document.querySelectorAll('.lots button')[10].click());
  await page.locator('.dmo.b-lib:not(.on)').waitFor({ state: 'attached', timeout: 15000 });
  // A few letters in, the street can still be settling on the library: the door takes the tap all the same.
  await page.waitForFunction(() => document.querySelector('.wo.q-lib')?.textContent.length >= 5, null, { timeout: 15000 });
  assert.equal(await page.locator('.dmo.on').count(), 0, 'no chip yet');
  await press('lib');
  await lands('Library');
  // A question the visitor types: the business that answers it gets its chip too.
  await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
  await page.locator('#s-in').fill('Can I book a table for two tonight?');
  await page.locator('#s-in').press('Enter');
  await page.locator('.dmo.on.b-resto').waitFor({ timeout: 20000 });
  assert.deepEqual(page.failed, []);
  await page.close();
});

// The Admin console's permissions are the app's three (Allow, Require approval, Off): Require approval
// shows the app's card to the person who asked, and Tool use counts calls the way the app's page words them.
test('Admin permissions use the app\'s choices and its approval card, and Tool use counts the calls', { timeout: 60000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const sl = '.slide[data-name="Admin"]';
  assert.deepEqual(await page.$$eval('#g-book option', (o) => o.map((x) => x.textContent)), ['Allow', 'Require approval', 'Off']);
  assert.equal(await page.locator('#g-mask').count(), 0, 'no phone-hiding switch');
  const say = (text) => page.evaluate(([sl, text]) => { const f = document.querySelector(sl + ' .comp'); f.querySelector('input').value = text; f.requestSubmit(); }, [sl, text]);
  await page.evaluate(() => document.querySelector('.slide[data-name="Admin"] .seg button[data-role="staff"]').click());
  await page.evaluate(() => { const g = document.querySelector('#g-book'); g.value = 'require_approval'; g.dispatchEvent(new Event('change', { bubbles: true })); });
  await say('Book Tuesday at 3');
  await page.waitForSelector(sl + ' .gcm .chat-action', { state: 'attached', timeout: 15000 });
  assert.match(await page.textContent(sl + ' .gcm .chat-action'), /Need approval:/);
  assert.match(await page.textContent('#audit'), /book_appointment0 calls · asked 1/);
  await page.evaluate((sl) => document.querySelector(sl + ' .gcm .chat-action-approve').click(), sl);
  await page.waitForFunction((sl) => /Booked for Tuesday/.test(document.querySelector(sl + ' .log').textContent), sl, { timeout: 15000 });
  assert.match(await page.textContent('#audit'), /book_appointment1 call · asked 1/);
  await page.evaluate(() => { const g = document.querySelector('#g-book'); g.value = 'off'; g.dispatchEvent(new Event('change', { bubbles: true })); });
  await say('Book Tuesday at 3');
  await page.waitForFunction((sl) => /Bookings are switched off here/.test(document.querySelector(sl + ' .log').textContent), sl, { timeout: 15000 });
  await page.close();
});

// A card asked for twice is shown once: answering the first while the second reply still plays
// leaves the second saying nothing is waiting, instead of a new card for something already settled.
test('A card settled while its second request still plays is not shown again', { timeout: 60000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const sl = '.slide[data-name="Admin"]';
  await page.evaluate((sl) => document.querySelector(sl + ' .seg button[data-role="staff"]').click(), sl);
  const say = (text) => page.evaluate(([sl, text]) => { const f = document.querySelector(sl + ' .comp'); f.querySelector('input').value = text; f.requestSubmit(); }, [sl, text]);
  await say('Set notebooks to 20');
  await page.waitForSelector(sl + ' .gcm .chat-action-approve', { state: 'attached', timeout: 15000 });
  await say('Set notebooks to 20');
  await page.evaluate((sl) => document.querySelector(sl + ' .gcm .chat-action-approve').click(), sl);
  await page.waitForFunction((sl) => /Notebooks are already at 20\./.test(document.querySelector(sl + ' .log').textContent), sl, { timeout: 30000 });
  await page.waitForTimeout(1500);
  assert.equal(await page.locator(sl + ' .gcm').count(), 1, 'only the answered card');
  await page.close();
});

// A signed-in customer's refund request brings up the app's Ask a person for help card before anybody is alerted.
test('The shop demo passes a refund request on only after Ask for help, and Not now sends nothing', { timeout: 90000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const sl = '.slide[data-name="Local shop"]';
  const say = (text) => page.evaluate(([sl, text]) => { const f = document.querySelector(sl + ' .comp'); f.querySelector('input').value = text; f.requestSubmit(); }, [sl, text]);
  const seen = (re) => page.waitForFunction(([sl, src]) => new RegExp(src).test(document.querySelector(sl + ' .log').textContent), [sl, re.source], { timeout: 30000 });
  const cards = () => page.locator(sl + ' .gcm .staff-card').count();
  // A sold-out item gives its restock date and offers no email.
  await say('Is the planner back?');
  await seen(/Sold out for now\. The restock lands/);
  assert.doesNotMatch(await page.textContent(sl + ' .log'), /email/i);
  await say('I want a refund');
  await seen(/need you to sign in/);
  await say('Sign in as Ellis');
  // Another question while the agent waits for the details drops the refund: no card, the question answered.
  await say('I want a refund');
  await say('Any discount codes?');
  await seen(/The shop offers WELCOME10/);
  await page.waitForTimeout(800);
  assert.equal(await cards(), 0, 'no card for a message without refund details');
  // Part of the details: the agent asks for the rest.
  await say('I want a refund');
  await say('HP-20391');
  await seen(/I still need the amount and the reason\./);
  assert.equal(await cards(), 0);
  // What was given is kept: the amount and reason in a second message complete the request.
  await say('$18.50, the planner came with a bent cover');
  await page.waitForSelector(sl + ' .gcm .staff-card', { state: 'attached', timeout: 30000 });
  assert.doesNotMatch(await page.textContent(sl + ' .log'), /I still need the order number/);
  assert.match(await page.textContent(sl + ' .gcm .staff-card'), /Reason: Refund request: order HP-20391, 18\.50 USD \(checked against the order\)\. Customer's own words: "the planner came with a bent cover"/);
  // Asking again before answering replaces the card: one request, one card that can pass it on.
  await say('I want a refund');
  await say('HP-20391, $18.50, the planner came with a bent cover');
  await page.waitForFunction((sl) => (document.querySelector(sl + ' .log').textContent.match(/you choose:/g) || []).length === 2 && document.querySelector(sl + ' .gcm .staff-card'), sl, { timeout: 30000 });
  await page.waitForTimeout(800);
  assert.equal(await cards(), 1, 'one open help card');
  const press = (label) => page.evaluate(([sl, label]) => [...document.querySelectorAll(sl + ' .gcm .staff-card button')].find((b) => b.textContent === label && !b.disabled).click(), [sl, label]);
  await press('Not now');
  await seen(/nothing was sent/);
  assert.doesNotMatch(await page.textContent(sl + ' .log'), /passed your refund request/);
  await say('I want a refund');
  await say('HP-20391, $18.50, the planner came with a bent cover');
  await page.waitForFunction((sl) => [...document.querySelectorAll(sl + ' .gcm .staff-card button')].some((b) => b.textContent === 'Ask for help' && !b.disabled), sl, { timeout: 30000 });
  await press('Ask for help');
  await seen(/passed your refund request for HP-20391, \$18\.50, to the shop's team/);
  await page.close();
});

// The FAQ's ask box matches each question by its own words: KEY in motion.js lines up with the answers.
test('The FAQ ask box opens the matching answer, on the right', { timeout: 60000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  for (const [q, want] of [['how does it check I really asked for it?', /How does it know I actually asked/], ['does a repeating job ask every week?', /Do repeating jobs ask every time/], ['can it spend money?', /Can it spend money/], ['do I need to code?', /know how to code/], ['can I invite a friend?', /share a chat with someone else/], ['can my team step in?', /Can my team step into/],
    ['how do customers pay?', /How do customers pay/], ['can I get a discount?', /How do customers pay/], ['how do refunds work?', /How do refunds work/], ['can they get their money back?', /How do refunds work/], ['is mcp safe?', /through MCP/], ['is my data safe?', /Who can see my customers/], ['will it spend my money?', /Can it spend money/], ['does it connect to shopify?', /Which software/]]) {
    await page.evaluate((q) => { const f = document.querySelector('#fq-ask'); f.querySelector('input').value = q; f.requestSubmit(); }, q);
    await page.waitForTimeout(700);
    const open = await page.$$eval('#faq .fq-ans article:not([hidden]) h3', (s) => s.map((x) => x.textContent));
    assert.ok(open.some((t) => want.test(t)), `${q} -> ${open}`);
  }
  await page.close();
});
