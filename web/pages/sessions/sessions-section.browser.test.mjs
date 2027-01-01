// The Sessions page in section mode (the default): full-width section header rows with counts,
// Main Chats above them, the left mark column, sticky headers, sorting inside each section,
// search that brings a matching child's parent in as a dimmed context row, the ignored FLAG
// dismissal, the hidden view selector, and the saved mode shared with the shelf.

const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const server = http.createServer(async (req, res) => {
  try {
    const file = path.resolve(root, '.' + new URL(req.url, 'http://localhost').pathname);
    if (!file.startsWith(root + '/')) throw Error('bad');
    const data = await fs.readFile(file);
    res.setHeader('content-type', file.endsWith('.js') ? 'text/javascript' : file.endsWith('.css') ? 'text/css' : 'text/html');
    res.end(data);
  } catch {
    res.statusCode = 404;
    res.end('Not found');
  }
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
let browser;
try {
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 1200, height: 850 } });
  const errors = [];
  page.on('pageerror', (e) => { errors.push(e.message); console.error('pageerror: ' + e.message); });
  await page.goto('http://127.0.0.1:' + server.address().port + '/web/pages/sessions/sessions.html');
  const mount = () => page.evaluate(async () => {
    document.body.innerHTML = '<div id="tab-agents" class="active"><section id="sessions-section" style="height:700px;display:flex;flex-direction:column"></section></div>';
    const style = document.createElement('link');
    style.rel = 'stylesheet';
    style.href = '/web/pages/sessions/sessions.css';
    document.head.append(style);
    const host = document.getElementById('sessions-section');
    host.innerHTML = await (await fetch('/web/pages/sessions/sessions.html')).text();
    if (!window.rows) {
      window.rows = [
        { id: 'main2', title: 'Second Main', main_chat: true, agent_id: 'one', status: 'active', last_active_at: 60, metadata_revision: 1, message_count: 0 },
        { id: 'main1', title: 'Main coordinator', main_chat: true, agent_id: 'one', status: 'active', last_active_at: 50, metadata_revision: 1, message_count: 0 },
        { id: 'mainArch', title: 'Archived Main', main_chat: true, agent_id: 'one', status: 'archived', last_active_at: 100, metadata_revision: 1, message_count: 0 },
        { id: 'err', title: 'Error chat', agent_id: 'one', status: 'active', flag: 'error', flag_set_at: 900, last_active_at: 40, metadata_revision: 1, message_count: 0 },
        { id: 'dismissed', title: 'Dismissed error', agent_id: 'one', status: 'active', flag: 'error', flag_dismissed: true, flag_set_at: 900, last_active_at: 35, metadata_revision: 1, message_count: 0 },
        { id: 'open', title: 'Open chat', agent_id: 'one', status: 'active', last_active_at: 30, metadata_revision: 3, message_count: 0 },
        { id: 'other', title: 'Other agent chat', agent_id: 'two', status: 'active', last_active_at: 45, metadata_revision: 1, message_count: 0 },
        { id: 'parent', title: 'Parent chat', agent_id: 'one', status: 'active', last_active_at: 28, metadata_revision: 1, message_count: 0 },
        { id: 'child', title: 'Child task', parent_session_id: 'parent', agent_id: 'one', status: 'active', last_active_at: 27, metadata_revision: 1, message_count: 0 },
        { id: 'open2', title: 'Pinned open', agent_id: 'one', status: 'active', pinned: true, last_active_at: 25, metadata_revision: 2, message_count: 0 },
        { id: 'work', title: 'Working chat', agent_id: 'one', status: 'active', run_status: 'running', run_started_at: 950, last_active_at: 20, metadata_revision: 1, message_count: 0 },
        { id: 'wchild', title: 'Working sub item', parent_session_id: 'work', agent_id: 'one', status: 'active', last_active_at: 18, metadata_revision: 1, message_count: 0 },
        { id: 'wait', title: 'Waiting chat', agent_id: 'one', status: 'active', flag: 'waiting', flag_set_at: 900, last_active_at: 15, metadata_revision: 1, message_count: 0 },
        { id: 'set', title: 'Settled chat', agent_id: 'one', status: 'active', settled: true, last_active_at: 10, metadata_revision: 2, message_count: 0 },
        { id: 'shared', title: 'Shared chat', agent_id: 'one', status: 'active', shared: true, last_active_at: 8, metadata_revision: 1, message_count: 0 },
        { id: 'arch', title: 'Archived chat', agent_id: 'one', status: 'archived', last_active_at: 5, metadata_revision: 4, message_count: 0 },
      ];
      window.writes = [];
      window.requests = [];
      window.request = async (url, method = 'GET', body) => {
        window.requests.push({ url, method, body });
        const parsed = new URL(url, location.origin);
        if (url.startsWith('/sessions/stats')) {
          const status = parsed.searchParams.get('status');
          return { sessions: window.rows.filter((r) => r.status === status).map((r) => ({ ...r })), next_offset: null, flags: [{ key: 'error', label: 'Error', tone: 'danger' }, { key: 'waiting', label: 'Waiting', tone: 'neutral' }] };
        }
        if (url === '/sessions/group') {
          window.writes.push({ method, path: url, body });
          for (const row of window.rows) if (row.flag === 'waiting' && row.status === 'active') row.settled = true;
          return { changed: 1, failed: [], more: false };
        }
        if (url.startsWith('/sessions/search')) return { results: [], continuation: null };
        const match = parsed.pathname.match(/^\/sessions\/([^/]+)(?:\/(archive|unarchive))?$/);
        if (match && method !== 'GET') {
          const row = window.rows.find((r) => r.id === decodeURIComponent(match[1]));
          window.writes.push({ id: row?.id, method, path: parsed.pathname, body: body && structuredClone(body) });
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
          row.metadata_revision = (row.metadata_revision || 0) + 1;
          return { session: structuredClone(row) };
        }
        throw Error('Unexpected ' + url);
      };
    }
    const { mountSessions } = await import('/web/pages/sessions/js/sessions-page.js');
    window.fixture = { host, controller: mountSessions(host, { request: window.request, userId: 'fixture', roster: [{ id: 'one', name: 'Agent One', avatar_color: '#B91C1C' }, { id: 'two', name: 'Agent Two', avatar_color: '#15803D' }], getSessionId: () => null, open: () => {}, changed: () => {} }) };
    await new Promise((r) => setTimeout(r, 500));
  });
  await page.evaluate(() => localStorage.clear());
  await mount();
  const headInfo = () => page.locator('#sessions-table-body .sess-section-head').evaluateAll((heads) => heads.map((h) => ({ key: h.dataset.section, label: h.querySelector('.sess-section-name').textContent, count: h.querySelector('.sess-section-count').textContent, expanded: h.getAttribute('aria-expanded'), aria: h.getAttribute('aria-label') })));
  const sectionKeys = () => page.locator('#sessions-table-body tr[data-section]').evaluateAll((rows) => rows.map((r) => r.dataset.section));
  const bodyIds = () => page.locator('#sessions-table-body tr[data-session-id]').evaluateAll((rows) => rows.map((r) => r.dataset.sessionId));
  const sectionOf = (id) => page.evaluate((id) => {
    let el = document.querySelector(`#sessions-table-body tr[data-session-id="${id}"]`);
    if (!el) return null;
    while (el && !el.dataset.section) el = el.previousElementSibling;
    return el ? el.dataset.section : 'main';
  }, id);
  const head = (key) => page.locator(`#sessions-table-body .sess-section-head[data-section="${key}"]`);
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6);
  // A section opened lets its rows come out of its heading; closed, the headings below move up in the shorter time.
  const moved = (key) => page.evaluate((key) => {
    document.querySelector(`#sessions-table-body .sess-section-head[data-section="${key}"]`).click();
    return [...document.querySelectorAll('#sessions-table-body [data-place]')].flatMap((el) => el.getAnimations().filter((one) => !(one instanceof CSSTransition)).map((one) => {
      const seen = [el.dataset.place, one.effect.getTiming().duration, one.effect.getKeyframes()[0].opacity ?? null];
      one.finish();
      return seen;
    }));
  }, key);
  const closing = await moved('open');
  assert.ok(closing.length > 0 && closing.every(([place, ms, opacity]) => place.startsWith('section:') && ms === 200 && opacity === null), JSON.stringify(closing));
  const opening = await moved('open');
  for (const id of ['open', 'open2', 'other', 'parent', 'shared']) assert.deepEqual(opening.find(([place]) => place === id), [id, 250, '0'], JSON.stringify(opening));
  // Section mode is the default: the toggle shows it and the Active/Archived/All selector is hidden.
  assert.equal(await page.evaluate(() => localStorage.getItem('v3:sessions-mode')), null);
  const toggle = page.locator('#sessions-mode-toggle');
  assert.equal(await toggle.getAttribute('aria-pressed'), 'true');
  assert.equal(await toggle.getAttribute('title'), 'Section view — switch to list view');
  assert.match(await toggle.innerHTML(), /<svg/);
  assert.equal(await page.locator('[data-sessions-footer-view="archived"]').evaluate((el) => el.hidden), true, 'view choices are hidden in section mode');
  assert.equal(await page.locator('.sessions-view-option').first().evaluate((el) => el.hidden), true);
  // The six sections, in fixed order, with top-level counts.
  assert.deepEqual(await headInfo(), [
    { key: 'needs_input', label: 'Needs input', count: '2', expanded: 'true', aria: 'Needs input, 2 sessions' },
    { key: 'open', label: 'Open', count: '5', expanded: 'true', aria: 'Open, 5 sessions' },
    { key: 'working', label: 'Working', count: '1', expanded: 'false', aria: 'Working, 1 session' },
    { key: 'waiting', label: 'Waiting', count: '1', expanded: 'false', aria: 'Waiting, 1 session' },
    { key: 'settled', label: 'Settled', count: '1', expanded: 'false', aria: 'Settled, 1 session' },
    { key: 'archived', label: 'Archived', count: '2', expanded: 'false', aria: 'Archived, 2 sessions' },
  ]);
  const headerRow = await page.evaluate(() => {
    const cols = document.querySelectorAll('#sessions-table thead th').length;
    const row = document.querySelector('#sessions-table-body tr[data-section]');
    const th = row.firstElementChild;
    const button = th.querySelector('.sess-section-head');
    return { cols, colspan: Number(th.getAttribute('colspan')), scope: th.getAttribute('scope'), tag: th.tagName, button: button.tagName, role: th.getAttribute('role') };
  });
  assert.equal(headerRow.tag, 'TH');
  assert.equal(headerRow.scope, 'colgroup');
  assert.equal(headerRow.colspan, headerRow.cols, 'the header spans every column');
  assert.equal(headerRow.button, 'BUTTON');
  // Main Chats lead, active only and newest first; an archived Main Chat stays in Archived.
  assert.deepEqual(await bodyIds(), ['main2', 'main1', 'err', 'dismissed', 'open2', 'other', 'open', 'parent', 'shared']);
  assert.equal(await sectionOf('main2'), 'main');
  assert.equal(await sectionOf('main1'), 'main');
  assert.equal(await page.locator('tr[data-session-id="main2"] .session-row-agent-main').count(), 1);
  assert.equal(await page.locator('tr[data-session-id="main2"] td.col-marks .sess-mark').count(), 0, 'a Main Chat has no marks');
  assert.equal(await page.locator('tr[data-session-id="main2"] td.col-marks').innerText(), '');
  // The mark column sits before the checkbox and holds both squares; a shared chat has none.
  const openCells = await page.locator('tr[data-session-id="open"] td').evaluateAll((tds) => tds.slice(0, 3).map((td) => td.className));
  assert.deepEqual(openCells, ['col-marks', 'col-check', 'col-title']);
  assert.deepEqual(await page.locator('tr[data-session-id="open"] td.col-marks .sess-mark').evaluateAll((marks) => marks.map((m) => [m.dataset.mark, m.getAttribute('aria-label'), m.getAttribute('aria-pressed')])), [
    ['settle', 'Settle session', 'false'],
    ['archive', 'Archive session', 'false'],
  ]);
  assert.equal(await page.locator('tr[data-session-id="shared"] td.col-marks .sess-mark').count(), 0, 'a shared chat has no marks');
  const sticky = await page.evaluate(() => {
    const thMarks = document.querySelector('#sessions-table thead th.col-marks');
    const thCheck = document.querySelector('#sessions-table thead th.col-check');
    const tdMarks = document.querySelector('#sessions-table tbody td.col-marks');
    return { marksLeft: getComputedStyle(thMarks).left, checkLeft: getComputedStyle(thCheck).left, marksPos: getComputedStyle(tdMarks).position, marksZ: Number(getComputedStyle(thMarks).zIndex) };
  });
  assert.equal(sticky.marksLeft, '0px');
  assert.equal(sticky.checkLeft, '34px');
  assert.equal(sticky.marksPos, 'sticky');
  assert.ok(sticky.marksZ >= 3, 'the header cell stacks above the body marks ' + sticky.marksZ);
  // Every section header sticks, at the top once scrolled past and at the bottom until reached.
  const stick = await page.evaluate(() => {
    const info = (key) => {
      const th = document.querySelector(`#sessions-table-body tr[data-section="${key}"] th`);
      return { top: th.style.getPropertyValue('--sec-top') !== '', bottom: th.style.getPropertyValue('--sec-bottom') !== '', position: getComputedStyle(th).position };
    };
    return { needs: info('needs_input'), open: info('open'), working: info('working'), archived: info('archived') };
  });
  for (const key of ['needs', 'open', 'working', 'archived']) assert.deepEqual(stick[key], { top: true, bottom: true, position: 'sticky' }, key);
  // Children stay hidden under a collapsed parent, and expanded ones nest under it.
  assert.equal(await page.locator('tr[data-session-id="child"]').count(), 0);
  // Settling moves the row into Settled; the settle mark on a settled row is active.
  await page.locator('tr[data-session-id="open"] td.col-marks [data-mark="settle"]').click();
  await page.waitForFunction(() => window.writes.some((w) => w.id === 'open' && w.method === 'PATCH' && w.body.settled === true));
  const settleWrite = await page.evaluate(() => window.writes.find((w) => w.id === 'open' && w.method === 'PATCH'));
  assert.equal(settleWrite.body.expected_revision, 3);
  await page.waitForFunction(() => !document.querySelector('#sessions-table-body tr[data-session-id="open"]'));
  let heads = await headInfo();
  assert.equal(heads.find((h) => h.key === 'open').count, '4');
  assert.equal(heads.find((h) => h.key === 'settled').count, '2');
  await head('settled').click();
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="open"]'));
  assert.equal(await sectionOf('open'), 'settled');
  assert.equal(await page.locator('tr[data-session-id="open"] td.col-marks [data-mark="settle"]').getAttribute('aria-label'), 'Un-settle session');
  assert.equal(await page.locator('tr[data-session-id="open"] td.col-marks [data-mark="settle"]').evaluate((m) => m.classList.contains('is-active')), true);
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem('v3:sessions-open-sections'))), ['needs_input', 'open', 'settled']);
  await page.locator('tr[data-session-id="open"] td.col-marks [data-mark="settle"]').click();
  await page.waitForFunction(() => window.writes.some((w) => w.id === 'open' && w.method === 'PATCH' && w.body.settled === false));
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="open"]') && !document.querySelector('#sessions-table-body tr[data-session-id="open"]').classList.contains('sess-context-row'));
  assert.equal(await sectionOf('open'), 'open');
  heads = await headInfo();
  assert.equal(heads.find((h) => h.key === 'open').count, '5');
  assert.equal(heads.find((h) => h.key === 'settled').count, '1');
  // Archive asks twice in the mark column; un-archive acts on one press.
  const archiveMark = page.locator('tr[data-session-id="open2"] td.col-marks [data-mark="archive"]');
  await archiveMark.click();
  assert.equal(await archiveMark.evaluate((m) => m.classList.contains('is-armed')), true);
  assert.equal(await archiveMark.getAttribute('aria-label'), 'Confirm archive session');
  assert.equal(await archiveMark.getAttribute('title'), 'Archive?');
  assert.equal(await page.evaluate(() => window.writes.some((w) => w.id === 'open2')), false, 'one press does not archive');
  await archiveMark.click();
  await page.waitForFunction(() => window.writes.some((w) => w.id === 'open2' && w.method === 'POST' && w.path === '/sessions/open2/archive'));
  await page.waitForFunction(() => !document.querySelector('#sessions-table-body tr[data-session-id="open2"]'));
  heads = await headInfo();
  assert.equal(heads.find((h) => h.key === 'open').count, '4');
  assert.equal(heads.find((h) => h.key === 'archived').count, '3');
  await head('archived').click();
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="open2"]'));
  assert.equal(await sectionOf('open2'), 'archived');
  assert.equal(await page.locator('tr[data-session-id="open2"] td.col-marks [data-mark="archive"]').getAttribute('aria-label'), 'Un-archive session');
  assert.equal(await page.locator('tr[data-session-id="open2"] td.col-marks [data-mark="archive"]').evaluate((m) => m.classList.contains('is-active')), true);
  await page.locator('tr[data-session-id="open2"] td.col-marks [data-mark="archive"]').click();
  await page.waitForFunction(() => window.writes.some((w) => w.id === 'open2' && w.method === 'POST' && w.path === '/sessions/open2/unarchive'));
  await page.waitForFunction(() => {
    let el = document.querySelector('#sessions-table-body tr[data-session-id="open2"]');
    while (el && !el.dataset.section) el = el.previousElementSibling;
    return el?.dataset.section === 'open';
  });
  heads = await headInfo();
  assert.equal(heads.find((h) => h.key === 'archived').count, '2');
  assert.equal(heads.find((h) => h.key === 'open').count, '5');
  // A search that matches a child brings its parent in as a dimmed context row, expanded.
  const search = page.locator('#sessions-search-input');
  await search.fill('Child task');
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="child"]'));
  assert.deepEqual(await sectionKeys(), ['open']);
  assert.deepEqual(await headInfo(), [{ key: 'open', label: 'Open', count: '1', expanded: 'true', aria: 'Open, 1 session' }]);
  assert.deepEqual(await bodyIds(), ['parent', 'child']);
  assert.equal(await page.locator('tr[data-session-id="parent"]').evaluate((tr) => tr.classList.contains('sess-context-row')), true, 'the context parent is dimmed');
  assert.equal(await page.locator('tr[data-session-id="child"]').evaluate((tr) => tr.classList.contains('sess-context-row')), false);
  assert.equal(await page.locator('tr[data-session-id="parent"] .sess-title-agent-toggle').getAttribute('aria-expanded'), 'true');
  assert.equal(await page.locator('tr[data-session-id="child"] .sess-child-role-icon').count(), 1, 'the matching child is nested under its parent');
  await search.fill('');
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6 && document.querySelector('#sessions-table-body tr[data-session-id="main2"]'));
  assert.equal(await page.locator('tr[data-session-id="child"]').count(), 0, 'the remembered collapsed state is untouched by the context search');
  assert.equal(await page.locator('tr[data-session-id="parent"]').evaluate((tr) => tr.classList.contains('sess-context-row')), false);
  // A parent match is an ordinary row; its non-matching child stays hidden.
  await search.fill('Parent chat');
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="parent"]') && !document.querySelector('#sessions-table-body tr[data-session-id="main2"]'));
  assert.equal(await page.locator('tr[data-session-id="parent"]').evaluate((tr) => tr.classList.contains('sess-context-row')), false);
  assert.equal(await page.locator('tr[data-session-id="child"]').count(), 0);
  await search.fill('');
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6);
  // A match in a closed section opens that section while searching; clearing restores the saved state.
  assert.equal(await head('working').getAttribute('aria-expanded'), 'false');
  await search.fill('Working sub item');
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="wchild"]'));
  assert.deepEqual(await sectionKeys(), ['working']);
  assert.deepEqual(await headInfo(), [{ key: 'working', label: 'Working', count: '1', expanded: 'true', aria: 'Working, 1 session' }]);
  assert.deepEqual(await bodyIds(), ['work', 'wchild']);
  assert.equal(await page.locator('tr[data-session-id="work"]').evaluate((tr) => tr.classList.contains('sess-context-row')), true);
  // Collapsing a section while searching is temporary and never changes the saved open state.
  await head('working').click();
  await page.waitForFunction(() => !document.querySelector('#sessions-table-body tr[data-session-id="wchild"]'));
  assert.equal(await head('working').getAttribute('aria-expanded'), 'false');
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem('v3:sessions-open-sections'))), ['needs_input', 'open', 'settled', 'archived']);
  await head('working').click();
  await page.waitForFunction(() => document.querySelector('#sessions-table-body tr[data-session-id="wchild"]'));
  await search.fill('');
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6 && document.querySelector('#sessions-table-body tr[data-session-id="main2"]'));
  assert.equal(await head('working').getAttribute('aria-expanded'), 'false', 'the saved closed state returns after clearing the search');
  assert.equal(await page.locator('tr[data-session-id="wchild"]').count(), 0);
  // The FLAG filter ignores dismissal in section mode and keeps the dismissed row's chip.
  // (The chip itself is still a pending V3 control in the shipped footer, so enable it here.)
  await page.evaluate(() => { for (const b of document.querySelectorAll('[data-sessions-footer-flag]')) b.disabled = false; });
  await page.locator('[data-sessions-footer-flag]').first().click();
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 2);
  assert.deepEqual(await headInfo(), [
    { key: 'needs_input', label: 'Needs input', count: '2', expanded: 'true', aria: 'Needs input, 2 sessions' },
    { key: 'waiting', label: 'Waiting', count: '1', expanded: 'true', aria: 'Waiting, 1 session' },
  ]);
  assert.equal(await page.locator('tr[data-session-id="wait"]').count(), 1, 'the matched closed section opens while the flag filter is on');
  assert.equal(await page.locator('tr[data-session-id="dismissed"] .srow-flag').innerText(), 'Error');
  assert.equal(await page.locator('tr[data-session-id="dismissed"] .srow-flag').isVisible(), true);
  await page.locator('[data-sessions-footer-flag]').first().click();
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6);
  // Sorting works inside each section; the section order and Main Chats stay fixed.
  await page.locator('th[data-sort-key="title"]').click();
  await page.locator('th[data-sort-key="title"]').click();
  await page.waitForFunction(() => document.querySelector('th[data-sort-key="title"]').getAttribute('aria-sort') === 'ascending');
  assert.deepEqual(await sectionKeys(), ['needs_input', 'open', 'working', 'waiting', 'settled', 'archived']);
  assert.deepEqual(await bodyIds(), ['main2', 'main1', 'dismissed', 'err', 'open2', 'open', 'other', 'parent', 'shared', 'set', 'arch', 'mainArch']);
  await page.locator('th[data-sort-key="title"]').click();
  await page.waitForFunction(() => document.querySelector('th[data-sort-key="title"]').getAttribute('aria-sort') === 'none');
  assert.deepEqual(await bodyIds(), ['main2', 'main1', 'err', 'dismissed', 'open2', 'other', 'open', 'parent', 'shared', 'set', 'mainArch', 'arch']);
  // The mode toggle saves list mode, brings the view selector back and lists active rows only.
  await toggle.click();
  await page.waitForFunction(() => !document.querySelector('#sessions-table-body tr[data-section]') && document.querySelector('#sessions-table-body tr[data-session-id="open"]'));
  assert.equal(await page.evaluate(() => localStorage.getItem('v3:sessions-mode')), 'list');
  assert.equal(await toggle.getAttribute('aria-pressed'), 'false');
  assert.equal(await toggle.getAttribute('title'), 'List view — switch to section view');
  assert.equal(await page.locator('[data-sessions-footer-view="archived"]').evaluate((el) => el.hidden), false);
  assert.equal(await page.locator('#sessions-table-body tr[data-session-id="arch"]').count(), 0, 'the saved active view is used in list mode');
  assert.equal(await page.locator('#sessions-table-body tr[data-session-id="main2"] td.col-marks .sess-mark').count(), 0);
  await toggle.click();
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6);
  assert.equal(await page.evaluate(() => localStorage.getItem('v3:sessions-mode')), 'section');
  assert.equal(await page.locator('[data-sessions-footer-view="archived"]').evaluate((el) => el.hidden), true);
  // The open sections and mode survive a remount, and another surface's mode change reloads this page.
  await page.evaluate(() => window.fixture.controller.destroy());
  await mount();
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6);
  assert.equal(await head('settled').getAttribute('aria-expanded'), 'true', 'the saved open section is restored');
  assert.equal(await head('archived').getAttribute('aria-expanded'), 'true');
  assert.equal(await page.locator('#sessions-table-body tr[data-session-id="set"]').count(), 1);
  await page.evaluate(async () => {
    const { writeMode } = await import('/web/chat/session/sections.js');
    writeMode('list');
  });
  await page.waitForFunction(() => !document.querySelector('#sessions-table-body tr[data-section]') && document.querySelector('#sessions-table-body tr[data-session-id="open"]'));
  assert.equal(await toggle.getAttribute('aria-pressed'), 'false');
  await page.evaluate(async () => {
    const { writeMode } = await import('/web/chat/session/sections.js');
    writeMode('section');
  });
  await page.waitForFunction(() => document.querySelectorAll('#sessions-table-body tr[data-section]').length === 6);
  // An archived row accepts the settle mark and stays in Archived; un-archiving returns it to Settled.
  await page.locator('tr[data-session-id="arch"] td.col-marks [data-mark="settle"]').click();
  await page.waitForFunction(() => window.writes.some((w) => w.id === 'arch' && w.method === 'PATCH' && w.body?.settled === true));
  await page.waitForFunction(() => document.querySelector('tr[data-session-id="arch"] td.col-marks [data-mark="settle"]')?.classList.contains('is-active'));
  assert.equal(await sectionOf('arch'), 'archived', 'settling an archived row keeps it in Archived');
  let finalHeads = await headInfo();
  assert.equal(finalHeads.find((h) => h.key === 'archived').count, '2');
  assert.equal(finalHeads.find((h) => h.key === 'settled').count, '1');
  await page.locator('tr[data-session-id="arch"] td.col-marks [data-mark="archive"]').click();
  await page.waitForFunction(() => window.writes.some((w) => w.id === 'arch' && w.method === 'POST' && w.path === '/sessions/arch/unarchive'));
  await page.waitForFunction(() => {
    let el = document.querySelector('#sessions-table-body tr[data-session-id="arch"]');
    while (el && !el.dataset.section) el = el.previousElementSibling;
    return el?.dataset.section === 'settled';
  });
  finalHeads = await headInfo();
  assert.equal(finalHeads.find((h) => h.key === 'archived').count, '1');
  assert.equal(finalHeads.find((h) => h.key === 'settled').count, '2');
  assert.equal(await page.locator('tr[data-session-id="arch"] td.col-marks [data-mark="settle"]').evaluate((m) => m.classList.contains('is-active')), true);
  await page.evaluate(() => window.fixture.controller.destroy());
  // The other view shows at once, before anything is read, and from its top.
  await page.evaluate(() => {
    localStorage.clear();
    for (let n = 0; n < 60; n += 1) window.rows.push({ id: 'many' + n, title: 'Many ' + n, agent_id: 'one', status: 'active', last_active_at: 4, metadata_revision: 1, message_count: 0 });
  });
  await mount();
  await page.waitForFunction(() => Number(document.querySelector('.sess-section-head[data-section="open"] .sess-section-count')?.textContent) >= 60);
  await page.waitForTimeout(300);
  await page.evaluate(() => { document.getElementById('sessions-table-wrap').scrollTop = 700; });
  await page.waitForTimeout(100);
  const switched = await page.evaluate(() => {
    document.getElementById('sessions-mode-toggle').click();
    return { heads: document.querySelectorAll('#sessions-table-body .sess-section-head').length, rows: document.querySelectorAll('#sessions-table-body tr[data-session-id]').length > 0, top: document.getElementById('sessions-table-wrap').scrollTop };
  });
  assert.deepEqual(switched, { heads: 0, rows: true, top: 0 });
  await toggle.click();
  await head('waiting').waitFor();
  await page.waitForTimeout(500);
  // Right-click on a heading: the whole section at once, after a second press.
  await head('waiting').click({ button: 'right' });
  const all = page.locator('.session-menu .popover-item');
  assert.deepEqual(await all.allInnerTexts(), ['Settle all', 'Archive all']);
  await all.first().click();
  assert.equal(await all.first().innerText(), 'Settle all?');
  await all.first().click();
  await page.waitForFunction(() => window.writes.some((write) => write.path === '/sessions/group'));
  assert.deepEqual(await page.evaluate(() => window.writes.at(-1).body), { action: 'settle', group: 'waiting', without: [], skip: [] });
  await page.waitForFunction(() => !document.querySelector('.sess-section-head[data-section="waiting"]'));
  await page.evaluate(() => window.fixture.controller.destroy());
  assert.deepEqual(errors, []);
  console.log('PASS sessions page sections: six section headers with counts, Main Chats above, mark column, settle/archive/un-archive, sticky headers, sort inside sections, context parent search, FLAG dismissal, hidden view selector, saved mode and open sections');
} finally {
  await browser?.close();
  server.close();
}
