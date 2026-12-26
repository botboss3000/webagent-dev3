// The landing page moves one whole view for each press of Down or Up, and on a computer every
// section below the demos fills the screen exactly, with nothing left to scroll after Pricing.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml' };
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  try {
    const file = path.resolve(WEB, '..', '.' + ({ '/': '/web/landing/landing.html', '/app': '/web/index.html' }[pathname] || pathname));
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const VIEWS = ['street',
  ...['Musician', 'Restaurant', 'Vet clinic', 'Apartments', 'Local shop', 'Hair salon', 'Admin'].flatMap((name) => [name, `${name}, minimized`]),
  'More demos', 'safety', 'guard', 'setup', 'faq', 'pricing'];

async function open(width, height, context) {
  const page = context ? await context.newPage() : await browser.newPage({ viewport: { width, height } });
  page.failed = [];
  page.on('pageerror', (error) => page.failed.push(String(error)));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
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
  for (const [key, view] of [['ArrowDown', 'setup'], ['ArrowUp', 'safety'], ['ArrowDown', 'setup'], ['ArrowUp', 'safety']]) {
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
  assert.deepEqual(asked.filter((path) => path.startsWith('/api/')), [], 'the app does not run');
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
  const slider = page.locator('#conv');
  await slider.focus();
  const before = await page.evaluate(() => [scrollY, +document.querySelector('#conv').value]);
  await page.keyboard.press('ArrowUp');
  const after = await page.evaluate(() => [scrollY, +document.querySelector('#conv').value]);
  assert.deepEqual(after, [before[0], before[1] + 1]);
  await page.locator('#fq-ask input').fill('is it safe');
  const at = await page.evaluate(() => scrollY);
  await page.keyboard.press('ArrowDown');
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => scrollY), at);
  await page.close();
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

for (const [width, height] of [[1440, 900], [390, 844]]) {
  test(`The hair salon's chat moves between floating, side panel and a box in the page at ${width}x${height}`, { timeout: 60000 }, async () => {
    const page = await open(width, height);
    for (let i = 0; i < 40 && !(await page.evaluate(() => window.viewNow() === 'Hair salon')); i++) { await page.keyboard.press('ArrowDown'); await page.waitForTimeout(900); }
    // A click during the last bit of scrolling would stop the page just short of the demo.
    await page.waitForFunction(() => { const same = window.lastY === scrollY; window.lastY = scrollY; window.stillFor = same ? (window.stillFor || 0) + 1 : 0; return window.stillFor > 5; }, null, { polling: 60 });
    const pick = async (name) => {
      await page.locator('.s-salon .plc').getByRole('button', { name }).click();
      await page.waitForTimeout(700);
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
    await page.keyboard.press('ArrowUp');
    await page.waitForFunction(() => window.viewNow() === 'Hair salon', null, { timeout: 8000 }).catch(async () => assert.equal(await page.evaluate(() => window.viewNow()), 'Hair salon'));
    await page.waitForTimeout(900);
    const floating = await pick('Floating');
    assert.ok(floating.right > 5 && floating.bottom > 5 && floating.top > 5);
    await page.locator('.s-salon .mini').click();
    await page.waitForFunction(() => window.viewNow() === 'Hair salon, minimized');
    assert.deepEqual(page.failed, []);
    await page.close();
  });
}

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

// The guard section and the demos show the app's own approval card: built by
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
    // The page fetches the app's files ahead in the background (app-ahead.js); anything else is a send.
    if (request.method() !== 'GET' || !/^\/(web\/.*|app)?$/.test(where)) sent.push(request.method() + ' ' + where);
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForTimeout(600);
  assert.ok(!asked.includes('/web/landing/guard-cards.js') && !asked.includes('/web/landing/guard-cards.css'), 'not loaded with the page');
  await page.evaluate(() => scrollTo(0, document.querySelector('#guard').offsetTop));
  await page.waitForSelector('#gd-b .gc .chat-action');
  for (const file of ['/web/landing/guard-cards.js', '/web/chat/core/approval-card.js', '/web/landing/guard-cards.css', '/web/chat/panels/panels.css']) assert.ok(asked.includes(file), `${file} is loaded when the card shows`);
  assert.equal(await page.textContent('#gd-b .chat-action-heading strong'), 'Did you ask for this?');
  assert.ok(await page.isVisible('#gd-b .chat-action-example'), 'the training choice shows in the guard section');
  // Approve: the card shows the answer and nothing goes out.
  const before = sent.length;
  await page.click('#gd-b .chat-action-approve');
  await page.waitForTimeout(800);
  assert.deepEqual(sent.slice(before), [], 'pressing Approve makes no request');
  assert.match(await page.textContent('#gd-b .gc-said'), /^Approved\. /);
  assert.ok(await page.isDisabled('#gd-b .chat-action-deny'), 'an answered card takes no second answer');
  await page.click('#gd-t2');
  await page.waitForSelector('#gd-b .chat-action-deny:not([disabled])');
  await page.click('#gd-b .chat-action-deny');
  await page.waitForTimeout(500);
  assert.deepEqual(sent, [], 'pressing Deny makes no request, and nothing was ever sent');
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

// Asking for the same approval again replaces the unanswered card, so one refund cannot be approved twice.
test('A demo shows one open card per approval, and an answered refund is not offered again', { timeout: 60000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const say = (text) => page.evaluate((text) => { const s = document.querySelector('.slide[data-name="Local shop"]'); const f = s.querySelector('.comp'); f.querySelector('input').value = text; f.requestSubmit(); }, text);
  await page.evaluate(() => document.querySelector('.slide[data-name="Local shop"] .seg button[data-role="staff"]').click());
  await say('Show the waiting refund');
  await say('approve');
  // Both replies have played (each says why it waits) before the card is answered.
  await page.waitForFunction(() => (document.querySelector('.slide[data-name="Local shop"] .log').textContent.match(/so it waits for your yes/g) || []).length === 2 && document.querySelector('.slide[data-name="Local shop"] .gcm .chat-action'), null, { timeout: 30000 });
  assert.equal(await page.locator('.slide[data-name="Local shop"] .gcm').count(), 1, 'one card');
  await page.evaluate(() => document.querySelector('.slide[data-name="Local shop"] .gcm .chat-action-approve').click());
  await page.waitForFunction(() => /Approved\. The customer gets an email/.test(document.querySelector('.slide[data-name="Local shop"] .log').textContent), null, { timeout: 30000 });
  await say('approve');
  await page.waitForFunction(() => /Nothing is waiting right now\./.test(document.querySelector('.slide[data-name="Local shop"] .log').textContent), null, { timeout: 30000 });
  assert.equal(await page.locator('.slide[data-name="Local shop"] .gcm').count(), 1, 'no new card once it is answered');
  assert.match(await page.textContent('.slide[data-name="Local shop"] .log'), /Nothing is waiting right now\./);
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
  const sl = '.slide[data-name="Local shop"]';
  await page.evaluate((sl) => document.querySelector(sl + ' .seg button[data-role="staff"]').click(), sl);
  const say = (text) => page.evaluate(([sl, text]) => { const f = document.querySelector(sl + ' .comp'); f.querySelector('input').value = text; f.requestSubmit(); }, [sl, text]);
  await say('Show the waiting refund');
  await page.waitForSelector(sl + ' .gcm .chat-action-approve', { state: 'attached', timeout: 15000 });
  await say('approve');
  await page.evaluate((sl) => document.querySelector(sl + ' .gcm .chat-action-approve').click(), sl);
  await page.waitForFunction((sl) => /Nothing is waiting right now\./.test(document.querySelector(sl + ' .log').textContent), sl, { timeout: 30000 });
  await page.waitForTimeout(1500);
  assert.equal(await page.locator(sl + ' .gcm').count(), 1, 'only the answered card');
  await page.close();
});

// The FAQ's ask box matches each question by its own words: KEY in motion.js lines up with the answers.
test('The FAQ ask box opens the matching answer, including the two new ones', { timeout: 60000 }, async () => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  for (const [q, want] of [['how does it check I really asked for it?', /How does it know I actually asked/], ['does a repeating job ask every week?', /Do repeating jobs ask every time/], ['can it spend money?', /Can it spend money/], ['do I need to code?', /know how to code/]]) {
    await page.evaluate((q) => { const f = document.querySelector('#fq-ask'); f.querySelector('input').value = q; f.requestSubmit(); }, q);
    await page.waitForTimeout(700);
    const open = await page.$$eval('.qa details[open] summary', (s) => s.map((x) => x.textContent));
    assert.ok(open.some((t) => want.test(t)), `${q} -> ${open}`);
  }
  await page.close();
});
