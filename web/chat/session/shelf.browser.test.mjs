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
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/session/shelf.css"><button id="trigger" type="button">Sessions</button>');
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
      // This fixture covers list mode; section mode has its own fixture beside it.
      localStorage.setItem('v3:sessions-mode', 'list');
      const { openShelf } = await import('/web/chat/session/shelf.js');
      const { answerGroups } = await import('/web/chat/session/shelf-listing.fixture.js');
      window.shelfRuns = [];
      document.addEventListener('transitionrun', (event) => {
        if (event.target.classList?.contains('chat-shelf')) window.shelfRuns.push('panel:' + event.propertyName);
        if (event.target.classList?.contains('chat-shelf-backdrop')) window.shelfRuns.push('backdrop:' + event.propertyName);
      }, true);
      window.calls = [];
      window.started = null;
      window.selected = null;
      window.allSessions = [
        { id: 's1', agent_id: 'shared_default', title: 'First session', status: 'active', shared_with: true, last_active_at: 20, run_status: 'running' },
        { id: 's2', agent_id: 'agent-b', title: 'Beta session', status: 'active', last_active_at: 10, pinned: true, outside_agent: { name: '<b>Claude</b> with a name of many many letters', way: 'mcp_agent' } },
      ];
      window.delay = 0;
      window.request = async (url, method = 'GET', body) => {
        calls.push({ url, method, body });
        if (url.startsWith('/sessions?')) {
          const wait = window.slow?.(url) || window.delay;
          if (wait) await new Promise((resolve) => setTimeout(resolve, wait));
          if (window.failOnce?.(url)) { window.failOnce = null; throw Error('Away for a moment'); }
          return answerGroups(window.allSessions, url);
        }
        if (url === '/sessions') return { id: 'new-' + body.agent_id, agent_id: body.agent_id, title: 'New chat' };
        if (url === '/sessions/s2/archive') { allSessions[1].status = 'archived'; return {}; }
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
    // The heading lists the agents: All Visible first, then each starred agent.
    const filter = page.locator('.chat-shelf-filter');
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 2);
    // The shelf is a shared slide-in shelf: it slides in from the right while its backdrop
    // fades, and its content lives on the shared shelf classes.
    const shelfOpen = await page.evaluate(() => {
      const shelf = document.querySelector('.chat-shelf');
      const backdrop = document.querySelector('.chat-shelf-backdrop');
      const style = getComputedStyle(shelf);
      return {
        panelShelf: shelf.classList.contains('shelf'),
        side: shelf.dataset.shelfSide,
        panelOpen: shelf.classList.contains('is-open'),
        backdropShelf: backdrop.classList.contains('shelf-backdrop'),
        position: style.position,
        transition: style.transitionDuration,
        panelSlide: window.shelfRuns.includes('panel:transform'),
        backdropFade: window.shelfRuns.includes('backdrop:opacity'),
      };
    });
    assert.deepEqual(shelfOpen, {
      panelShelf: true,
      side: 'right',
      panelOpen: true,
      backdropShelf: true,
      position: 'fixed',
      transition: '0.25s',
      panelSlide: true,
      backdropFade: true,
    }, 'the session shelf slides in on the shared component');
    // Every row carries the stored agent colour and the agent name's first letter.
    // A chat an outside agent started names it as plain text, and the title keeps its place.
    const chip = page.locator('.chat-shelf-row[data-id="s2"] .srow-outside');
    assert.equal(await chip.innerText(), '<b>Claude</b> with a name of many many letters');
    assert.equal(await chip.getAttribute('aria-label'), '<b>Claude</b> with a name of many many letters · Agent connection. The name is not verified.');
    const [chipWidth, titleWidth, lineWidth] = await page.locator('.chat-shelf-row[data-id="s2"] .srow-top').evaluate((line) => [line.querySelector('.srow-outside'), line.querySelector('.session-row-title-label'), line].map((el) => el.getBoundingClientRect().width));
    assert.ok(chipWidth > 0 && chipWidth <= lineWidth * 0.41 && titleWidth >= lineWidth * 0.4, `chip ${chipWidth}, title ${titleWidth}, line ${lineWidth}`);
    assert.equal(await page.locator('.chat-shelf-row[data-id="s1"] .srow-outside').isVisible(), false, 'no chip on the person\'s own chat');
    if (process.env.SHELF_SHOTS) await page.screenshot({ path: `${process.env.SHELF_SHOTS}/shelf-${touch ? 'phone' : 'desktop'}-${light ? 'light' : 'dark'}.png` });
    // A chat with others in it says so, on either side of it; a row without a count is fine.
    assert.equal(await page.locator('.chat-shelf-row[data-id="s1"] .srow-shared').innerText(), 'Shared');
    assert.equal(await page.locator('.chat-shelf-row[data-id="s2"] .srow-shared').isVisible(), false);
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
      // Opened, and its slide (a CSS transition; the live ring spins on forever) has run to the end:
      // a fixed wait ran short on a loaded machine.
      const slidOpen = async (id) => {
        await page.waitForFunction((id) => document.querySelector(`.chat-shelf-swipe[data-id="${id}"]`).dataset.swipeRow === 'open', id);
        await page.waitForFunction((id) => document.querySelector(`.chat-shelf-swipe[data-id="${id}"]`).getAnimations({ subtree: true })
          .every((a) => !(a instanceof CSSTransition) || a.playState !== 'running'), id);
      };
      await swipeLeft('s2');
      await slidOpen('s2');
      assert.deepEqual(await frame('s2').locator('.btn .btn-label').allInnerTexts(), ['Unpin', 'Rename', 'Archive']);
      const archive = frame('s2').locator('.btn.is-archive');
      const shown = await archive.boundingBox();
      assert.ok(shown.x > 200 && shown.x + shown.width <= 391, 'Archive slid in at the right edge ' + JSON.stringify(shown));
      // Archive asks for a second tap before it archives.
      await archive.click();
      assert.equal(await archive.locator('.btn-label').innerText(), 'Archive?');
      assert.equal((await page.evaluate(() => window.calls)).some((call) => call.url === '/sessions/s2/archive'), false, 'one tap does not archive');
      await archive.click();
      await page.waitForFunction(() => window.calls.some((call) => call.url === '/sessions/s2/archive' && call.method === 'POST'));
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-swipe[data-swipe-row="closed"]').length === 1 && document.querySelectorAll('.chat-shelf-swipe[data-swipe-row="open"]').length === 0);
      // Back for the rest: the next reading lists it again.
      await page.evaluate(() => { window.allSessions[1].status = 'active'; });
      // Rename opens an expanding composer over the row with the session's name; Enter saves it.
      await swipeLeft('s1');
      await slidOpen('s1');
      await frame('s1').locator('.btn.is-rename').click();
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
      await slidOpen('s1');
      await frame('s1').locator('.btn.is-rename').click();
      await field.waitFor();
      const patches = (await page.evaluate(() => window.calls)).filter((call) => call.method === 'PATCH').length;
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.querySelector('.chat-shelf-rename'));
      assert.equal(await page.locator('.chat-shelf').count(), 1, 'Escape leaves the shelf open');
      assert.equal((await page.evaluate(() => window.calls)).filter((call) => call.method === 'PATCH').length, patches, 'a cancelled rename saves nothing');
    }
    await filter.click();
    await page.waitForSelector('.popover .chat-shelf-agent');
    assert.deepEqual(await page.locator('.popover .chat-shelf-agent-name').allInnerTexts(), ['All Visible', 'WebAgent', 'Beta'], 'without saved stars every agent shows');
    assert.equal(await page.locator('.popover .chat-shelf-agent[aria-current="true"]').innerText(), 'All Visible', 'All Visible is the default');
    assert.equal(await filter.innerText(), 'All Visible');
    assert.equal(await page.locator('.popover [role="checkbox"]').count(), 0, 'no ticks where they could not be saved');
    // The filter's agent rows carry the same stored placeholder.
    assert.equal(await page.locator('.popover .chat-shelf-agent[data-agent="agent-b"] .agent-placeholder-avatar').innerText(), 'B');
    assert.equal(await page.locator('.popover .chat-shelf-agent[data-agent="agent-b"] .agent-placeholder-avatar').evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(21, 128, 61)');
    assert.equal(await page.locator('.chat-shelf-row').count(), 2, 'every starred agent\'s sessions are listed');
    // Choosing an agent narrows the list and marks the heading as filtered.
    await page.locator('.popover .chat-shelf-agent', { hasText: 'Beta' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 1);
    assert.match(await page.locator('.chat-shelf-row').innerText(), /Beta session/);
    assert.equal(await filter.evaluate((el) => el.classList.contains('is-filtered')), true, 'the heading shows an applied filter');
    // Returning to All Visible restores their sessions.
    await filter.click();
    await page.waitForSelector('.popover .chat-shelf-agent');
    await page.locator('.popover .chat-shelf-agent', { hasText: 'All Visible' }).click();
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 2);
    assert.equal(await filter.evaluate((el) => el.classList.contains('is-filtered')), false, 'All Visible clears the filter mark');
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
    await page.evaluate(() => { window.shelfRuns = []; });
    await newButton().click();
    await page.waitForFunction(() => window.started !== null);
    assert.deepEqual(await page.evaluate(() => window.started), { agent: 'shared_default', item: { id: 'new-shared_default', agent_id: 'shared_default', title: 'New chat' } });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf, .chat-shelf-backdrop').length === 0);
    assert.equal(await page.evaluate(() => window.shelfRuns.includes('panel:transform') && window.shelfRuns.includes('backdrop:opacity')), true, 'the session shelf slides out before it is removed');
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
    // The shelf lives inside the card that is on stage: it covers only that box, is clipped by
    // the card's corners and draws no radius or measured inset of its own.
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf, .chat-shelf-backdrop').length === 0);
    await page.evaluate(async () => {
      const card = document.createElement('div');
      card.id = 'shelf-card';
      card.style.cssText = 'position:relative;width:320px;height:520px;margin:24px;border:2px solid rgb(12, 34, 56);border-radius:27px;overflow:clip;background:rgb(20, 30, 40)';
      document.body.append(card);
      const { openShelf } = await import('/web/chat/session/shelf.js');
      window.shelfRuns = [];
      window.openContained = () => openShelf({
        agentId: 'shared_default',
        current: 's1',
        trigger: document.getElementById('trigger'),
        request: window.request,
        agents: window.agents,
        agentMeta: { name: 'WebAgent', avatar_color: '#1D4ED8' },
        startAgent: async () => {},
        select: () => {},
        container: card,
      });
      window.openContained();
    });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 2);
    await page.waitForFunction(() => getComputedStyle(document.querySelector('.chat-shelf')).transform === 'none');
    const contained = await page.evaluate(() => {
      const card = document.getElementById('shelf-card');
      const shelf = document.querySelector('.chat-shelf');
      const backdrop = document.querySelector('.chat-shelf-backdrop');
      const cardStyle = getComputedStyle(card);
      const shelfStyle = getComputedStyle(shelf);
      const backdropStyle = getComputedStyle(backdrop);
      const cardBox = card.getBoundingClientRect();
      const shelfBox = shelf.getBoundingClientRect();
      const border = parseFloat(cardStyle.borderLeftWidth);
      return {
        shelfInCard: shelf.parentElement === card,
        backdropInCard: backdrop.parentElement === card,
        shelfContained: shelf.classList.contains('is-contained'),
        backdropContained: backdrop.classList.contains('is-contained'),
        cardOverflow: cardStyle.overflow,
        cardRadius: cardStyle.borderTopLeftRadius,
        cardBorder: cardStyle.borderTopWidth,
        shelfPosition: shelfStyle.position,
        backdropPosition: backdropStyle.position,
        shelfRadius: shelfStyle.borderTopLeftRadius,
        shelfWidth: shelfBox.width,
        cardInnerWidth: cardBox.width - border * 2,
        shelfRightGap: Math.abs((cardBox.right - border) - shelfBox.right),
        panelSlide: window.shelfRuns.includes('panel:transform'),
        backdropFade: window.shelfRuns.includes('backdrop:opacity'),
      };
    });
    assert.equal(contained.shelfInCard, true, 'the contained session shelf opens inside the card');
    assert.equal(contained.backdropInCard, true, 'its backdrop opens inside the card');
    assert.equal(contained.shelfContained, true);
    assert.equal(contained.backdropContained, true);
    assert.equal(contained.cardOverflow, 'clip', 'the card clips the shelf to its corners');
    assert.equal(contained.cardRadius, '27px', 'the card keeps its configured corners');
    assert.equal(contained.cardBorder, '2px', 'the card keeps its configured border');
    assert.equal(contained.shelfPosition, 'absolute', 'the shelf covers only the card');
    assert.equal(contained.backdropPosition, 'absolute');
    assert.equal(contained.shelfRadius, '0px', 'the shelf writes no radius of its own');
    assert.ok(contained.shelfWidth <= contained.cardInnerWidth, `the shelf stays inside the card ${JSON.stringify(contained)}`);
    assert.ok(contained.shelfRightGap <= 1, `the shelf rests on the card's right edge ${JSON.stringify(contained)}`);
    assert.equal(contained.panelSlide, true, 'the contained shelf slides in');
    assert.equal(contained.backdropFade, true, 'the contained backdrop fades in');
    // The swipe frame clips at the row's own radius, so a template look with small panel
    // corners never cuts the row's border corners off; its buttons and popover rows follow the
    // same inner radius.
    const radii = await page.evaluate(async () => {
      const { applyChatLook } = await import('/web/components/appearance/chat-look.js');
      const shape = () => ['.chat-shelf-swipe', '.chat-shelf-row', '.chat-shelf-swipe-btn']
        .map((selector) => getComputedStyle(document.querySelector(selector)).borderTopLeftRadius);
      const plain = shape();
      applyChatLook(document.body, { misc: { shape: { radius_px: 2 } } });
      const square = shape();
      document.querySelector('#shelf-card .chat-shelf-btn[aria-label="New session"]').click();
      await new Promise((resolve) => {
        const timer = setInterval(() => { if (document.querySelector('.popover .chat-shelf-agent')) { clearInterval(timer); resolve(); } }, 10);
      });
      const row = getComputedStyle(document.querySelector('.popover .chat-shelf-agent')).borderTopLeftRadius;
      const item = document.querySelector('.popover .chat-shelf-agent');
      item.focus();
      item.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      applyChatLook(document.body, { misc: { shape: { radius_px: 24 } } });
      const round = shape();
      applyChatLook(document.body, null);
      return { plain, square, round, row };
    });
    assert.deepEqual(radii.plain, ['8px', '8px', '14px'], 'the frame, row and buttons keep their app radii without a look');
    assert.deepEqual(radii.square, ['0px', '0px', '0px'], 'a small-radius look squares the frame with its row and buttons');
    assert.equal(radii.row, '0px', 'the shelf popover rows follow the inner radius too');
    assert.deepEqual(radii.round, ['16px', '16px', '16px'], 'a large-radius look rounds the frame with its row and buttons');
    await page.waitForSelector('.popover', { state: 'detached' });
    await page.evaluate(() => { window.shelfRuns = []; });
    await page.locator('.chat-shelf-backdrop').click({ position: { x: 8, y: 8 } });
    await page.waitForFunction(() => document.querySelectorAll('.chat-shelf, .chat-shelf-backdrop').length === 0);
    assert.equal(await page.evaluate(() => window.shelfRuns.includes('panel:transform') && window.shelfRuns.includes('backdrop:opacity')), true, 'the contained shelf slides out over its fading backdrop');
    await page.evaluate(() => document.getElementById('shelf-card').remove());
    if (!touch && !light) {
      // A long list shows its first 30 sessions and loads 30 more only when scrolled near the end.
      await page.evaluate(() => {
        document.querySelector('.chat-shelf-backdrop')?.click();
        window.allSessions = Array.from({ length: 95 }, (_, n) => ({ id: 'm' + n, agent_id: 'shared_default', title: 'Session ' + n, status: 'active', last_active_at: 1000 - n }));
        window.calls = [];
      });
      await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
      await page.evaluate(() => window.openIt());
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 30);
      await page.waitForTimeout(300);
      assert.equal(await page.locator('.chat-shelf-row').count(), 30, 'only the first page is drawn before scrolling');
      const listed = async () => (await page.evaluate(() => window.calls)).filter((call) => call.url.startsWith('/sessions?groups=list')).map((call) => new URLSearchParams(call.url.split('?')[1]).get('offset'));
      assert.deepEqual(await listed(), ['0'], 'one request, for the first page only');
      const scrollEnd = () => page.evaluate(() => { const list = document.querySelector('.chat-shelf-list'); list.scrollTop = list.scrollHeight; });
      await scrollEnd();
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 60);
      await scrollEnd();
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 90);
      await scrollEnd();
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 95);
      assert.equal(await page.locator('.chat-shelf-more').count(), 0, 'no loading marker once every session is shown');
      assert.deepEqual(await listed(), ['0', '30', '60', '90'], 'each page is requested once');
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
      assert.equal(await page.locator('.chat-shelf-row').count(), 95, 'as many as were shown last');
      await page.evaluate(() => { window.delay = 0; });
      // Pages asked for while the other groups' first reading is still on its way are kept: the line
      // stays in view all the time, and nobody scrolls it away and back.
      const isPage = "(url) => url.includes('groups=list&') && !url.includes('offset=0')";
      const again = async (setUp) => {
        await page.evaluate((code) => {
          document.querySelector('.chat-shelf-backdrop').click();
          window.allSessions = window.allSessions.map((item) => ({ ...item, agent_id: 'agent-' + Math.random() }));
          (0, eval)(code);
        }, setUp);
        await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
        // Its own request helper: nothing kept from the readings before.
        await page.evaluate(() => { const read = window.request; window.request = (...args) => read(...args); window.calls = []; window.openIt(); });
        await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length === 30);
        await scrollEnd();
      };
      await again("window.slow = (url) => (url.includes('groups=main') ? 400 : url.includes('offset=30') ? 900 : 0)");
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length >= 60);
      assert.deepEqual((await listed()).slice(0, 2), ['0', '30'], 'the page on its way is not asked for twice');
      // A change reads the shelf again while a page is on its way: that page is dropped and asked for anew.
      await again("window.slow = (url) => (url.includes('offset=30') ? 700 : 0)");
      await page.waitForFunction(() => window.calls.some((call) => call.url.includes('offset=30')));
      await page.locator('.chat-shelf-row').last().click({ button: 'right' });
      await page.locator('.session-menu [data-action="refresh"]').click();
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length >= 60);
      // A page that fails once comes on a later try, without asking in a tight loop.
      await again(`window.slow = null; window.failOnce = ${isPage}`);
      await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent === 'Away for a moment');
      await page.waitForTimeout(1000);
      assert.deepEqual(await listed(), ['0', '30']);
      await page.waitForFunction(() => document.querySelectorAll('.chat-shelf-row').length >= 60);
      assert.equal(await page.getByText('Away for a moment').count(), 0);
    }
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('PASS session shelf: the first 30 sessions show, scrolling loads 30 more at a time, a reopen shows the kept page at once, a touch swipe shows Rename and Archive, Archive needs a second tap, Rename saves from its composer and Escape cancels it, starred agents by default, the heading narrows to one agent, the New session list marks the open agent, Escape closes the list only, the chosen agent starts its own session, a fixed agent still starts directly, the shared shelf slides in and out inside its clipped card, no overflow');
} finally {
  await browser?.close();
  server.close();
}
