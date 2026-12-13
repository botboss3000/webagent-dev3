// The session shelf's New session (+) button: it lists the agents this account can use and starts
// a session with the chosen one through `startAgent`; a host with a fixed agent (the embed
// widget) keeps starting a session for that agent directly. Runs the real shelf module and the
// shared Popover against a static server, at phone and desktop width in both themes.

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
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/session/shelf.css"><button id="trigger" type="button">Sessions</button>');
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
  for (const touch of [false, true]) for (const light of [false, true]) {
    const context = await browser.newContext({ hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 } });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => { errors.push(error.message); console.error('pageerror: ' + error.message); });
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async (light) => {
      document.body.classList.toggle('light-mode', light);
      const { openShelf } = await import('/web/chat/session/shelf.js');
      window.calls = [];
      window.started = null;
      window.selected = null;
      window.allSessions = [
        { id: 's1', agent_id: 'shared_default', title: 'First session', last_active_at: 20, run_status: 'running' },
        { id: 's2', agent_id: 'agent-b', title: 'Beta session', last_active_at: 10, pinned: true },
      ];
      window.delay = 0;
      window.request = async (url, method = 'GET', body) => {
        calls.push({ url, method, body });
        if (url.startsWith('/sessions?')) {
          // The server's paging: `limit` rows from `offset`, for one `agent` when given.
          const query = new URLSearchParams(url.split('?')[1]);
          if (window.delay) await new Promise((resolve) => setTimeout(resolve, window.delay));
          const rows = allSessions.filter((item) => !query.get('agent') || item.agent_id === query.get('agent'));
          const offset = Number(query.get('offset') || 0);
          const end = query.get('limit') ? Math.min(rows.length, offset + Number(query.get('limit'))) : rows.length;
          return { sessions: rows.slice(offset, end), next_offset: end < rows.length ? end : null, flags: [] };
        }
        if (url === '/sessions') return { id: 'new-' + body.agent_id, agent_id: body.agent_id, title: 'New chat' };
        if (url.startsWith('/sessions/s')) return {};
        throw Error('Unscoped route ' + url);
      };
      window.agents = async () => ({ agents: [
        { id: 'shared_default', name: 'WebAgent', description: 'Default agent', avatar_color: '#1D4ED8' },
        { id: 'agent-b', name: 'Beta', avatar_color: '#15803D' },
      ] });
      window.openIt = (withAgents = true) => openShelf({
        agentId: 'shared_default',
        current: 's1',
        trigger: document.getElementById('trigger'),
        request: window.request,
        agents: withAgents ? window.agents : null,
        agentMeta: { name: 'WebAgent', avatar_color: '#1D4ED8' },
        startAgent: withAgents ? async (agent, item) => { window.focusAtStart = document.activeElement?.id || ''; window.started = { agent, item }; } : null,
        select: (item) => { window.selected = item; },
      });
      window.openIt();
    }, light);
    // The heading is the agent filter: All agents first, then every agent this account can use.
    const filter = page.getByRole('button', { name: 'All agent sessions' });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 2);
    // Every row carries the stored agent colour and the agent name's first letter.
    const firstAvatar = page.locator('.chat-shelf-row[data-id="s1"] .agent-placeholder-avatar');
    const betaAvatar = page.locator('.chat-shelf-row[data-id="s2"] .agent-placeholder-avatar');
    assert.equal(await firstAvatar.innerText(), 'W');
    assert.equal(await firstAvatar.evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(29, 78, 216)', 'the row uses the stored agent colour');
    assert.equal(await betaAvatar.innerText(), 'B');
    assert.equal(await betaAvatar.evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(21, 128, 61)');
    // A pinned row draws a round orange halo from the shelf's own styles: this page never loads
    // the Sessions page stylesheet, which once held the only copy of the rule.
    const pinnedIcon = page.locator('.chat-shelf-row[data-id="s2"] .session-row-agent-icon');
    await page.waitForFunction(() => getComputedStyle(document.querySelector('.chat-shelf-row[data-id="s2"] .session-row-agent-icon')).boxShadow !== 'none');
    const pinnedStyle = await pinnedIcon.evaluate((el) => ({ shadow: getComputedStyle(el).boxShadow, radius: getComputedStyle(el).borderTopLeftRadius }));
    assert.match(pinnedStyle.shadow, /1\.25px/, 'the pinned row draws its orange halo');
    assert.equal(pinnedStyle.radius, '50%', 'the pinned halo is a circle, not a square');
    assert.equal(await page.locator('.chat-shelf-row[data-id="s1"] .session-row-agent-icon').evaluate((el) => getComputedStyle(el).boxShadow), 'none', 'an unpinned row has no halo');
    // A running session's avatar carries the Chat options context ring spinner; an idle one does not.
    assert.equal(await page.locator('.chat-shelf-row[data-id="s1"] .session-live-ring').count(), 1, 'the running session shows the context ring spinner');
    assert.equal(await page.locator('.chat-shelf-row[data-id="s2"] .session-live-ring').count(), 0, 'an idle session shows no ring');
    assert.equal(await page.locator('.chat-shelf-row .session-row-agent-running').count(), 0, 'the old live spinner class is gone');
    if (touch) {
      // A touch swipe left on a row slides it aside to show the Rename and Archive action buttons.
      const swipeLeft = (id) => page.evaluate((id) => {
        const row = document.querySelector(`.chat-shelf-row[data-id="${id}"]`);
        const box = row.getBoundingClientRect();
        const y = box.top + box.height / 2;
        const at = (type, x) => row.dispatchEvent(new PointerEvent(type, { pointerType: 'touch', pointerId: 7, clientX: x, clientY: y, bubbles: true }));
        at('pointerdown', box.right - 20);
        for (const x of [box.right - 40, box.right - 80, box.right - 130, box.right - 180]) at('pointermove', x);
        at('pointerup', box.right - 180);
      }, id);
      const frame = (id) => page.locator(`.chat-shelf-swipe[data-id="${id}"]`);
      await swipeLeft('s2');
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="s2"]').dataset.swipeRow === 'open');
      await page.waitForTimeout(450);
      assert.deepEqual(await frame('s2').locator('.action-button .action-button-label').allInnerTexts(), ['Rename', 'Archive']);
      const archive = frame('s2').locator('.action-button.is-archive');
      const shown = await archive.boundingBox();
      assert.ok(shown.x > 200 && shown.x + shown.width <= 391, 'Archive slid in at the right edge ' + JSON.stringify(shown));
      // Archive asks for a second tap before it archives.
      await archive.click();
      assert.equal(await archive.locator('.action-button-label').innerText(), 'Archive?');
      assert.equal((await page.evaluate(() => window.calls)).some((call) => call.url === '/sessions/s2/archive'), false, 'one tap does not archive');
      await archive.click();
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/s2/archive' && call.method === 'POST'));
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-swipe[data-swipe-row="closed"]').length === 2);
      // Rename opens an expanding composer over the row with the session's name; Enter saves it.
      await swipeLeft('s1');
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="s1"]').dataset.swipeRow === 'open');
      await page.waitForTimeout(450);
      await frame('s1').locator('.action-button.is-rename').click();
      const field = frame('s1').locator('.chat-shelf-rename .expanding-composer.is-open .expanding-composer-field');
      await field.waitFor();
      assert.equal(await field.inputValue(), 'First session');
      assert.equal(await page.evaluate(() => document.activeElement?.classList.contains('expanding-composer-field')), true, 'the name field takes focus');
      await field.fill('Renamed session');
      await page.keyboard.press('Enter');
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/s1' && call.method === 'PATCH' && call.body.title === 'Renamed session'));
      await page.waitForFunction(() => !document.querySelector('.chat-shelf-rename'));
      // Escape cancels a rename without closing the shelf or saving.
      await swipeLeft('s1');
      await page.waitForFunction(() => document.querySelector('.chat-shelf-swipe[data-id="s1"]').dataset.swipeRow === 'open');
      await page.waitForTimeout(450);
      await frame('s1').locator('.action-button.is-rename').click();
      await field.waitFor();
      const patches = (await page.evaluate(() => window.calls)).filter((call) => call.method === 'PATCH').length;
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.querySelector('.chat-shelf-rename'));
      assert.equal(await page.locator('.chat-shelf').count(), 1, 'Escape leaves the shelf open');
      assert.equal((await page.evaluate(() => window.calls)).filter((call) => call.method === 'PATCH').length, patches, 'a cancelled rename saves nothing');
    }
    await filter.click();
    await page.waitForSelector('.popover .chat-shelf-filter-option');
    assert.equal(await page.locator('.chat-shelf-filter-option').count(), 3, 'All agents and every usable agent are listed');
    assert.equal(await page.locator('.chat-shelf-filter-option').first().innerText(), 'All agents', 'All agents is first');
    assert.equal(await page.locator('.chat-shelf-filter-option[aria-checked="true"]').innerText(), 'All agents', 'All agents is the default');
    // The filter's agent rows carry the same stored placeholder.
    assert.equal(await page.locator('.chat-shelf-filter-option[data-agent="agent-b"] .agent-placeholder-avatar').innerText(), 'B');
    assert.equal(await page.locator('.chat-shelf-filter-option[data-agent="agent-b"] .agent-placeholder-avatar').evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(21, 128, 61)');
    assert.equal(await page.locator('.chat-shelf-row').count(), 2, 'every agent session is listed under All agents');
    // Choosing an agent narrows the list and marks the heading as filtered.
    await page.locator('.chat-shelf-filter-option', { hasText: 'Beta' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 1);
    assert.match(await page.locator('.chat-shelf-row').innerText(), /Beta session/);
    assert.equal(await filter.evaluate((el) => el.classList.contains('is-filtered')), true, 'the heading shows an applied filter');
    // Returning to All agents restores every agent's sessions.
    await filter.click();
    await page.waitForSelector('.chat-shelf-filter-option');
    await page.locator('.chat-shelf-filter-option', { hasText: 'All agents' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 2);
    assert.equal(await filter.evaluate((el) => el.classList.contains('is-filtered')), false, 'All agents clears the filter mark');
    const newButton = () => page.getByRole('button', { name: 'New session', exact: true });
    await newButton().click();
    await page.waitForSelector('.popover .chat-shelf-agent');
    assert.equal(await page.locator('.chat-shelf-agent').count(), 2, 'every agent this account can use is listed');
    assert.equal(await newButton().evaluate((el) => getComputedStyle(el).webkitTapHighlightColor), 'rgba(0, 0, 0, 0)', 'the button carries no tap highlight');
    assert.equal(await page.locator('.chat-shelf-agent[aria-current="true"] .chat-shelf-agent-name').innerText(), 'WebAgent', 'the open agent is marked');
    assert.equal(await page.locator('.chat-shelf-agent[data-agent="shared_default"] .agent-placeholder-avatar').innerText(), 'W');
    assert.equal(await page.locator('.chat-shelf-agent[data-agent="shared_default"] .agent-placeholder-avatar').evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(29, 78, 216)');
    assert.equal(await page.locator('.chat-shelf-agent').nth(1).locator('.chat-shelf-agent-name').innerText(), 'Beta', 'an agent without a description keeps one line');
    // The popover stays inside the viewport at phone width.
    const box = await page.locator('.popover').boundingBox();
    assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= (touch ? 390 : 1280) + 1 && box.y + box.height <= (touch ? 844 : 900) + 1, 'the agent popover stays on screen ' + JSON.stringify(box));
    // Escape closes the list but leaves the shelf open, and the button reopens it.
    await page.keyboard.press('Escape');
    await page.waitForSelector('.popover', { state: 'detached' });
    assert.equal(await page.locator('.chat-shelf').count(), 1, 'the shelf stays open');
    await newButton().click();
    await page.waitForSelector('.chat-shelf-agent');
    // Clicking + again while the agent picker is open starts a new session with the
    // current (pre-highlighted) agent, so two quick taps on + open a session fast.
    await newButton().click();
    await page.waitForFunction(() => window.started !== null);
    assert.deepEqual(await page.evaluate(() => window.started), { agent: 'shared_default', item: { id: 'new-shared_default', agent_id: 'shared_default', title: 'New chat' } });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf, .chat-shelf-backdrop').length === 0);
    await page.waitForSelector('.popover', { state: 'detached' });
    const firstPost = (await page.evaluate(() => window.calls)).find((call) => call.method === 'POST' && call.url === '/sessions');
    assert.equal(firstPost.body.agent_id, 'shared_default', 'double-plus starts a session for the current agent');
    // The shelf has closed and handed focus back before the session opens, so the opening
    // session's composer can take focus (focusComposer in session.js).
    assert.equal(await page.evaluate(() => window.focusAtStart), 'trigger', 'focus is settled on the trigger before the new session opens');
    // Reopen: choosing a different agent still starts its session and closes the shelf.
    await page.evaluate(() => { window.started = null; window.openIt(); });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 2);
    await newButton().click();
    await page.waitForSelector('.chat-shelf-agent');
    await page.locator('.chat-shelf-agent', { hasText: 'Beta' }).click();
    await page.waitForFunction(() => window.started !== null);
    assert.deepEqual(await page.evaluate(() => window.started), { agent: 'agent-b', item: { id: 'new-agent-b', agent_id: 'agent-b', title: 'New chat' } });
    const posts = (await page.evaluate(() => window.calls)).filter((call) => call.method === 'POST');
    assert.equal(posts.at(-1).body.agent_id, 'agent-b', 'the session belongs to the chosen agent');
    // The shelf closes after starting: it slides out, then is removed.
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf, .chat-shelf-backdrop').length === 0);
    await page.waitForSelector('.popover', { state: 'detached' });
    // A fixed-agent host (the widget) still starts a session directly.
    await page.evaluate(() => window.openIt(false));
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 1);
    // Without the roster, the host-supplied agent metadata still draws the open agent's mark.
    assert.equal(await page.locator('.chat-shelf-row[data-id="s1"] .agent-placeholder-avatar').innerText(), 'W');
    assert.equal(await page.locator('.chat-shelf-row[data-id="s1"] .agent-placeholder-avatar').evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(29, 78, 216)');
    await newButton().click();
    await page.waitForFunction(() => window.selected !== null);
    assert.deepEqual(await page.evaluate(() => window.selected), { id: 'new-shared_default', agent_id: 'shared_default', title: 'New chat' });
    assert.equal(await page.locator('.popover').count(), 0, 'no agent list for a single-agent host');
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, 'no horizontal overflow');
    if (!touch && !light) {
      // A long list shows its first 40 sessions and loads 40 more only when scrolled near the end.
      await page.evaluate(() => {
        document.querySelector('.chat-shelf-backdrop')?.click();
        window.allSessions = Array.from({ length: 95 }, (_, n) => ({ id: 'm' + n, agent_id: 'shared_default', title: 'Session ' + n, last_active_at: 1000 - n }));
        window.calls = [];
      });
      await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
      await page.evaluate(() => window.openIt());
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 40);
      await page.waitForTimeout(300);
      assert.equal(await page.locator('.chat-shelf-row').count(), 40, 'only the first page is drawn before scrolling');
      const listed = async () => (await page.evaluate(() => window.calls)).filter((call) => call.url.startsWith('/sessions?')).map((call) => new URLSearchParams(call.url.split('?')[1]).get('offset'));
      assert.deepEqual(await listed(), ['0'], 'one request, for the first page only');
      const scrollEnd = () => page.evaluate(() => { const list = document.querySelector('.chat-shelf-list'); list.scrollTop = list.scrollHeight; });
      await scrollEnd();
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 80);
      await scrollEnd();
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 95);
      assert.equal(await page.locator('.chat-shelf-more').count(), 0, 'no loading marker once every session is shown');
      assert.deepEqual(await listed(), ['0', '40', '80'], 'each page is requested once');
      assert.equal(await page.locator('.chat-shelf-row').first().getAttribute('data-id'), 'm0', 'the server order is kept');
      // Reopening draws the kept first page at once, while the fresh one is still on its way.
      await page.evaluate(() => { document.querySelector('.chat-shelf-backdrop').click(); window.delay = 2000; });
      await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
      const shownAt = await page.evaluate(async () => {
        const start = performance.now();
        window.openIt();
        while (!document.querySelector('.chat-shelf-row')) await new Promise((resolve) => setTimeout(resolve, 10));
        return performance.now() - start;
      });
      assert.ok(shownAt < 500, 'the kept rows show before the fresh page arrives (' + Math.round(shownAt) + ' ms)');
      assert.equal(await page.locator('.chat-shelf-row').count(), 40);
      await page.evaluate(() => { window.delay = 0; });
    }
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('PASS session shelf: the first 40 sessions show, scrolling loads 40 more at a time, a reopen shows the kept page at once, a touch swipe shows Rename and Archive, Archive needs a second tap, Rename saves from its composer and Escape cancels it, All agent sessions by default, the heading filters to All agents or one agent, the New session list marks the open agent, Escape closes the list only, the chosen agent starts its own session, a fixed agent still starts directly, no overflow');
} finally {
  await browser?.close();
  server.close();
}
