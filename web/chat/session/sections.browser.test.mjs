// The session shelf's section mode (the default): Main Chats above six fixed status sections,
// the saved open sections, sticky headers, hover mark squares, the mode switch to list mode,
// and the section-mode touch swipe with its overswipe. Runs the real shelf module against a
// static server at desktop and phone width in both themes.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/session/shelf.css"><link rel="stylesheet" href="/web/components/scrollbars/scrollbars.css"><script src="/web/components/scrollbars/scrollbars.js"></script><button id="trigger" type="button">Sessions</button>');
      return;
    }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch {
    res.statusCode = 404;
    res.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const [touch, light] of [[false, false], [true, true]]) {
    const context = await browser.newContext({ hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 } });
    const page = await context.newPage();
    await page.addInitScript(() => document.addEventListener('DOMContentLoaded', () => { document.documentElement.dataset.pointer = matchMedia('(pointer: coarse)').matches ? 'coarse' : 'fine'; }));
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => { errors.push(error.message); console.error('pageerror: ' + error.message); });
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async (light) => {
      document.body.classList.toggle('light-mode', light);
      localStorage.removeItem('v3:sessions-mode');
      localStorage.removeItem('v3:sessions-open-sections');
      const { openShelf } = await import('/web/chat/session/shelf.js');
      const { answerGroups } = await import('/web/chat/session/shelf-listing.fixture.js');
      window.calls = [];
      window.rows = [
        { id: 'main1', title: 'Main Chat', main_chat: true, agent_id: 'shared_default', status: 'active', last_active_at: 50, metadata_revision: 1 },
        { id: 'main2', title: 'Other Main Chat', main_chat: true, agent_id: 'shared_default', status: 'active', last_active_at: 60, metadata_revision: 1 },
        { id: 'err', title: 'Errored', agent_id: 'shared_default', status: 'active', flag: 'error', flag_set_at: 900, last_active_at: 40, metadata_revision: 1 },
        { id: 'open', title: 'Open chat', agent_id: 'shared_default', status: 'active', last_active_at: 30, metadata_revision: 3 },
        { id: 'shared', title: 'Shared chat', agent_id: 'shared_default', status: 'active', shared: true, last_active_at: 28, metadata_revision: 1 },
        { id: 'work', title: 'Working chat', agent_id: 'shared_default', status: 'active', run_status: 'running', run_started_at: 950, last_active_at: 25, metadata_revision: 1 },
        { id: 'wait', title: 'Waiting chat', agent_id: 'shared_default', status: 'active', flag: 'waiting', flag_set_at: 900, last_active_at: 20, metadata_revision: 1 },
        { id: 'set', title: 'Settled chat', agent_id: 'shared_default', status: 'active', settled: true, last_active_at: 10, metadata_revision: 2 },
        { id: 'arch', title: 'Archived chat', agent_id: 'shared_default', status: 'archived', last_active_at: 5, metadata_revision: 4 },
      ];
      window.request = async (url, method = 'GET', body) => {
        calls.push({ url, method, body });
        if (url.startsWith('/sessions?')) {
          return answerGroups(window.rows, url);
        }
        if (url === '/sessions') return { id: 'new', agent_id: body.agent_id, title: 'New chat' };
        const match = url.match(/^\/sessions\/([^/]+)(?:\/(archive|unarchive))?$/);
        if (match) {
          const row = window.rows.find((item) => item.id === match[1]);
          if (!row) { const error = new Error('Session not found'); error.status = 404; throw error; }
          if (method === 'PATCH') {
            const fields = Object.keys(body || {}).filter((key) => !['client_request_id', 'expected_revision'].includes(key) && body[key] != null);
            if (row.status === 'archived' && !(fields.length === 1 && fields[0] === 'settled')) {
              const error = new Error('Session is archived'); error.status = 409; throw error;
            }
            const changes = { ...body };
            delete changes.client_request_id;
            delete changes.expected_revision;
            Object.assign(row, changes);
          }
          if (match[2] === 'archive') row.status = 'archived';
          if (match[2] === 'unarchive') row.status = 'active';
          row.metadata_revision += 1;
          return { session: { ...row } };
        }
        throw Error('Unexpected route ' + url);
      };
      window.agents = async () => ({ agents: [
        { id: 'shared_default', name: 'WebAgent', avatar_color: '#1D4ED8' },
        { id: 'agent-b', name: 'Beta', avatar_color: '#15803D' },
      ] });
      window.openIt = () => openShelf({
        agentId: 'shared_default',
        current: 'open',
        trigger: document.getElementById('trigger'),
        request: window.request,
        agents: window.agents,
        agentMeta: { name: 'WebAgent', avatar_color: '#1D4ED8' },
        startAgent: async () => {},
        select: () => {},
      });
      window.openIt();
    }, light);
    const headKeys = () => page.locator('.chat-shelf-section-head').evaluateAll((heads) => heads.map((head) => head.dataset.section));
    const head = (key) => page.locator(`.chat-shelf-section-head[data-section="${key}"]`);
    const frame = (id) => page.locator(`.chat-shelf-swipe[data-id="${id}"]`);
    const row = (id) => page.locator(`.chat-shelf-row[data-id="${id}"]`);
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-section-head').length === 6);
    // Section mode is the default. It first reads what it draws, then the closed groups' first rows.
    const reads = () => page.evaluate(() => window.calls.filter((call) => call.url.startsWith('/sessions?')).map((call) => {
      const query = new URLSearchParams(call.url.split('?')[1]);
      return query.get('groups') + ' ' + query.get('limit');
    }));
    await page.waitForFunction(() => window.calls.filter((call) => call.url.startsWith('/sessions?')).length === 2);
    assert.deepEqual(await reads(), ['main,needs_input,open 30', 'working,waiting,settled,archived,list 30']);
    assert.deepEqual(await headKeys(), ['needs_input', 'open', 'working', 'waiting', 'settled', 'archived']);
    const counts = await page.locator('.chat-shelf-section-count').evaluateAll((counts) => counts.map((count) => count.textContent));
    assert.deepEqual(counts, ['1', '2', '1', '1', '1', '1']);
    assert.equal(await head('needs_input').getAttribute('aria-label'), 'Needs input, 1 session');
    assert.equal(await head('open').getAttribute('aria-label'), 'Open, 2 sessions');
    // Main Chats lead the list, active only, newest first, with no header and no marks.
    const mainOrder = await page.evaluate(() => [...document.querySelectorAll('.chat-shelf-swipe')].map((wrap) => wrap.dataset.id));
    assert.deepEqual(mainOrder.slice(0, 2), ['main2', 'main1'], 'Main Chats sit above every section, newest first');
    assert.equal(await frame('main1').evaluate((wrap) => !!wrap.closest('.chat-shelf-section-rows')), false);
    assert.equal(await frame('main1').locator('.chat-shelf-marks').count(), 0, 'a Main Chat has no mark squares');
    assert.equal(await frame('shared').locator('.chat-shelf-marks').count(), 0, 'a chat somebody else shared has no marks');
    // Needs input and Open start open; the other sections stay closed.
    assert.deepEqual(await page.locator('.chat-shelf-row').evaluateAll((rows) => rows.map((r) => r.dataset.id)), ['main2', 'main1', 'err', 'open', 'shared']);
    assert.equal(await head('needs_input').getAttribute('aria-expanded'), 'true');
    assert.equal(await head('open').getAttribute('aria-expanded'), 'true');
    for (const key of ['working', 'waiting', 'settled', 'archived']) assert.equal(await head(key).getAttribute('aria-expanded'), 'false', key);
    assert.equal(await page.locator('.chat-shelf-swipe[data-id="work"]').count(), 0, 'a closed section hides its rows');
    // Every header stays on screen; the closed sections rest at the bottom.
    const stick = await page.evaluate(() => {
      const info = (key) => {
        const el = document.querySelector(`.chat-shelf-section-head[data-section="${key}"]`);
        return { first: el.classList.contains('is-bottom-first'), position: getComputedStyle(el).position };
      };
      const list = document.querySelector('.chat-shelf-list').getBoundingClientRect();
      const archived = document.querySelector('.chat-shelf-section-head[data-section="archived"]').getBoundingClientRect();
      const openRows = document.querySelector('.chat-shelf-section-rows[data-section="open"]').getBoundingClientRect();
      return { needs: info('needs_input'), open: info('open'), working: info('working'), archived: info('archived'), listBottom: list.bottom, archivedBottom: archived.bottom, archivedTop: archived.top, openRowsBottom: openRows.bottom };
    });
    for (const key of ['needs', 'open', 'working', 'archived']) assert.equal(stick[key].position, 'sticky', key);
    assert.deepEqual([stick.working.first, stick.archived.first], [true, false]);
    assert.ok(Math.abs(stick.archivedBottom - stick.listBottom) <= 1, 'the closed sections hug the bottom ' + JSON.stringify(stick));
    assert.ok(stick.archivedTop > stick.openRowsBottom, 'the bottom group sits below the open rows');
    // The mode button carries the section icon and switches to list mode.
    const modeButton = page.locator('.chat-shelf-mode');
    assert.equal(await modeButton.getAttribute('aria-pressed'), 'true');
    assert.equal(await modeButton.getAttribute('title'), 'Section view — switch to list view');
    // Opening a closed section reveals its rows and is remembered.
    await head('settled').click();
    await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="set"]'));
    assert.equal(await head('settled').getAttribute('aria-expanded'), 'true');
    assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem('v3:sessions-open-sections'))), ['needs_input', 'open', 'settled']);
    assert.equal(await frame('set').locator('.sess-mark.is-settle.is-active').count(), 1, 'a settled row shows its active settle mark');
    assert.equal(await frame('set').locator('.sess-mark.is-settle').getAttribute('aria-label'), 'Un-settle session');
    assert.equal(await frame('set').locator('.sess-mark.is-archive').getAttribute('aria-label'), 'Archive session');
    if (!touch) {
      // On a pointer device the mark squares appear over the row on hover.
      const marks = frame('open').locator('.chat-shelf-marks');
      assert.equal(await marks.evaluate((el) => getComputedStyle(el).opacity), '0', 'marks wait for hover');
      await row('open').hover();
      await page.waitForFunction(() => getComputedStyle(document.querySelector('.chat-shelf-swipe[data-id="open"] .chat-shelf-marks')).opacity === '1');
      assert.equal(await frame('open').locator('.sess-mark').count(), 2);
      // The archive square asks twice: the first press only arms "Archive?".
      const archiveMark = frame('open').locator('.sess-mark.is-archive');
      await archiveMark.click();
      assert.equal(await archiveMark.evaluate((el) => el.classList.contains('is-armed')), true);
      assert.equal(await archiveMark.getAttribute('title'), 'Archive?');
      assert.equal(await archiveMark.getAttribute('aria-label'), 'Confirm archive session');
      assert.equal((await page.evaluate(() => window.calls)).some((call) => call.url === '/sessions/open/archive'), false, 'one press does not archive');
      await page.evaluate(() => { document.querySelector('.chat-shelf-swipe[data-id="open"] .sess-mark.is-archive').click(); });
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/open/archive' && call.method === 'POST'));
      await page.waitForFunction(() => !document.querySelector('.chat-shelf-swipe[data-id="open"]'));
      // The archived row moved into Archived; opening that section shows its un-archive mark.
      await head('archived').click();
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]'));
      assert.equal(await head('archived').locator('.chat-shelf-section-count').innerText(), '2');
      assert.equal(await frame('open').locator('.sess-mark.is-archive.is-active').getAttribute('aria-label'), 'Un-archive session');
      await row('open').hover();
      await frame('open').locator('.sess-mark.is-archive').click();
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/open/unarchive' && call.method === 'POST'));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]') && !document.querySelector('.chat-shelf-swipe[data-id="open"]').closest('[data-section="archived"]'));
      assert.equal(await head('archived').locator('.chat-shelf-section-count').innerText(), '1');
      // Settling moves the row into Settled and un-settling moves it back to Open.
      await row('open').hover();
      await frame('open').locator('.sess-mark.is-settle').click();
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/open' && call.body.settled === true));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]')?.closest('[data-section="settled"]'));
      assert.equal(await head('settled').locator('.chat-shelf-section-count').innerText(), '2');
      assert.equal(await head('open').locator('.chat-shelf-section-count').innerText(), '1');
      assert.equal(await frame('open').locator('.sess-mark.is-settle.is-active').count(), 1, 'the settled row shows the red slash');
      await row('open').hover();
      await frame('open').locator('.sess-mark.is-settle').click();
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/open' && call.body.settled === false));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]')?.closest('[data-section="open"]'));
      assert.equal(await head('open').locator('.chat-shelf-section-count').innerText(), '2');
      // Settling an archived row keeps it in Archived; un-archiving returns it to Settled.
      await row('arch').hover();
      await frame('arch').locator('.sess-mark.is-settle').click();
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/arch' && call.body?.settled === true));
      assert.equal(await frame('arch').evaluate((el) => !!el.closest('[data-section="archived"]')), true, 'an archived row stays in Archived when settled');
      assert.equal(await frame('arch').locator('.sess-mark.is-settle.is-active').count(), 1, 'the archived row shows its active settle mark');
      assert.equal(await head('archived').locator('.chat-shelf-section-count').innerText(), '1');
      assert.equal(await head('settled').locator('.chat-shelf-section-count').innerText(), '1');
      await row('arch').hover();
      await frame('arch').locator('.sess-mark.is-archive').click();
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/arch/unarchive' && call.method === 'POST'));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]')?.closest('[data-section="settled"]'));
      assert.equal(await head('archived').count(), 0, 'an empty Archived section hides');
      assert.equal(await head('settled').locator('.chat-shelf-section-count').innerText(), '2');
      // Put the archived row back for the rest of the flow: un-settle it, then archive it again.
      await row('arch').hover();
      await frame('arch').locator('.sess-mark.is-settle').click();
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/arch' && call.body?.settled === false));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]')?.closest('[data-section="open"]'));
      await row('arch').hover();
      await frame('arch').locator('.sess-mark.is-archive').click();
      assert.equal(await frame('arch').locator('.sess-mark.is-archive').evaluate((el) => el.classList.contains('is-armed')), true);
      await page.evaluate(() => { document.querySelector('.chat-shelf-swipe[data-id="arch"] .sess-mark.is-archive').click(); });
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/arch/archive' && call.method === 'POST'));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]')?.closest('[data-section="archived"]'));
      assert.equal(await head('archived').locator('.chat-shelf-section-count').innerText(), '1');
      assert.equal(await head('settled').locator('.chat-shelf-section-count').innerText(), '1');
      assert.equal(await head('open').locator('.chat-shelf-section-count').innerText(), '2');
    } else {
      // Touch: a section-mode swipe shows Settle, Archive and Rename, settle nearest the row.
      const swipeLeft = (id, points, endAt = points[points.length - 1]) => page.evaluate(({ id, points, endAt }) => {
        const wrap = document.querySelector(`.chat-shelf-swipe[data-id="${id}"]`);
        const box = wrap.getBoundingClientRect();
        const y = box.top + box.height / 2;
        const at = (type, x) => wrap.querySelector('.chat-shelf-row').dispatchEvent(new PointerEvent(type, { pointerType: 'touch', pointerId: 9, clientX: x, clientY: y, bubbles: true }));
        at('pointerdown', box.right - 20);
        for (const dx of points) at('pointermove', box.right - 20 - dx);
        at('pointerup', box.right - 20 - endAt);
      }, { id, points, endAt });
      await swipeLeft('main1', [40, 80]);
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="main1"]').dataset.swipeRow === 'open');
      assert.deepEqual(await frame('main1').locator('.btn .btn-label').allInnerTexts(), ['Rename'], 'a Main Chat only swipes to Rename');
      // A plain swipe on an open row shows the three buttons and keeps its buttons closed on release.
      await page.waitForTimeout(450);
      await row('open').click();
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="main1"]').dataset.swipeRow === 'closed');
      await swipeLeft('open', [60, 120, 180, 216], 216);
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="open"]').dataset.swipeRow === 'open');
      assert.deepEqual(await frame('open').locator('.btn .btn-label').allInnerTexts(), ['Settle', 'Archive', 'Rename']);
      // A second row swiped left opens beside the first, and archiving one keeps the other open.
      await head('waiting').click();
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="wait"]'));
      await page.waitForTimeout(450);
      await swipeLeft('wait', [60, 120, 180, 216], 216);
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="wait"]').dataset.swipeRow === 'open');
      assert.equal(await frame('open').evaluate((el) => el.dataset.swipeRow), 'open', 'the earlier swiped row stays open');
      assert.equal(await frame('wait').evaluate((el) => el.dataset.swipeRow), 'open');
      assert.equal(await frame('open').locator('.btn.is-archive').evaluate((el) => el.tabIndex), 0);
      // Archive still asks for a second tap in the swipe strip.
      const swipeArchive = frame('open').locator('.btn.is-archive');
      await swipeArchive.click();
      assert.equal(await swipeArchive.locator('.btn-label').innerText(), 'Archive?');
      assert.equal((await page.evaluate(() => window.calls)).some((call) => call.url === '/sessions/open/archive'), false);
      await swipeArchive.click();
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/open/archive' && call.method === 'POST'));
      await page.waitForFunction(() => !document.querySelector('.chat-shelf-swipe[data-id="open"]'));
      assert.equal(await frame('wait').evaluate((el) => el.dataset.swipeRow), 'open', 'the other open row stays open after the redraw');
      assert.equal(await frame('wait').locator('.btn.is-archive').evaluate((el) => el.tabIndex), 0);
      await page.waitForTimeout(450);
      await row('wait').click();
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="wait"]').dataset.swipeRow === 'closed');
      // Overswipe past the open width arms the first button and releasing acts on it.
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="wait"]'));
      const arm = await page.evaluate(async () => {
        const wrap = document.querySelector('.chat-shelf-swipe[data-id="wait"]');
        const box = wrap.getBoundingClientRect();
        const y = box.top + box.height / 2;
        const at = (type, dx) => wrap.querySelector('.chat-shelf-row').dispatchEvent(new PointerEvent(type, { pointerType: 'touch', pointerId: 11, clientX: box.right - 20 - dx, clientY: y, bubbles: true }));
        at('pointerdown', 0);
        for (const dx of [80, 160, 216, 240]) at('pointermove', dx);
        await new Promise((resolve) => setTimeout(resolve, 250));
        const armed = wrap.classList.contains('is-overswipe-armed');
        const grow = getComputedStyle(wrap.querySelector('.chat-shelf-swipe-btn')).flexGrow;
        const fade = getComputedStyle(wrap.querySelectorAll('.chat-shelf-swipe-btn')[1]).opacity;
        const over = wrap.style.getPropertyValue('--overswipe');
        at('pointermove', 216);
        const disarmed = wrap.classList.contains('is-overswipe-armed');
        at('pointermove', 240);
        at('pointerup', 240);
        return { armed, grow, fade, over, disarmed };
      });
      assert.equal(arm.armed, true, 'dragging past the open width by 24px arms the first button');
      assert.equal(arm.disarmed, false, 'dragging back cancels the arm');
      assert.equal(arm.over, '1.000');
      assert.ok(Number(arm.grow) > 2, 'the first button grows ' + arm.grow);
      assert.ok(Number(arm.fade) < 0.1, 'the other buttons fade ' + arm.fade);
      await page.waitForFunction(() => window.calls.some((call) => call.method === 'PATCH' && call.url === '/sessions/wait' && call.body.settled === true));
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="wait"]')?.closest('[data-section="settled"]'));
      assert.equal(await head('settled').locator('.chat-shelf-section-count').innerText(), '2');
      // Dragging past the arm point and back right cancels without acting.
      await head('archived').click();
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]'));
      const before = (await page.evaluate(() => window.calls)).length;
      await swipeLeft('arch', [80, 144, 176, 100], 100);
      await page.waitForTimeout(200);
      assert.equal((await page.evaluate(() => window.calls)).length, before, 'a cancelled overswipe sends nothing');
      // Un-archive in the swipe strip acts on one press and carries the active slash; archived rows have no Rename.
      await swipeLeft('arch', [40, 80, 120, 144], 144);
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="arch"]').dataset.swipeRow === 'open');
      assert.deepEqual(await frame('arch').locator('.btn .btn-label').allInnerTexts(), ['Settle', 'Un-archive']);
      assert.equal(await frame('arch').locator('.btn.is-archive.is-active').count(), 1);
      await frame('arch').locator('.btn.is-archive').click();
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/arch/unarchive' && call.method === 'POST'));
    }
    // The touch flow settled Waiting's only row, so that section is now empty and hidden.
    const expectedHeads = touch ? 5 : 6;
    if (touch) assert.equal(await head('waiting').count(), 0, 'a section with no rows is hidden');
    else assert.equal(await head('waiting').count(), 1);
    // Closing and reopening remembers the open sections; toggling one off is saved too.
    await head('needs_input').click();
    await page.waitForFunction(() => !document.querySelector('.chat-shelf-swipe[data-id="err"]'));
    assert.equal(await head('needs_input').getAttribute('aria-expanded'), 'false');
    const savedOpen = await page.evaluate(() => JSON.parse(localStorage.getItem('v3:sessions-open-sections')));
    assert.equal(savedOpen.includes('needs_input'), false, 'closing Needs input is saved');
    assert.equal(savedOpen.includes('open'), true);
    assert.equal(savedOpen.includes('settled'), true);
    await page.evaluate(() => document.querySelector('.chat-shelf-backdrop').click());
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(() => window.openIt());
    await page.waitForFunction((count) => document.querySelectorAll('.chat-shelf-section-head').length === count, expectedHeads);
    assert.equal(await head('needs_input').getAttribute('aria-expanded'), 'false', 'a closed section stays closed after reopening');
    assert.equal(await head('open').getAttribute('aria-expanded'), 'true');
    assert.equal(await page.locator('.chat-shelf-swipe[data-id="err"]').count(), 0);
    // Switching to list mode saves the preference and draws the rows already read, without a request.
    await page.waitForFunction(() => document.querySelector('.chat-shelf-section-count') && window.calls.length);
    await page.waitForTimeout(100);
    await page.evaluate(() => { window.calls = []; });
    await modeButton.click();
    // Its only heading is Settled, closed, below the active sessions.
    assert.deepEqual(await headKeys(), ['settled']);
    assert.equal(await head('settled').getAttribute('aria-expanded'), 'false');
    assert.equal(await page.locator('.chat-shelf-row[data-id="set"]').count(), 0);
    assert.ok(await page.locator('.chat-shelf-row').count() > 0);
    await head('settled').click();
    await page.waitForFunction(() => document.querySelector('.chat-shelf-section-rows .chat-shelf-row[data-id="set"]'));
    await head('settled').click();
    assert.equal(await page.evaluate(() => localStorage.getItem('v3:sessions-mode')), 'list');
    assert.equal(await modeButton.getAttribute('aria-pressed'), 'false');
    assert.equal(await modeButton.getAttribute('title'), 'List view — switch to section view');
    assert.equal(await page.locator(`.chat-shelf-row[data-id="${touch ? 'open' : 'arch'}"]`).count(), 0, 'list mode lists active sessions only');
    assert.deepEqual(await reads(), [], 'the other view needs no request');
    // Switching back restores section mode.
    await modeButton.click();
    await page.waitForFunction((count) => document.querySelectorAll('.chat-shelf-section-head').length === count, expectedHeads);
    assert.equal(await page.evaluate(() => localStorage.getItem('v3:sessions-mode')), 'section');
    // The agent filter narrows before sectioning; no rows for an agent shows the empty state.
    await page.locator('.chat-shelf-filter').click();
    await page.waitForSelector('.chat-shelf-agents .chat-shelf-agent');
    await page.locator('.chat-shelf-agents .chat-shelf-agent', { hasText: 'Beta' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent === 'No sessions for this agent yet.');
    assert.equal(await page.locator('.chat-shelf-section-head').count(), 0, 'empty sections are hidden and the empty state shows');
    // An agent with one open session shows only its non-empty section and that row.
    await page.evaluate(() => { window.rows.push({ id: 'beta', title: 'Beta chat', agent_id: 'agent-b', status: 'active', last_active_at: 70, metadata_revision: 1 }); });
    await page.locator('.chat-shelf-filter').click();
    await page.waitForSelector('.chat-shelf-agents .chat-shelf-agent');
    await page.locator('.chat-shelf-agents .chat-shelf-agent', { hasText: 'Starred agents' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction((count) => document.querySelectorAll('.chat-shelf-section-head').length === count, expectedHeads);
    await page.locator('.chat-shelf-filter').click();
    await page.waitForSelector('.chat-shelf-agents .chat-shelf-agent');
    await page.locator('.chat-shelf-agents .chat-shelf-agent', { hasText: 'Beta' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-section-head').length === 1);
    assert.deepEqual(await headKeys(), ['open']);
    assert.equal(await head('open').locator('.chat-shelf-section-count').innerText(), '1');
    assert.deepEqual(await page.locator('.chat-shelf-row').evaluateAll((rows) => rows.map((r) => r.dataset.id)), ['beta']);
    // Long sections: every header stays on screen, nothing shows between or under the stacked ones,
    // and the edge fade leaves the whole stack solid.
    await page.evaluate(() => {
      document.querySelector('.chat-shelf-backdrop').click();
      const row = (id, extra) => ({ id, title: id, agent_id: 'shared_default', status: 'active', last_active_at: 20, metadata_revision: 1, ...extra });
      for (let n = 0; n < 60; n += 1) window.rows.push(row('needs' + n, { flag: 'needs_input', flag_set_at: 900 }), row('more' + n), row('old' + n, { status: 'archived' }), row('later' + n, { flag: 'waiting', flag_set_at: 900 }));
      localStorage.setItem('v3:sessions-open-sections', '["needs_input","open"]');
    });
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(() => window.openIt());
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length >= 60);
    const stacks = () => page.evaluate(() => {
      const list = document.querySelector('.chat-shelf-list'), box = list.getBoundingClientRect(), style = getComputedStyle(list);
      const heads = [...list.querySelectorAll('.chat-shelf-section-head')].map((el) => ({ key: el.dataset.section, el, ...el.getBoundingClientRect().toJSON() }));
      const atTop = heads.filter((h, i) => Math.abs(h.top - box.top - i * h.height) <= 1), atBottom = heads.filter((h, i) => Math.abs(box.bottom - h.bottom - (heads.length - 1 - i) * h.height) <= 1);
      const covers = (stack) => stack.every((h) => [h.top + 1, h.bottom - 1].every((y) => document.elementFromPoint(h.left + h.width / 2, y)?.closest('.chat-shelf-section-head') === h.el));
      return { keys: heads.map((h) => h.key), onScreen: heads.every((h) => h.top >= box.top - 1 && h.bottom <= box.bottom + 1), top: atTop.map((h) => h.key), bottom: atBottom.map((h) => h.key), covers: covers(atTop) && covers(atBottom),
        solid: [parseFloat(style.getPropertyValue('--wa-fade-top-at')) || 0, parseFloat(style.getPropertyValue('--wa-fade-bottom-at')) || 0], height: heads[0].height };
    });
    const press = async (key) => { const box = await head(key).boundingBox(); const at = [box.x + 90, box.y + box.height / 2]; if (touch) await page.touchscreen.tap(...at); else await page.mouse.click(...at); await page.waitForTimeout(400); };
    const check = async (state) => {
      await page.waitForTimeout(250);
      const seen = await stacks();
      assert.ok(seen.onScreen && seen.covers, state + ' ' + JSON.stringify(seen));
      assert.deepEqual(seen.solid, [seen.top.length * seen.height, seen.bottom.length * seen.height], state + ': the fade spares the stack ' + JSON.stringify(seen));
      return seen;
    };
    let seen = await check('at the start');
    assert.ok(seen.bottom.includes('open'), 'Open waits at the bottom while its rows are far below');
    // Its first press goes to its rows; the next one closes it.
    await press('open');
    assert.equal(await head('open').getAttribute('aria-expanded'), 'true');
    seen = await check('at Open');
    assert.deepEqual(seen.top, ['needs_input', 'open']);
    await press('open');
    assert.equal(await head('open').getAttribute('aria-expanded'), 'false');
    await check('Open closed');
    // A section opened from the bottom comes up with its rows below it, and closes in view.
    await press('waiting');
    assert.equal(await head('waiting').getAttribute('aria-expanded'), 'true');
    seen = await check('Waiting opened');
    assert.ok(seen.top.includes('waiting'), 'Waiting rests under the headers before it ' + JSON.stringify(seen));
    assert.ok(await page.evaluate(() => { const h = document.querySelector('.chat-shelf-section-head[data-section="waiting"]').getBoundingClientRect(); return !!document.elementFromPoint(h.left + 100, h.bottom + 20)?.closest('.chat-shelf-section-rows[data-section="waiting"]'); }), 'its rows show right below');
    await press('waiting');
    await check('Waiting closed');
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('PASS session shelf sections: six fixed sections, Main Chats above, default open sections, sticky headers, hover marks, settle/archive/un-archive, remembered sections, mode switch, agent filter and long sections with every header in view');
} finally {
  await browser?.close();
  server.close();
}
