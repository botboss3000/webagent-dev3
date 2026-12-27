// The landing page moves one whole view for each press of Down or Up, and on a computer every
// section below the demos fills the screen exactly, with nothing left to scroll after Pricing. Pricing shows the
// app's own plan cards.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml' };
// What the server answers: the shipped Free and Plus.
const policy = JSON.parse(await readFile(path.join(WEB, '../config/access/policy.json')));
const PLANS = JSON.stringify({ plans: ['free', 'plus'].map((id) => ({ id, name: policy.tier_names[id], limits: { ...policy.tiers[id].owner_limits,
  daily_turns: policy.tiers[id].daily_turns ?? null, agents: policy.storage.tiers[id].max_published_agents, storage_mb: policy.storage.tiers[id].user_storage_mb } })) });
let plansDown = false;
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  if (pathname === '/api/v3/plans' && !plansDown) { response.writeHead(200, { 'content-type': 'application/json' }); response.end(PLANS); return; }
  try {
    const file = path.resolve(WEB, '..', '.' + ({ '/': '/web/landing/landing.html', '/app': '/web/index.html' }[pathname] || pathname));
    if (!file.startsWith(WEB + path.sep) && !file.startsWith(path.resolve(WEB, '../config/web') + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const VIEWS = ['street',
  ...['Musician', 'Restaurant', 'Vet clinic', 'Tutoring', 'Local shop', 'Hair salon', 'Admin'].flatMap((name) => [name, `${name}, minimized`]),
  'More demos', 'safety', 'setup', 'faq', 'pricing'];

async function open(width, height, context) {
  const page = context ? await context.newPage() : await browser.newPage({ viewport: { width, height } });
  page.failed = [];
  page.on('pageerror', (error) => page.failed.push(String(error)));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForSelector('#plans .plan-card, #plans a');
  // Names what fills the screen; two names joined by + mean that two views show at once.
  await page.evaluate(() => {
    window.viewNow = () => {
      const header = document.querySelector('.nav').offsetHeight;
      const names = [...document.querySelectorAll('body > section')].filter((section) => {
        const box = section.getBoundingClientRect();
        return box.bottom > header + 2 && box.top < innerHeight - 2;
      }).map((section) => section.id || 'street');
      if (names.join() !== 'demos') return names.join('+');
      return [...document.querySelectorAll('.slide:not(.xtra):not(.gone)')]
        .filter((slide) => !slide.inert)
        .map((slide) => slide.dataset.name + (slide.querySelector('.sl.min') ? ', minimized' : '')).join('+');
    };
  });
  return page;
}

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
  await walk(page, 'ArrowUp', VIEWS.slice(-9, -1).reverse());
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
  for (const [key, view] of [['ArrowDown', 'faq'], ['ArrowUp', 'safety'], ['ArrowDown', 'faq'], ['ArrowUp', 'safety']]) {
    await page.keyboard.press(key);
    await page.waitForFunction(() => document.getAnimations().some((animation) => animation.effect?.target?.matches?.('body > section') && animation.currentTime > 200));
    await page.keyboard.press(key);
    await rest(view);
  }
  assert.deepEqual(page.failed, []);
  await page.close();
});

test('A demo stands square on with its chat open and with it minimized', { timeout: 60000 }, async () => {
  const page = await open(1440, 900);
  for (const view of VIEWS.slice(1, 5)) {
    await walk(page, 'ArrowDown', [view]);
    // The wheel eases into place for a moment after the page has stopped.
    await page.waitForTimeout(900);
    const turn = await page.evaluate(() => [...document.querySelectorAll('.slide')].find((slide) => !slide.inert).style.transform);
    assert.match(turn, /^translate3d\(0px, 0px, 0px\) rotate\(0deg\)/, `${view} is not turned`);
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
  const people = (id) => policy.tiers[id].owner_limits.agent_users + ' people';
  assert.deepEqual(cards, [{ name: 'Free', mark: '', people: people('free'), goes: '/app' }, { name: 'Plus', mark: '', people: people('plus'), goes: '/app' }, { name: 'Pro', mark: 'Proposed', people: '5,000 people', goes: '/app' }]);
  assert.equal(await page.locator('.price h2').textContent(), JSON.parse(await readFile(path.join(WEB, '../config/web/plans.json'))).title, 'one title for both pages');
  assert.equal(await page.locator('.silk-lines-canvas').count(), 4, 'each lower section has its silk lines');
  assert.deepEqual(page.failed, []);
  await page.close();
  // Without the plans the page still works and says where they are.
  plansDown = true;
  try {
    const without = await open(1440, 900);
    await without.waitForSelector('#plans a[href="/app"]');
    assert.deepEqual(without.failed, []);
    await without.close();
  } finally { plansDown = false; }
});

for (const [width, height] of [[1366, 768], [1920, 1080], [2560, 1440]]) {
  test(`Each section fills a ${width}x${height} screen exactly`, { timeout: 30000 }, async () => {
    const page = await open(width, height);
    for (const id of ['safety', 'setup', 'faq', 'pricing']) {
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
