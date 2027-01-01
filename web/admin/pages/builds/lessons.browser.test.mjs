import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);

// The Builds page Lessons row in the shared card of expandable rows: its lists, every button, plain text
// safety, phone and desktop. The fixture serves the real module, styles and a stateful mock of the four administrator routes.

const lessonA = {
  id: 'reply-panel-layout', hint: 'Changing the reply panel? Run its test first.',
  moments: ['edit', 'failure'], paths: ['web/chat/core/reply-panel*'], tests: ['reply panel mobile dark'],
  errors: [], evidence: ['job:job1111aaaa'], state: 'active', approved_by: 'admin', approved_at: '2026-12-29', review_after: '2027-02-28',
};
const lessonB = {
  id: 'route-row', hint: 'Added a route? Add its row to ROUTES.',
  moments: ['edit', 'failure'], paths: [], tests: ['every_route_is_classified'],
  errors: [], evidence: ['job:job2222bbbb'], state: 'active', approved_by: 'admin', approved_at: '2026-12-29', review_after: '2027-02-20',
};
const lessonC = {
  id: 'cargo-lock', hint: 'Changed a Cargo.toml? Update Cargo.lock to match.',
  moments: ['failure'], paths: [], tests: [], errors: ['cannot update the lock file /build/Cargo.lock'],
  evidence: ['job:job3333cccc'], state: 'active', approved_by: 'admin', approved_at: '2026-12-29', review_after: '2027-02-18',
};
const lessonD = {
  id: 'gallery-manifest', hint: 'Added a component folder? Add its manifest entry.',
  moments: ['failure'], paths: [], tests: ['the gallery lists exactly the component folders on disk'],
  errors: [], evidence: ['job:job4444dddd'], state: 'active', approved_by: 'admin', approved_at: '2026-12-29', review_after: '2027-02-16',
};

const lessonE = {
  id: 'old-files', hint: 'Changing the old panel? Run its test.',
  moments: ['edit'], paths: ['web/old/*'], tests: [], errors: [], evidence: ['job:job5555eeee'], state: 'retired',
  retired_reason: 'Automatic: none of its files exist any more.', approved_by: 'admin', approved_at: '2026-12-29', review_after: '2027-02-16',
};

function initialState() {
  return {
    version: 0,
    digest: 'digest-0',
    config: {_instructions: 'Hints the broker shows to building sessions.', enabled: true, lessons: [lessonA, lessonB, lessonC, lessonD]},
    stats: { 'reply-panel-layout': {shown: 7, helped: 5, flags: 2}, 'route-row': {shown: 4, helped: 3, flags: 1},
      'cargo-lock': {shown: 5, helped: 5, flags: 1}, 'gallery-manifest': {shown: 6, helped: 3, flags: 1} },
    flags: [
      {id: 'flag-keep', lesson_id: 'reply-panel-layout', hint: lessonA.hint,
        reason: '<img src=x onerror="window.__pwned=1">The test no longer fails this way. <script>window.__pwned=2</script>',
        proof: 'job:job1111aaaa', proof_job_ids: ['job1111aaaa'], proof_names_missing: ['old_rule_name'], session: 'Chat A', at: 1798500000,
        shown: 7, helped: 5, flags: 2},
      {id: 'flag-change', lesson_id: 'route-row', hint: lessonB.hint,
        reason: 'The wording names the wrong test.', proof: 'file:src/api/credential_routes.rs:12',
        proof_job_ids: [], proof_names_missing: [], session: 'Chat B', at: 1798500100, shown: 4, helped: 3, flags: 1},
      {id: 'flag-retire', lesson_id: 'cargo-lock', hint: lessonC.hint,
        reason: 'The check message now gives the fix.', proof: 'error:cannot update the lock file',
        proof_job_ids: [], proof_names_missing: [], session: 'Chat C', at: 1798500200, shown: 5, helped: 5, flags: 1},
      {id: 'flag-removed', lesson_id: 'removed-lesson', hint: '(lesson removed)',
        reason: 'This lesson was already deleted from the file.', proof: 'error:gone',
        proof_job_ids: [], proof_names_missing: [], session: 'Chat D', at: 1798500300, shown: 12, helped: 0, flags: 1},
    ],
    candidates: [
      {key: 'test:fixed_case', source: 'failure', example: 'job:job5555eeee', examples: ['job:job5555eeee'], task_count: 4,
        first_at: 1798400000, last_at: 1798500000, state: 'new', note: ''},
      {key: 'error:compile:error[E0308]: mismatched types', source: 'failure', example: 'job:job6666ffff',
        examples: ['job:job6666ffff', 'job:job7777aaaa'], task_count: 3, first_at: 1798401000, last_at: 1798501000, state: 'new', note: ''},
      {key: 'test:checkout_catalog_loads_with_unique_valid_settings', source: 'failure', example: 'job:job8888bbbb',
        examples: ['job:job8888bbbb', 'audit:aud-42'], task_count: 5, first_at: 1798402000, last_at: 1798502000, state: 'new', note: ''},
    ],
    failList: false, fileError: null, broken: [], missing: [], unanswered: [],
    puts: [], decisions: [], candidatePosts: [],
  };
}

function viewOf(state) {
  const withStats = lesson => ({...lesson, outdated: [], ...(state.stats[lesson.id] || {shown: 0, helped: 0, flags: 0})});
  return {
    enabled: state.config.enabled,
    active: state.config.lessons.filter(lesson => lesson.state === 'active').map(withStats),
    retired: state.config.lessons.filter(lesson => lesson.state !== 'active')
      .map(lesson => ['old-files', 'by-hand'].includes(lesson.id) ? {...lesson, auto_retired: {kind: 'files', at: 1798500000}} : lesson),
    missing: state.missing, unanswered: state.unanswered,
    broken: state.broken || [], file_error: state.fileError || null,
    flagged: state.flags, suggested: state.candidates.filter(item => item.state === 'new' && item.task_count >= 3),
    candidate_tasks: 3,
  };
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  let state = server.state;
  const reply = (body, status = 200) => { res.statusCode = status; res.setHeader('content-type', 'application/json'); res.end(JSON.stringify(body)); };
  const body = async () => { const chunks = []; for await (const chunk of req) chunks.push(chunk); return JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}'); };
  if (url.pathname === '/fixture') {
    res.setHeader('content-type', 'text/html');
    res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">' +
      '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">' +
      '<link rel="stylesheet" href="/web/shell/tokens.css">' +
      '<link rel="stylesheet" href="/web/components/button/button.css">' +
      '<link rel="stylesheet" href="/web/admin/pages/builds/builds.css">' +
      '<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0;padding:0}#tab-builds{padding:8px}</style>' +
      '<div id="tab-builds"><div id="host" class="bq-more"></div></div>' +
      '<script type="module">import {lessonsSection} from "/web/admin/pages/builds/lessons.js";' +
      'window.section=lessonsSection();document.querySelector("#host").append(window.section.root);window.loaded=window.section.load();</script>');
    return;
  }
  if (url.pathname === '/api/v3/auth/me') { reply({is_admin: true, user: 'fixture-admin', csrf_token: 'fixture-csrf'}); return; }
  if (url.pathname === '/api/v3/admin/lessons' && req.method === 'GET') {
    if (state.failList) { reply({error: 'Lessons are unavailable'}, 500); return; }
    reply(viewOf(state)); return;
  }
  if (url.pathname === '/api/v3/admin/config-files/config/system/build-lessons.json' && req.method === 'GET') {
    reply({path: 'config/system/build-lessons.json', text: JSON.stringify(state.config, null, 2) + '\n', digest: state.digest}); return;
  }
  if (url.pathname === '/api/v3/admin/lessons' && req.method === 'PUT') {
    if (req.headers['x-csrf-token'] !== 'fixture-csrf') { reply({error: 'CSRF token required'}, 403); return; }
    const sent = await body();
    if (sent.expected_digest !== state.digest) { reply({error: 'File changed; reload before saving'}, 409); return; }
    const parsed = JSON.parse(sent.text);
    const lessonKeys = new Set(['id', 'hint', 'moments', 'paths', 'tests', 'errors', 'evidence', 'state', 'retired_reason', 'approved_by', 'approved_at', 'review_after']);
    if (!parsed || !Array.isArray(parsed.lessons) ||
        parsed.lessons.some(lesson => !lesson || typeof lesson !== 'object' || Array.isArray(lesson) ||
          Object.keys(lesson).some(key => !lessonKeys.has(key)))) {
      reply({error: 'Invalid configuration'}, 400); return;
    }
    state.config = parsed;
    state.version += 1;
    state.digest = 'digest-' + state.version;
    state.puts.push(parsed);
    reply({digest: state.digest});
    return;
  }
  const decide = /^\/api\/v3\/admin\/lessons\/flags\/([^/]+)\/decide$/.exec(url.pathname);
  if (decide && req.method === 'POST') {
    if (req.headers['x-csrf-token'] !== 'fixture-csrf') { reply({error: 'CSRF token required'}, 403); return; }
    const sent = await body();
    state.decisions.push({id: decodeURIComponent(decide[1]), ...sent});
    state.flags = state.flags.filter(flag => flag.id !== decodeURIComponent(decide[1]));
    reply({ok: true});
    return;
  }
  if (url.pathname === '/api/v3/admin/lessons/candidates' && req.method === 'POST') {
    if (req.headers['x-csrf-token'] !== 'fixture-csrf') { reply({error: 'CSRF token required'}, 403); return; }
    const sent = await body();
    state.candidatePosts.push(sent);
    const item = state.candidates.find(candidate => candidate.key === sent.key);
    if (item) { item.state = sent.state; if (sent.note) item.note = sent.note; }
    reply({ok: true});
    return;
  }
  try {
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/')) throw Error('outside');
    res.setHeader('content-type', file.endsWith('.js') ? 'text/javascript' : file.endsWith('.css') ? 'text/css' : 'application/json');
    res.end(await fs.readFile(file));
  } catch {
    res.statusCode = 404; res.end('{}');
  }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
const origin = 'http://127.0.0.1:' + server.address().port;

const until = async (page, check, what, timeout = 8000) => {
  const start = Date.now();
  while (Date.now() - start < timeout) {
    if (await page.evaluate(check)) return;
    await page.waitForTimeout(60);
  }
  throw Error('timed out: ' + what);
};
const press = async (page, selector) => {
  const point = await page.evaluate(sel => {
    const node = document.querySelector(sel);
    if (!node) return {missing: true};
    node.scrollIntoView({block: 'center'});
    const r = node.getBoundingClientRect();
    const x = r.x + r.width / 2, y = r.y + r.height / 2;
    return {x, y, hit: document.elementFromPoint(x, y) === node || node.contains(document.elementFromPoint(x, y))};
  }, selector);
  assert.equal(point.missing, undefined, 'missing ' + selector);
  assert.equal(point.hit, true, 'button is covered: ' + selector);
  await page.mouse.click(point.x, point.y);
};
const field = (page, label, value) => page.evaluate(({label, value}) => {
  const wrap = [...document.querySelectorAll('.build-lessons-form label')].find(item => item.textContent.includes(label));
  if (!wrap) return false;
  const control = wrap.querySelector('textarea,input');
  control.value = value;
  control.dispatchEvent(new Event('input', {bubbles: true}));
  return true;
}, {label, value});
const fieldValue = (page, label) => page.evaluate(label => {
  const wrap = [...document.querySelectorAll('.build-lessons-form label')].find(item => item.textContent.includes(label));
  return wrap?.querySelector('textarea,input')?.value ?? null;
}, label);
const buttonTexts = page => page.evaluate(() => Object.fromEntries(
  [...document.querySelectorAll('.build-lessons-group:not([hidden])')].map(group => [group.dataset.list,
    [...group.querySelectorAll('.build-lesson-card .btn')].map(button => button.textContent)])));
async function fits(page, what) {
  const box = await page.evaluate(() => {
    const visible = node => { const r = node.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
    const nodes = [...document.querySelectorAll('.build-lessons .btn, .build-lessons .build-lesson-card, .build-lessons textarea')].filter(visible);
    const outside = nodes.filter(node => { const r = node.getBoundingClientRect(); return r.left < -0.5 || r.right > innerWidth + 0.5; })
      .map(node => node.tagName + '.' + node.className);
    return {scroll: document.documentElement.scrollWidth, width: innerWidth, outside};
  });
  assert.equal(box.scroll <= box.width + 1, true, 'page scrolls sideways: ' + what);
  assert.deepEqual(box.outside, [], 'controls outside the viewport: ' + what);
}

let browser;
try {
  browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || process.env.PLAYWRIGHT_EXECUTABLE || undefined});
  for (const viewport of [{width: 390, height: 844}, {width: 1280, height: 900}]) {
    const phone = viewport.width < 768;
    const label = phone ? 'phone' : 'desktop';
    const state = initialState();
    state.text = JSON.stringify(state.config, null, 2) + '\n';
    state.failList = true;
    server.state = state;
    const context = await browser.newContext({viewport, isMobile: phone, hasTouch: phone});
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(origin + '/fixture');
    await page.waitForFunction(() => window.loaded);
    // A failed first read still flags the collapsed row; the next good read restores the count.
    await until(page, () => {
      const root = document.querySelector('.build-lessons');
      return root && !root.hidden && root.querySelector('.build-retained-count').textContent === 'Error';
    }, 'error pill on first load');
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons').open), false, 'collapsed on read error ' + label);
    assert.match(await page.evaluate(() => document.querySelector('.build-lessons-status').textContent), /Lessons are unavailable/);
    state.failList = false;
    await page.evaluate(() => window.section.refresh());
    await until(page, () => document.querySelector('.build-lessons > summary .build-retained-count').textContent === '4'
      && document.querySelectorAll('.build-lessons-group:not([hidden])').length === 3, 'good lesson lists after an error');
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons-status').hidden), true, 'error cleared on next good read ' + label);
    await until(page, () => {
      const root = document.querySelector('.build-lessons');
      return root && !root.hidden && document.querySelectorAll('.build-lessons-group:not([hidden])').length === 3;
    }, 'three lesson lists');

    // The Lessons row is one of the shared card's expandable rows, collapsed, and opens on its header.
    assert.equal(await page.evaluate(() => document.querySelectorAll('.bq-more > details.build-lessons.build-retained').length), 1,
      'Lessons row in the shared list on ' + label);
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons').open), false, 'collapsed at first on ' + label);
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons > summary h3').textContent), 'Lessons');
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons > summary .build-retained-count').textContent), '4');
    await press(page, '.build-lessons > summary');
    await until(page, () => document.querySelector('.build-lessons').open, 'Lessons row open');
    // The reported flags come first, then suggested, then active.
    const order = await page.evaluate(() => [...document.querySelectorAll('.build-lessons-group:not([hidden])')].map(group => group.dataset.list));
    assert.deepEqual(order, ['flagged', 'suggested', 'active'], 'list order on ' + label);
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons-summary').textContent),
      '4 reported · 3 suggested · 4 active');
    assert.deepEqual(await buttonTexts(page), {
      flagged: ['Retire', 'Change wording', 'Keep', 'Retire', 'Change wording', 'Keep', 'Retire', 'Change wording', 'Keep', 'Keep'],
      suggested: ['Write a lesson', 'Fixed another way', 'Ignore', 'Write a lesson', 'Fixed another way', 'Ignore', 'Write a lesson', 'Fixed another way', 'Ignore'],
      active: ['Change', 'Retire', 'Change', 'Retire', 'Change', 'Retire', 'Change', 'Retire'],
    });
    // Build text is plain text: the markup shows as characters and no element or script runs.
    assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('.build-lessons img, .build-lessons script')].length), 0);
    assert.equal(await page.evaluate(() => window.__pwned), undefined);
    assert.match(await page.evaluate(() => document.querySelector('.build-lesson-flag[data-flag="flag-keep"]').innerText), /<img src=x/);
    assert.match(await page.evaluate(() => document.querySelector('.build-lesson-flag[data-flag="flag-keep"]').innerText), /old_rule_name/);
    assert.match(await page.evaluate(() => document.querySelector('.build-lesson-flag[data-flag="flag-keep"]').innerText), /Shown to 7 tasks/);
    assert.equal(await page.evaluate(() => document.querySelector('.build-lesson-flag[data-flag="flag-keep"] a').getAttribute('href')),
      '/app?tab=builds&job_id=job1111aaaa');
    assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('.build-lesson-flag[data-flag="flag-removed"] .btn')].map(button => button.textContent)), ['Keep']);
    assert.match(await page.evaluate(() => document.querySelector('.build-lesson-flag[data-flag="flag-removed"]').innerText), /\(lesson removed\)/);
    await fits(page, 'initial ' + label);

    // Keep, with a reply to the reporter.
    await press(page, '.build-lesson-flag[data-flag="flag-keep"] button[data-queue="keep"]');
    assert.equal(await field(page, 'Reply to the reporter', 'Thanks, I checked it.'), true);
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await page.waitForFunction(sel => document.querySelectorAll(sel).length === 3, '.build-lesson-flag');
    assert.deepEqual(state.decisions.at(-1), {id: 'flag-keep', decision: 'keep', reply: 'Thanks, I checked it.'});

    // Change wording: the saved hint must differ first.
    await press(page, '.build-lesson-flag[data-flag="flag-change"] button[data-queue="change"]');
    assert.equal(await fieldValue(page, 'New hint'), lessonB.hint);
    await field(page, 'New hint', 'Added a route? Add its row to ROUTES in src/api/credential_routes.rs.');
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await page.waitForFunction(sel => document.querySelectorAll(sel).length === 2, '.build-lesson-flag');
    assert.deepEqual(state.decisions.at(-1), {id: 'flag-change', decision: 'change'});
    assert.equal(state.config.lessons.find(item => item.id === 'route-row').hint,
      'Added a route? Add its row to ROUTES in src/api/credential_routes.rs.');

    // Retire from a flag: retired lessons stay in the file with a reason.
    await press(page, '.build-lesson-flag[data-flag="flag-retire"] button[data-queue="retire"]');
    await field(page, 'Why retire it', 'The check message now gives the fix.');
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await page.waitForFunction(sel => document.querySelectorAll(sel).length === 1, '.build-lesson-flag');
    assert.deepEqual(state.decisions.at(-1), {id: 'flag-retire', decision: 'retire'});
    const retiredC = state.config.lessons.find(item => item.id === 'cargo-lock');
    assert.equal(retiredC.state, 'retired');
    assert.equal(retiredC.retired_reason, 'The check message now gives the fix.');
    assert.equal(await page.evaluate(() => Boolean(document.querySelector('.build-lesson-active[data-lesson="cargo-lock"]'))), false);
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons > summary .build-retained-count').textContent), '3',
      'active count after a retire on ' + label);

    // A flag whose lesson was removed offers only Keep; Keep clears it.
    assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('.build-lesson-flag[data-flag="flag-removed"] .btn')].map(button => button.textContent)), ['Keep']);
    await press(page, '.build-lesson-flag[data-flag="flag-removed"] button[data-queue="keep"]');
    await field(page, 'Reply to the reporter', 'The lesson is removed.');
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await until(page, () => document.querySelector('[data-list="flagged"]').hidden, 'flagged list hidden');
    assert.deepEqual(state.decisions.at(-1), {id: 'flag-removed', decision: 'keep', reply: 'The lesson is removed.'});

    // Active Change edits the hint in place.
    await press(page, '.build-lesson-active[data-lesson="reply-panel-layout"] button[data-queue="edit"]');
    assert.equal(await fieldValue(page, 'Hint'), lessonA.hint);
    await field(page, 'Hint', 'Changing the reply panel? Run reply-panel.browser.test.cjs first.');
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await until(page, () => document.querySelector('.build-lesson-active[data-lesson="reply-panel-layout"] .build-lesson-hint')?.textContent.includes('reply-panel.browser.test.cjs'), 'edited active hint');
    assert.equal(state.config.lessons.find(item => item.id === 'reply-panel-layout').hint,
      'Changing the reply panel? Run reply-panel.browser.test.cjs first.');

    // Active Retire asks for a reason and moves the lesson out of Active.
    await press(page, '.build-lesson-active[data-lesson="gallery-manifest"] button[data-queue="retire"]');
    await field(page, 'Why retire it', 'The gallery test now names the manifest entry.');
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await until(page, () => !document.querySelector('.build-lesson-active[data-lesson="gallery-manifest"]'), 'active retire');
    const retiredD = state.config.lessons.find(item => item.id === 'gallery-manifest');
    assert.equal(retiredD.state, 'retired');
    assert.equal(retiredD.retired_reason, 'The gallery test now names the manifest entry.');
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons > summary .build-retained-count').textContent), '2',
      'active count after a second retire on ' + label);

    // Suggested: Fixed another way and Ignore, then Write a lesson opens a prefilled form.
    await press(page, '.build-lesson-suggested[data-key="test:fixed_case"] button[data-queue="fixed"]');
    await until(page, () => !document.querySelector('.build-lesson-suggested[data-key="test:fixed_case"]'), 'fixed candidate');
    assert.equal(state.candidatePosts.at(-1).state, 'fixed');
    await press(page, '.build-lesson-suggested[data-key="error:compile:error[E0308]: mismatched types"] button[data-queue="ignore"]');
    await until(page, () => !document.querySelector('.build-lesson-suggested[data-key="error:compile:error[E0308]: mismatched types"]'), 'ignored candidate');
    assert.equal(state.candidatePosts.at(-1).state, 'ignored');
    const writeKey = 'test:checkout_catalog_loads_with_unique_valid_settings';
    await press(page, `.build-lesson-suggested[data-key="${writeKey}"] button[data-queue="write"]`);
    assert.match(await fieldValue(page, 'Test names'), /checkout_catalog_loads_with_unique_valid_settings/);
    assert.match(await fieldValue(page, 'Evidence'), /job:job8888bbbb/);
    assert.match(await fieldValue(page, 'Evidence'), /audit:aud-42/);
    await fits(page, 'form open ' + label);
    await field(page, 'Hint', 'Catalog load error? Fix the descriptor named in the error.');
    await press(page, '.build-lessons-form button[data-queue="confirm"]');
    await until(page, () => document.querySelector('[data-list="suggested"]').hidden, 'suggested list hidden');
    const added = state.config.lessons.find(item => item.id === 'catalog-load-error-fix-the-descriptor');
    assert.equal(added.approved_by, 'fixture-admin');
    assert.ok(added, 'new lesson saved');
    assert.equal(added.state, 'active');
    assert.deepEqual(added.tests, ['checkout_catalog_loads_with_unique_valid_settings']);
    assert.deepEqual(added.evidence, ['job:job8888bbbb', 'audit:aud-42']);
    assert.equal(state.candidatePosts.at(-1).state, 'lesson');
    assert.match(await page.evaluate(() => document.querySelector('.build-lesson-active .build-lesson-hint').textContent), /reply-panel/);
    assert.equal(await page.evaluate(() => document.querySelectorAll('.build-lesson-active').length), 3);
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons > summary .build-retained-count').textContent), '3',
      'active count after adding a lesson on ' + label);
    await fits(page, 'final ' + label);

    // Answers: counts and the outdated mark on an active lesson, what sessions missed, unanswered releases, and Bring back.
    const answered = initialState();
    answered.config.lessons = [lessonA, lessonE, {...lessonE, id: 'by-hand', retired_reason: 'Retired by a person.'}];
    answered.flags = [];
    answered.candidates = [];
    answered.stats = {'reply-panel-layout': {shown: 12, helped: 4, not_needed: 6, wrong: 1, flags: 0, outdated: ['old_rule_name']}};
    answered.missing = [{task_id: 'task-1', note: '<b>Say that the lock file needs an update.</b>', session: 'Chat E', at: 1798500000}];
    answered.unanswered = [{task_id: 'task-2', session: 'Chat F', lessons: ['reply-panel-layout'], released_at: 1798500000}];
    server.state = answered;
    await page.goto(origin + '/fixture');
    await page.waitForFunction(() => window.loaded);
    await press(page, '.build-lessons > summary');
    await until(page, () => document.querySelector('.build-lessons').open, 'answers row open');
    assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('.build-lessons-group:not([hidden])')].map(group => group.dataset.list)),
      ['missing', 'active', 'retired', 'unanswered'], 'answer lists on ' + label);
    const listText = name => page.evaluate(name => document.querySelector(`[data-list="${name}"]`).innerText, name);
    assert.match(await listText('active'), /Shown 12 · Helped 4 · Didn't apply 6 · Wrong 1/);
    assert.match(await listText('active'), /May be outdated, gone from the code: old_rule_name/);
    assert.match(await listText('missing'), /<b>Say that the lock file/);
    assert.match(await listText('retired'), /none of its files exist any more/);
    assert.doesNotMatch(await listText('retired'), /Retired by a person/);
    assert.match(await listText('unanswered'), /Chat F[\s\S]*Not answered: reply-panel-layout/);
    await fits(page, 'answers ' + label);
    await press(page, '[data-list="retired"] button[data-queue="restore"]');
    await until(page, () => document.querySelector('[data-list="retired"]').hidden, 'brought back');
    const back = answered.config.lessons.find(item => item.id === 'old-files');
    assert.equal(back.state, 'active');
    assert.equal('retired_reason' in back, false);
    assert.equal(await page.evaluate(() => document.querySelectorAll('.build-lesson-active').length), 2);

    // A broken lesson file with no active lessons also flags the collapsed row.
    const broken = initialState();
    broken.config.lessons = [];
    broken.flags = [];
    broken.candidates = [];
    broken.fileError = 'Broken lesson file: bad hint.';
    broken.broken = [{id: 'bad-lesson', error: 'hint is missing'}];
    server.state = broken;
    await page.goto(origin + '/fixture');
    await page.waitForFunction(() => window.loaded);
    await until(page, () => {
      const root = document.querySelector('.build-lessons');
      return root && !root.hidden && root.querySelector('.build-retained-count').textContent === 'Error';
    }, 'error pill on a broken lesson file');
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons').open), false, 'collapsed on a broken file ' + label);
    await press(page, '.build-lessons > summary');
    await until(page, () => document.querySelector('.build-lessons').open, 'broken-file row open');
    assert.equal(await page.evaluate(() => document.querySelector('.build-lessons-group[data-list="errors"]').hidden), false, 'file errors listed ' + label);
    assert.match(await page.evaluate(() => document.querySelector('.build-lessons-group[data-list="errors"]').innerText), /Broken lesson file: bad hint/);
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.build-lesson-error')).borderLeftWidth), '4px',
      'error card left border on ' + label);
    await fits(page, 'broken file ' + label);
    assert.deepEqual(errors, [], 'page errors on ' + label);
    await context.close();
  }
  console.log('builds-lessons browser test passed');
} finally {
  await browser?.close();
  server.close();
}
