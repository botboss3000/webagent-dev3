// The session shelf with several agents: only the starred ones' sessions until
// a tick says otherwise, agents made elsewhere that join the list by themselves, one order shared with the sidebar, the lists with one agent, the list view without settled sessions, a change
// that shows before the server answers and goes back when refused, a whole section settled from its
// heading, the top of the list and its faded edge after a change of view, rows that leave behind the
// headings, and a finger's and a touchpad's swipe. Real shelf, sidebar state and session
// menu, with a mouse on a desktop and with a finger on a phone.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">
${['shell/tokens', 'components/button/button', 'components/shelf/shelf', 'components/popover/popover', 'components/scrollbars/scrollbars', 'chat/session/shelf'].map((name) => `<link rel="stylesheet" href="/web/${name}.css">`).join('')}
<script src="/web/components/scrollbars/scrollbars.js"></script><button id="trigger" type="button">Sessions</button><div id="sidebar"></div>`;
const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  if (url.pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end(PAGE); }
  try {
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  for (const touch of [false, true]) {
    const context = await browser.newContext({ hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 } });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    // An open agent list reads the agents again every ten seconds; here every fifth of one.
    await page.addInitScript(() => { const every = window.setInterval; window.setInterval = (fn, ms) => every(fn, ms === 10000 ? 200 : ms); });
    await page.addInitScript(() => document.addEventListener('DOMContentLoaded', () => { document.documentElement.dataset.pointer = matchMedia('(pointer: coarse)').matches ? 'coarse' : 'fine'; }));
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async () => {
      const { openShelf } = await import('/web/chat/session/shelf.js');
      const { answerGroups } = await import('/web/chat/session/shelf-listing.fixture.js');
      const sidebar = await import('/web/shell/agent-sidebar.js');
      window.sidebar = sidebar;
      window.saved = { order: ['alpha', 'beta', 'gamma'], starred: ['alpha', 'beta'], hide_unstarred: true, revision: 1 };
      window.puts = [];
      window.fetch = async (url, { method = 'GET', body } = {}) => {
        let answer = {};
        if (url.endsWith('/user/agent-sidebar')) {
          if (method === 'PUT') {
            const change = JSON.parse(body);
            if (change.expected_revision !== saved.revision) return new Response('{"error":"changed"}', { status: 409, headers: { 'content-type': 'application/json' } });
            puts.push(change); saved = { ...change, revision: saved.revision + 1 };
          }
          answer = saved;
        } else if (url.endsWith('/auth/me')) answer = { csrf_token: 'fixture' };
        return new Response(JSON.stringify(answer), { headers: { 'content-type': 'application/json' } });
      };
      window.agentList = [['alpha', 'Alpha'], ['beta', 'Beta'], ['gamma', 'Gamma']].map(([id, name]) => ({ id, name, avatar_color: '#1D4ED8' }));
      // `take` only keeps the list, as the app's sidebar does while it shows one agent's pages.
      sidebar.wireAgentSidebar(document.getElementById('sidebar'), { redraw() {}, take: (list) => { window.taken = list; }, reload: () => sidebar.loadAgentSidebar(agentList, (colour) => colour), refresh: async () => {} });
      await sidebar.loadAgentSidebar(agentList, (colour) => colour);
      const row = (id, agent, extra = {}) => ({ id, title: id, agent_id: agent, status: 'active', last_active_at: 100, metadata_revision: 1, ...extra });
      window.rows = [row('a1', 'alpha', { last_active_at: 300 }), row('a2', 'alpha', { last_active_at: 200 }), row('b1', 'beta', { last_active_at: 250 }),
        row('g1', 'gamma', { flag: 'needs_input', flag_set_at: 900, last_active_at: 400 })];
      window.calls = [];
      window.hold = null;
      window.holdRead = null;
      window.refuse = false;
      window.request = async (url, method = 'GET', body) => {
        calls.push({ url, method, body });
        if (url.startsWith('/sessions?')) { if (holdRead) await holdRead; return answerGroups(rows, url); }
        if (hold) await hold;
        if (refuse) throw Error('Refused by the server');
        if (url === '/sessions') return { id: 'new', agent_id: body.agent_id };
        if (url === '/sessions/group') {
          const { sessionSection } = await import('/web/chat/session/sections.js');
          const hit = rows.filter((item) => sessionSection(item) === body.group && !(body.without || []).includes(item.agent_id)).slice(0, 25);
          for (const item of hit) Object.assign(item, { settle: { settled: true }, unsettle: { settled: false }, archive: { status: 'archived' }, unarchive: { status: 'active' } }[body.action]);
          return { changed: hit.length, failed: [], more: hit.length === 25 };
        }
        const item = rows.find((one) => url.startsWith('/sessions/' + one.id));
        if (url.endsWith('/archive')) item.status = 'archived'; else Object.assign(item, body.settled === undefined ? {} : { settled: body.settled });
        item.metadata_revision += 1;
        return { session: { ...item } };
      };
      window.started = [];
      window.openIt = () => openShelf({ agentId: 'alpha', current: 'a1', trigger: document.getElementById('trigger'), request, agents: async () => ({ agents: agentList }),
        startAgent: async (agent) => { started.push(agent); }, select() {} });
      window.openShelfSlow = (list) => openShelf({ agentId: 'alpha', current: 'a1', trigger: document.getElementById('trigger'), request,
        agents: async () => { await new Promise((resolve) => setTimeout(resolve, 300)); return { agents: list }; }, startAgent: async () => {}, select() {} });
      window.openIt();
    });
    const shown = () => page.locator('.chat-shelf-row').evaluateAll((all) => all.map((el) => el.dataset.id));
    const rowsAre = (ids) => page.waitForFunction((want) => [...document.querySelectorAll('.chat-shelf-row')].map((el) => el.dataset.id).join() === want, ids.join());
    const head = (key) => page.locator(`.chat-shelf-section-head[data-section="${key}"]`);
    const count = (key) => head(key).locator('.chat-shelf-section-count').innerText();
    // A press where the control's middle is, once it stands still and nothing covers it there.
    const press = async (locator, { hold = false } = {}) => {
      await locator.waitFor();
      const at = await locator.evaluate(async (el) => {
        el.scrollIntoView({ block: 'nearest' });
        const look = () => {
          const box = el.getBoundingClientRect(), point = [box.x + box.width / 2, box.y + box.height / 2];
          return { point, reached: el.contains(document.elementFromPoint(...point)), size: [el.offsetWidth, el.offsetHeight] };
        };
        let now = look(), still = 0;
        for (const start = performance.now(); still < 4 && performance.now() - start < 3000;) {
          await new Promise(requestAnimationFrame);
          const next = look();
          still = next.reached && next.point.join() === now.point.join() ? still + 1 : 0;
          now = next;
        }
        return now;
      });
      assert.ok(at.reached, 'the control is reachable: ' + locator);
      if (!hold) { if (touch) await page.touchscreen.tap(...at.point); else await page.mouse.click(...at.point); return at; }
      if (!touch) { await page.mouse.click(...at.point, { button: 'right' }); return at; }
      const cdp = await context.newCDPSession(page);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: at.point[0], y: at.point[1] }] });
      await page.waitForTimeout(600);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      return at;
    };
    const closed = () => page.waitForSelector('.popover', { state: 'detached' });
    const names = () => page.locator('.popover .chat-shelf-agent-name').allInnerTexts();
    const item = (name) => page.locator('.popover .chat-shelf-agent', { hasText: name });
    const least = touch ? 52 : 36;

    // Only the starred agents' sessions, also when an unstarred one needs input.
    await rowsAre(['a1', 'b1', 'a2']);
    assert.equal(await head('needs_input').count(), 0);
    const heading = page.locator('.chat-shelf-filter');
    assert.equal(await heading.innerText(), 'All Visible');
    // Off the rows and headings a right-click or long press does nothing, the browser's menu included.
    assert.deepEqual(await page.evaluate(() => ['.chat-shelf-title', '.chat-shelf-list', '.chat-shelf-mode', '.chat-shelf-backdrop'].map((name) => {
      const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
      document.querySelector(name).dispatchEvent(event);
      return event.defaultPrevented;
    })), [true, true, true, true]);
    assert.equal(await page.locator('.popover').count(), 0);
    await press(page.locator('.chat-shelf-filter'));
    await item('Beta').waitFor();
    assert.deepEqual(await names(), ['Alpha', 'Beta', 'Show hidden']);
    await press(item('Show hidden'));
    assert.deepEqual(await names(), ['Alpha', 'Beta', 'Show less', 'Gamma']);
    assert.equal(await page.locator('.popover [aria-label^="Star"], .popover [aria-label^="Unstar"]').count(), 0, 'no stars here');
    // A tick shows an agent's sessions at once; it moves no agent and changes no star.
    const line = (id) => page.locator(`.chat-shelf-agent-row[data-agent-row="${id}"]`);
    const tick = (id) => line(id).getByRole('checkbox');
    const ticked = () => page.locator('.popover [role="checkbox"]').evaluateAll((all) => all.map((el) => el.getAttribute('aria-checked')).join());
    assert.equal(await ticked(), 'true,true,false');
    const box = await press(tick('gamma'));
    assert.ok(Math.min(...box.size) >= least, 'the tick is large enough ' + box.size);
    await rowsAre(['g1', 'a1', 'b1', 'a2']);
    assert.equal(await heading.innerText(), 'All Visible');
    await page.waitForFunction(() => puts.length === 1 && puts[0].starred.join() === 'alpha,beta' && puts[0].shelf_shown.join() === 'gamma' && !puts[0].shelf_hidden.length);
    assert.deepEqual(await names(), ['Alpha', 'Beta', 'Show less', 'Gamma'], 'the agents keep their places');
    // A choice never read before shows at once what is known of it, before the server answers.
    await page.evaluate(() => { window.holdRead = new Promise((resolve) => { window.releaseRead = () => { window.holdRead = null; resolve(); }; window.failRead = () => { window.holdRead = null; resolve(Promise.reject(Error('No answer'))); }; }); });
    await press(tick('alpha'));
    await rowsAre(['g1', 'b1']);
    assert.equal(await count('open'), '1', 'the unticked agent no longer counts');
    assert.equal(await heading.innerText(), 'Some Agents');
    // No Settle all on counts that are not the server's yet.
    const headingMenu = () => head('open').evaluate((el) => { el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })); return document.querySelectorAll('.session-menu').length; });
    assert.equal(await headingMenu(), 0);
    // A failed reading is made again by itself.
    await page.evaluate(() => failRead());
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent === 'No answer');
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent !== 'No answer');
    await page.waitForTimeout(200);
    await rowsAre(['g1', 'b1']);
    if (process.env.SHELF_SHOTS) await page.screenshot({ path: `${process.env.SHELF_SHOTS}/some-${touch ? 'phone' : 'desktop'}.png` });
    // The sidebar's star no longer decides for an agent ticked or unticked here.
    await page.evaluate(() => sidebar.changeAgentSidebar({ starred: ['alpha', 'beta', 'gamma'] }));
    await page.evaluate(() => sidebar.changeAgentSidebar({ starred: ['alpha', 'beta'] }));
    assert.equal(await ticked(), 'false,true,true');
    await press(tick('gamma'));
    await rowsAre(['b1']);
    assert.equal(await heading.innerText(), 'Beta', 'the one agent left is named');
    await press(tick('beta'));
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent.startsWith('No agent is ticked'));
    assert.equal(await heading.innerText(), 'No Agents');
    await press(tick('beta'));
    await press(tick('alpha'));
    await rowsAre(['a1', 'b1', 'a2']);
    assert.equal(await heading.innerText(), 'All Visible');
    await page.waitForFunction(() => puts.length === 8 && puts[7].shelf_shown.join() === 'beta,alpha' && puts[7].shelf_hidden.join() === 'gamma');
    await page.keyboard.press('Escape');
    await closed();
    await press(heading);
    await item('Gamma').waitFor();
    assert.equal(await ticked(), 'true,true,false');
    // Dragged above Alpha by its handle, once the list stands still: the sidebar's order too.
    await page.waitForFunction(() => document.querySelector('.popover.is-open')?.getAnimations().length === 0);
    const from = await line('gamma').locator('.is-handle').boundingBox(), to = await line('alpha').boundingBox();
    const path_ = [[from.x + from.width / 2, from.y + from.height / 2], [from.x + from.width / 2, to.y + to.height], [from.x + from.width / 2, to.y + 6]];
    if (touch) {
      const cdp = await context.newCDPSession(page);
      for (const [index, [x, y]] of path_.entries()) await cdp.send('Input.dispatchTouchEvent', { type: index ? 'touchMove' : 'touchStart', touchPoints: [{ x, y }] });
      // A line shows where it lands.
      await page.waitForSelector('.chat-shelf-agent-row.is-drop-before[data-agent-row="alpha"]');
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    } else {
      await page.mouse.move(...path_[0]); await page.mouse.down(); await page.mouse.move(...path_[1]); await page.mouse.move(...path_[2]); await page.mouse.up();
    }
    await page.waitForFunction(() => puts.length === 9 && puts[8].order.join() === 'gamma,alpha,beta');
    await press(item('Show less'));
    assert.deepEqual(await names(), ['Alpha', 'Beta', 'Show hidden']);
    if (process.env.SHELF_SHOTS) await page.screenshot({ path: `${process.env.SHELF_SHOTS}/agents-${touch ? 'phone' : 'desktop'}.png` });
    // A name shows that agent alone, until it is pressed again.
    await press(item('Beta'));
    await rowsAre(['b1']);
    assert.equal(await heading.innerText(), 'Beta');
    await closed();
    await press(heading);
    await press(item('Beta'));
    await rowsAre(['a1', 'b1', 'a2']);
    await closed();
    assert.equal(await heading.innerText(), 'All Visible');
    // + lists the same agents in the same way.
    const plus = page.getByRole('button', { name: 'New session', exact: true });
    await press(plus);
    await item('Show more').waitFor();
    assert.deepEqual(await names(), ['Alpha', 'Beta', 'Show more']);
    await page.keyboard.press('Escape');
    await closed();

    // Settle from the row's menu: the row goes at once, before the server answers.
    await page.evaluate(() => { window.hold = new Promise((resolve) => { window.release = () => { window.hold = null; resolve(); }; }); });
    await press(page.locator('.chat-shelf-row[data-id="a2"]'), { hold: true });
    await press(page.locator('.session-menu [data-action="settle"]'));
    await page.waitForFunction(() => !document.querySelector('.chat-shelf-row[data-id="a2"]') && document.querySelector('[data-section="settled"] .chat-shelf-section-count')?.textContent === '1');
    assert.equal(await count('open'), '2');
    assert.equal(await page.evaluate(() => rows.find((row) => row.id === 'a2').settled), undefined, 'the server has not answered yet');
    await page.evaluate(() => release());
    await page.waitForFunction(() => rows.find((row) => row.id === 'a2').settled === true);
    // A refused change goes back and says why.
    await page.waitForTimeout(800);
    await page.evaluate(() => { window.refuse = true; });
    await press(page.locator('.chat-shelf-row[data-id="b1"]'), { hold: true });
    await press(page.locator('.session-menu [data-action="settle"]'));
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent === 'Refused by the server');
    await page.evaluate(() => { window.refuse = false; });
    await rowsAre(['a1', 'b1']);
    assert.equal(await count('settled'), '1');

    // A row glides to its place: seen on its way in an open section.
    await press(head('settled'));
    await rowsAre(['a1', 'b1', 'a2']);
    await page.waitForTimeout(800);
    await press(page.locator('.chat-shelf-row[data-id="a2"]'), { hold: true });
    const settled = page.locator('.session-menu [data-action="settle"]');
    assert.equal(await settled.innerText(), 'Un-settle session');
    await press(settled);
    const moving = await page.evaluate(() => document.querySelector('.chat-shelf-swipe[data-id="a2"]').getAnimations().length + '/' + document.querySelector('.chat-shelf-swipe[data-id="a2"]').closest('[data-section]').dataset.section);
    assert.equal(moving, '1/open');
    await page.waitForFunction(() => !document.querySelector('.chat-shelf-section-head[data-section="settled"]'));

    // Long press or right-click on a heading: Settle all, after a second press; the rows not read yet go too.
    await page.evaluate(() => { for (let n = 0; n < 70; n += 1) rows.push({ id: 'n' + n, title: 'n' + n, agent_id: 'beta', status: 'active', last_active_at: 90 - n, metadata_revision: 1 }); rows.push({ id: 'w1', title: 'w1', agent_id: 'beta', status: 'active', run_status: 'running', last_active_at: 5, metadata_revision: 1 }, { id: 'z1', title: 'z1', agent_id: 'beta', status: 'archived', last_active_at: 5, metadata_revision: 1 }); document.querySelector('.chat-shelf-backdrop').click(); });
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(() => openIt());
    await page.waitForFunction(() => document.querySelector('[data-section="open"] .chat-shelf-section-count')?.textContent === '73');
    // The other view opens at its top, however far this one was scrolled.
    const top = () => page.evaluate(() => document.querySelector('.chat-shelf-list').scrollTop);
    await page.evaluate(() => { document.querySelector('.chat-shelf-list').scrollTop = 900; });
    await page.waitForTimeout(200);
    assert.ok(await top() > 300);
    for (const mode of ['list', 'section']) {
      await press(page.locator('.chat-shelf-mode'));
      assert.equal(await top(), 0, mode + ' view starts at the top');
      assert.equal(await page.locator('.chat-shelf-section-head').count() > 0, mode === 'section', 'only the section view has headings');
      assert.equal((await shown())[0], 'a1');
      await page.evaluate(() => { document.querySelector('.chat-shelf-list').scrollTop = 900; });
      await page.waitForTimeout(100);
    }
    // The new view's first painted frame already has its whole faded edge, above the pinned headings.
    for (const mode of ['list', 'section']) {
      const first = await page.evaluate(() => new Promise((resolve) => {
        document.querySelector('.chat-shelf-mode').click();
        requestAnimationFrame(() => setTimeout(() => {
          const list = document.querySelector('.chat-shelf-list');
          const style = getComputedStyle(list);
          const heads = [...list.querySelectorAll('.chat-shelf-section-head')].slice(1).reduce((sum, el) => sum + el.offsetHeight, 0);
          resolve({ fade: style.getPropertyValue('--wa-fade-bottom'), at: parseFloat(style.getPropertyValue('--wa-fade-bottom-at')) || 0, heads });
        }));
      }));
      assert.equal(first.heads > 0, mode === 'section');
      assert.equal(first.fade, '32px', mode + ' view: the fade is there from the first frame');
      assert.ok(Math.abs(first.at - first.heads) <= 1, `${mode} view: the fade ends at the pinned headings (${first.at}/${first.heads})`);
      await page.waitForTimeout(300);
    }
    // Rows of a section that is closed go behind the headings.
    await head('open').evaluate((el) => el.click());
    const leaving = await page.evaluate(() => {
      const heads = [...document.querySelectorAll('.chat-shelf-section-head')];
      const layer = document.querySelector('.chat-shelf-leaving');
      layer.style.pointerEvents = 'auto';
      for (const row of layer.children) { row.inert = false; row.style.pointerEvents = 'auto'; row.style.top = '0'; row.style.height = layer.offsetHeight + 'px'; for (const motion of row.getAnimations()) motion.pause(); }
      return { rows: layer.childElementCount, over: heads.filter((el) => { const box = el.getBoundingClientRect(); return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)?.closest('.chat-shelf-section-head') !== el; }).length };
    });
    assert.ok(leaving.rows > 0);
    assert.equal(leaving.over, 0, 'no leaving row covers a heading');
    await page.evaluate(() => { for (const row of document.querySelectorAll('.chat-shelf-leaving > *')) for (const motion of row.getAnimations()) motion.finish(); });
    await page.waitForFunction(() => !document.querySelector('.chat-shelf-leaving'));
    // Opened again, they come out of the heading: each starts at its middle, unseen, at the shared motion.
    const coming = await page.evaluate(() => {
      document.querySelector('.chat-shelf-section-head[data-section="open"]').click();
      const heading = document.querySelector('.chat-shelf-section-head[data-section="open"]').getBoundingClientRect();
      const middle = (box) => box.top + box.height / 2;
      return [...document.querySelectorAll('.chat-shelf-section-rows[data-section="open"] [data-place]')].flatMap((row) => row.getAnimations().filter((one) => one instanceof Animation && !(one instanceof CSSTransition)).map((one) => {
        one.pause();
        one.currentTime = 0;
        const seen = { off: Math.abs(middle(row.getBoundingClientRect()) - middle(heading)), opacity: getComputedStyle(row).opacity, ms: one.effect.getTiming().duration };
        one.finish();
        return seen;
      }));
    });
    assert.ok(coming.length > 0, 'the rows move');
    for (const row of coming) assert.deepEqual({ ...row, off: row.off <= 1 }, { off: true, opacity: '0', ms: 250 }, `out of the heading (${row.off} px off)`);
    await page.waitForTimeout(400);
    if (!touch) {
      // Two fingers on a touchpad: left shows a row's buttons, right hides them, up-down scrolls.
      const wrap = page.locator('.chat-shelf-swipe[data-id="a1"]');
      const state = () => wrap.getAttribute('data-swipe-row');
      // One gesture, sent in one go: on a busy computer the gaps between separate steps would end it.
      const gesture = async (moves) => {
        const left = await wrap.evaluate((el, all) => all.map(([deltaX, deltaY]) => el.querySelector('.chat-shelf-row').dispatchEvent(new WheelEvent('wheel', { deltaX, deltaY, bubbles: true, cancelable: true }))), moves);
        await page.waitForTimeout(400);
        return left;
      };
      const slide = (x) => gesture(Array(6).fill([x, 0]));
      for (const mode of ['section', 'list']) {
        await wrap.hover();
        await slide(8);
        assert.equal(await state(), 'open', mode);
        const buttons = await wrap.locator('.chat-shelf-swipe-btn').evaluateAll((all) => all.map((el) => { const box = el.getBoundingClientRect(); return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)?.closest('.chat-shelf-swipe-btn') === el; }));
        assert.ok(buttons.length > 1 && buttons.every(Boolean), 'every button is in reach');
        const before = await page.evaluate(() => calls.filter((call) => call.method !== 'GET').length);
        await slide(200);
        assert.equal(await state(), 'open', 'a long swipe stays open');
        assert.equal(await page.evaluate(() => calls.filter((call) => call.method !== 'GET').length), before, 'and presses nothing');
        await slide(-8);
        assert.equal(await state(), 'closed');
        for (let n = 0; n < 6; n += 1) await page.mouse.wheel(1, 60);
        await page.waitForTimeout(400);
        assert.equal(await state(), 'closed');
        assert.ok(await top() > 100, 'an up-down move scrolls');
        // A notch of a mouse wheel is left to the browser.
        assert.equal(await page.evaluate(() => new Promise((resolve) => setTimeout(() => { const event = new WheelEvent('wheel', { deltaY: 100, bubbles: true, cancelable: true }); document.querySelector('.chat-shelf-row').dispatchEvent(event); resolve(event.defaultPrevented); }, 200))), false);
        await page.waitForTimeout(200);
        // What began sideways never scrolls, what began up-down never moves a row.
        await page.evaluate(() => { document.querySelector('.chat-shelf-list').scrollTop = 0; });
        assert.deepEqual(await gesture([[8, 3], [8, 6], [2, 30], [2, 30]]), [false, false, false, false], 'the browser scrolls for none of it');
        assert.deepEqual([await state(), await top()], ['open', 0], mode);
        await slide(-8);
        assert.deepEqual((await gesture([[3, 7], [6, 30], [60, 30], [60, 20]])).slice(2), [true, true], 'the rest is left to the browser to scroll');
        assert.equal(await state(), 'closed');
        assert.ok(await top() > 20, mode);
        await page.evaluate(() => { document.querySelector('.chat-shelf-list').scrollTop = 0; });
        await page.locator('.chat-shelf-mode').click();
        await page.waitForTimeout(200);
      }
    }
    if (touch) {
      const cdp = await context.newCDPSession(page);
      const wrap = page.locator('.chat-shelf-swipe[data-id="a1"]');
      const state = () => wrap.getAttribute('data-swipe-row');
      const writes = () => page.evaluate(() => calls.filter((call) => call.method !== 'GET').length);
      const drag = async (x, moves, y) => {
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
        for (const [dx, dy = 0] of moves) { await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x + dx, y: y + dy }] }); await page.waitForTimeout(16); }
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
        await page.waitForTimeout(350);
      };
      const box = await wrap.boundingBox();
      const y = box.y + box.height / 2, right = box.x + box.width;
      const width = await wrap.evaluate((el) => parseFloat(getComputedStyle(el).getPropertyValue('--actions-w')));
      assert.equal(width, 216);
      const before = await writes();
      // Past the buttons, a little back, and let go before Settle lights up: the buttons stay.
      await drag(right - 20, [[-60], [-150], [-width - 20], [-width - 12]], y);
      assert.equal(await state(), 'open');
      assert.equal(await wrap.evaluate((el) => el.style.getPropertyValue('--swipe-x')), -width + 'px');
      // A drag that begins on a button moves the row and does not press the button.
      await drag(right - 30, [[-6], [-14], [-18]], y);
      assert.equal(await state(), 'open');
      assert.equal(await wrap.locator('.is-armed').count(), 0);
      await drag(right - 30, [[40], [120]], y);
      assert.equal(await state(), 'closed');
      assert.equal(await writes(), before, 'nothing was pressed');
      // Steeper than 45 degrees scrolls and moves no row; flatter moves the row and never scrolls.
      await drag(right - 60, [[-20, -26], [-60, -90], [-140, -120]], y);
      assert.equal(await state(), 'closed');
      assert.ok(await top() > 40);
      // The flick's own momentum ends first.
      for (let was = -1; was !== await top();) { was = await top(); await page.waitForTimeout(150); }
      await page.evaluate(() => { document.querySelector('.chat-shelf-list').scrollTop = 0; });
      await page.waitForTimeout(150);
      assert.equal(await top(), 0, 'the list stands still');
      await drag(right - 20, [[-26, -20], [-90, -60], [-150, -160]], y);
      assert.deepEqual([await state(), await top()], ['open', 0]);
      // From the buttons on to Settle, beginning on top of them.
      await drag(right - 100, [[-12], [-30], [-60]], y);
      await page.waitForFunction(() => rows.find((row) => row.id === 'a1').settled === true);
      assert.equal(await writes(), before + 1);
      await page.evaluate(() => { rows.find((row) => row.id === 'a1').settled = false; document.querySelector('.chat-shelf-backdrop').click(); });
      await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
      await page.evaluate(() => openIt());
      await page.waitForFunction(() => document.querySelector('[data-section="open"] .chat-shelf-section-count')?.textContent === '73');
    }
    await press(head('open'), { hold: true });
    const all = page.locator('.session-menu .popover-item');
    assert.deepEqual(await all.allInnerTexts(), ['Settle all', 'Archive all']);
    assert.equal(await head('open').getAttribute('aria-expanded'), 'true', 'the long press does not close the section');
    if (process.env.SHELF_SHOTS) await page.screenshot({ path: `${process.env.SHELF_SHOTS}/heading-${touch ? 'phone' : 'desktop'}.png` });
    await press(all.first());
    assert.equal(await all.first().innerText(), 'Settle 73?');
    await press(all.first());
    await page.waitForFunction(() => document.querySelector('[data-section="settled"] .chat-shelf-section-count')?.textContent === '73' && !document.querySelector('.chat-shelf-section-head[data-section="open"]'));
    await page.waitForFunction(() => rows.filter((row) => row.settled).length === 73);
    assert.equal(await page.evaluate(() => rows.find((row) => row.id === 'g1').settled), undefined, 'an agent that is not shown keeps its sessions');
    assert.deepEqual(await page.evaluate(() => calls.find((call) => call.url === '/sessions/group').body), { action: 'settle', group: 'open', without: ['gamma'], skip: [] });
    // And back.
    await page.waitForTimeout(800);
    await press(head('settled'), { hold: true });
    assert.deepEqual(await all.allInnerTexts(), ['Un-settle all', 'Archive all']);
    await page.keyboard.press('Escape');

    // With one agent there is nothing to choose: no list, and + starts a session at once.
    await page.evaluate(() => { document.querySelector('.chat-shelf-backdrop').click(); agentList = agentList.slice(1, 2); saved = { order: ['beta'], starred: [], revision: 9 }; });
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(async () => { await sidebar.loadAgentSidebar(agentList, (colour) => colour); openIt(); });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-title')?.textContent === 'Sessions');
    assert.equal(await page.locator('.chat-shelf-filter').count(), 0);
    await page.waitForFunction(() => getComputedStyle(document.querySelector('.chat-shelf')).transform === 'none');
    await press(plus);
    await page.waitForFunction(() => started.join() === 'beta');
    assert.equal(await page.locator('.popover').count(), 0);
    // The list view with nothing active says where the settled ones are.
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(() => { rows = [{ ...rows.find((row) => row.agent_id === 'beta'), run_status: null, status: 'active', settled: true }]; localStorage.setItem('v3:sessions-mode', 'list'); openIt(); });
    await page.waitForFunction(() => document.querySelector('.chat-shelf-status')?.textContent.startsWith('No active sessions. Settled'));
    assert.equal(await page.locator('.chat-shelf-section-head').count(), 0);

    // Agents made elsewhere after the page loaded: each tick is its own, also while they have no sessions.
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(async () => {
      localStorage.setItem('v3:sessions-mode', 'section');
      window.agent = (id, name) => ({ id, name, avatar_color: '#15803D' });
      window.chat = (id, agent_id, at) => ({ id, title: id, agent_id, status: 'active', last_active_at: at, metadata_revision: 1 });
      agentList = [agent('alpha', 'Alpha'), agent('beta', 'Beta')];
      saved = { order: ['alpha', 'beta'], starred: ['alpha', 'beta'], hide_unstarred: false, revision: 50 };
      await sidebar.loadAgentSidebar(agentList, (colour) => colour);
      rows = [chat('a1', 'alpha', 300), chat('b1', 'beta', 200)];
      agentList = [...agentList, agent('one', 'Check one'), agent('two', 'Check two')];
      openIt();
    });
    await rowsAre(['a1', 'b1']);
    await press(heading);
    await item('Check two').waitFor();
    assert.equal(await ticked(), 'true,true,true,true', 'while nothing is unticked a new agent comes ticked');
    await press(tick('one'));
    await press(tick('two'));
    assert.equal(await ticked(), 'true,true,false,false');
    await press(tick('one'));
    assert.equal(await ticked(), 'true,true,true,false', 'a tick changes no other');
    await press(tick('alpha'));
    await rowsAre(['b1']);
    // While the list is open a new agent joins it by itself, unticked, and its session stays away.
    await page.evaluate(() => { rows.push(chat('f1', 'fresh', 400)); agentList = [...agentList, agent('fresh', 'Fresh')]; });
    await item('Fresh').waitFor();
    assert.equal(await ticked(), 'false,true,true,false,false');
    await rowsAre(['b1']);
    await press(tick('fresh'));
    await rowsAre(['f1', 'b1']);
    await press(tick('fresh'));
    await rowsAre(['b1']);
    // Another tab saved meanwhile: its order is taken over and this tab's tick still counts.
    await page.evaluate(() => { saved = { ...saved, order: ['beta', 'alpha', 'one', 'two', 'fresh'], revision: 90 }; });
    await press(tick('alpha'));
    await page.waitForFunction(() => saved.revision === 91 && saved.order[0] === 'beta' && saved.shelf_shown.includes('alpha') && saved.shelf_hidden.join() === 'two,fresh');
    await rowsAre(['a1', 'b1']);
    // An agent that is gone leaves the list.
    await page.evaluate(() => { agentList = agentList.filter(({ id }) => id !== 'two'); });
    await item('Check two').waitFor({ state: 'detached' });
    await page.keyboard.press('Escape');
    await closed();
    // A session of an agent made while the shelf was closed never shows, not even for a moment.
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.chat-shelf'));
    await page.evaluate(() => {
      rows.push(chat('l1', 'later', 500));
      const late = agentList = [...agentList, agent('later', 'Later')];
      window.flashed = false;
      new MutationObserver(() => { if (document.querySelector('.chat-shelf-row[data-id="l1"]')) flashed = true; }).observe(document.body, { childList: true, subtree: true });
      // The agents answer after the sessions.
      openShelfSlow(late);
    });
    await page.waitForFunction(() => calls.length && document.querySelectorAll('.chat-shelf-row').length === 2);
    await page.waitForTimeout(700);
    await rowsAre(['a1', 'b1']);
    assert.equal(await page.evaluate(() => flashed), false);
    await press(heading);
    await item('Later').waitFor();
    assert.equal(await tick('later').getAttribute('aria-checked'), 'false');
    // The next chat to open fetches the shelf ahead; its older agent list takes nothing from the sidebar.
    const kept = await page.evaluate(async () => {
      const { prefetchShelf } = await import('/web/chat/session/shelf.js');
      sidebar.syncAgentSidebar([...agentList, agent('newest', 'Newest')]);
      await prefetchShelf({ agentId: 'alpha', request, agents: async () => ({ agents: agentList }) });
      return sidebar.agentSidebar().order;
    });
    assert.ok(kept.includes('newest'), 'the agent just made stays: ' + kept);
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('PASS session shelf with several agents: starred only until ticked, order shared with the sidebar, one agent alone, changes shown at once and taken back, whole sections, top of the list after a view change');
} finally {
  await browser.close();
  server.close();
}
