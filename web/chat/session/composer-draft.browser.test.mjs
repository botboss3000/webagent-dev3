// Browser fixture: the composer keeps an unsent draft per session in the browser. Runs the real
// connectSession and chat client against a stub server in Chromium and proves:
//   - text typed in one session comes back when that session is opened again, and another session
//     opens with its own draft (or empty);
//   - a new chat is the agent's reusable empty session (the client asks with reuse_draft), so each
//     agent's new chat keeps its own draft;
//   - drafts survive a page reload, and sending (clearing the field) removes the saved draft.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json' };

// A bare chat surface: the transcript methods connectSession calls and the composer's text field.
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><div id="surface"><div id="chat-messages"></div><div id="composer"><textarea class="composer-input"></textarea></div></div>
<script type="module">
import { connectSession } from '/web/chat/session/session.js';
import { createChatClient } from '/web/chat/core/client.js';
import { create as createInput } from '/web/chat/controls/input/input.js';
const surface = document.querySelector('#surface');
const transcript = surface.querySelector('#chat-messages');
// Every transcript method session.js calls without a guard.
for (const name of ['showTranscript', 'showStatus', 'addMessage', 'setRepeatSimilarity']) transcript[name] = () => {};
window.inputFadeCases = async () => {
  const field = createInput({
    padding_top_px: 4,
    padding_right_px: 8,
    padding_bottom_px: 4,
    padding_left_px: 8,
    scroll_top_fade_px: 4,
    scroll_bottom_fade_px: 4,
  });
  field.style.height = '10px';
  field.value = 'one\\ntwo\\nthree\\nfour\\nfive';
  document.body.append(field);
  // The insets ride a custom property so the composer's surface paint cannot clear them.
  const padding = field.style.getPropertyValue('--composer-input-padding');
  // Native overflow and scroll: the browser fires the scroll event; the rendered (computed) mask is read
  // (Chromium reports transparent there as rgba(0, 0, 0, 0)).
  const overflows = field.scrollHeight > field.clientHeight;
  const mask = () => { const style = getComputedStyle(field); const value = style.maskImage || style.webkitMaskImage || ''; return value === 'none' ? '' : value; };
  const scrollTo = async (top) => {
    const scrolled = new Promise((resolve) => field.addEventListener('scroll', resolve, { once: true }));
    field.scrollTop = top;
    await scrolled;
    await new Promise(requestAnimationFrame);
    return mask();
  };
  const initialMask = mask();
  const scrolledMask = await scrollTo(1);
  const bottomMask = await scrollTo(field.scrollHeight);
  const returnedMask = await scrollTo(0);
  const disabled = createInput({
    padding_top_px: 0,
    padding_right_px: 0,
    padding_bottom_px: 0,
    padding_left_px: 0,
    scroll_top_fade_px: 0,
    scroll_bottom_fade_px: 0,
  });
  return { overflows, padding, initialMask, scrolledMask, bottomMask, returnedMask, disabledPadding: disabled.style.getPropertyValue('--composer-input-padding') };
};
window.posts = [];
// The server answers a new-chat request with the agent's one reusable empty session.
const request = async (url, method = 'GET', body) => {
  if (url === '/auth/me') return { user_id: 'u1' };
  if (url === '/sessions' && method === 'POST') { posts.push(body); return { id: 'draft-' + body.agent_id, agent_id: body.agent_id, title: 'New chat' }; }
  if (url.startsWith('/sessions?')) return { sessions: [] };
  // Opening a session reads its (empty) history.
  // (No regex here: this page lives in a template literal, which would strip its backslashes.)
  if (method === 'GET' && url.startsWith('/sessions/') && url.includes('?')) {
    const id = decodeURIComponent(url.slice('/sessions/'.length).split('?')[0]);
    if (!id.includes('/')) return { session: { id }, messages: [], runs: [], last_seq: 0 };
  }
  // A send refused at admission (its model was removed from the Model Catalog).
  if (method === 'POST' && url.startsWith('/sessions/refused/')) throw Object.assign(new Error('Model "Gone" is no longer available in the Model Catalog.'), { status: 409 });
  return {};
};
const transport = { request, me: { user_id: 'u1' }, connect: false, createStream: () => ({ addEventListener() {}, removeEventListener() {}, close() {} }) };
let disconnect = () => {};
window.openSession = async (session) => { disconnect(); disconnect = await connectSession(surface, session.agent_id, session, transport); };
window.newChat = async (agent) => window.openSession(await createChatClient({ request, note: () => {}, createStream: transport.createStream }).create({ agent_id: agent, client_request_id: crypto.randomUUID() }));
window.ready = true;
</script>`;

async function withPage(run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { response.writeHead(404, { 'content-type': 'application/json' }); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport: { width: 390, height: 844 } })).newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    // Console errors (such as stub 404s) are only reported when the page fails to load.
    const logged = [];
    page.on('console', (message) => { if (message.type() === 'error') logged.push(message.text()); });
    // The page's module imports the whole session stack; allow it time under a loaded test run.
    const load = async () => {
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 }).catch((error) => { throw new Error(error.message + ' page errors: ' + JSON.stringify([...errors, ...logged])); });
    };
    await load();
    await run(page, load, errors);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const field = '#composer .composer-input';
const value = (page) => page.locator(field).inputValue();
const open = (page, id, agent = 'agent-a') => page.evaluate(({ id, agent }) => window.openSession({ id, agent_id: agent }), { id, agent });
const newChat = (page, agent) => page.evaluate((agent) => window.newChat(agent), agent);

test('composer padding and top/bottom fades follow configuration and scroll state', async () => {
  await withPage(async (page) => {
    const result = await page.evaluate(() => window.inputFadeCases());
    assert.equal(result.overflows, true, 'the bounded field really overflows');
    assert.equal(result.padding, '4px 8px 4px 8px', 'the symmetric top/bottom and left/right insets use config values');
    assert.equal(result.disabledPadding, '0px 0px 0px 0px', 'all padding can be disabled by config');
    assert.equal(result.initialMask, '', 'no fade is masked while not scrolled');
    assert.match(result.scrolledMask, /^linear-gradient\((?:transparent|rgba\(0, 0, 0, 0\)).*rgb\(0, 0, 0\) 4px.*(?:transparent|rgba\(0, 0, 0, 0\)) 100%\)$/, 'middle scroll adds top and bottom fades');
    assert.match(result.bottomMask, /^linear-gradient\((?:transparent|rgba\(0, 0, 0, 0\)).*rgb\(0, 0, 0\) 4px.*rgb\(0, 0, 0\) 100%\)$/, 'only the top fade remains when scrolled to the bottom');
    assert.equal(result.returnedMask, '', 'the top and bottom fades disappear at the top');
  });
});

test('an embedded chat focuses its composer only for a session opened from inside it', async () => {
  await withPage(async (page, load, errors) => {
    const focused = () => page.evaluate(() => document.activeElement?.classList.contains('composer-input') === true);
    // Opened while focus is on the page around the chat (a widget loading): focus stays put.
    await page.evaluate(() => document.activeElement?.blur());
    await open(page, 'p1');
    assert.equal(await focused(), false, 'an embedded chat does not take focus from the page');
    // Opened from a control inside the chat (its session shelf): the composer takes focus.
    await page.evaluate(() => {
      const button = Object.assign(document.createElement('button'), { id: 'inside', type: 'button', textContent: 'Sessions' });
      document.querySelector('#composer').parentElement.append(button);
      button.focus();
    });
    await open(page, 'p2');
    assert.equal(await focused(), true, 'a session opened from inside the chat focuses its composer');
    assert.deepEqual(errors, []);
  });
});

test('a refused send keeps the text and shows the reason', async () => {
  await withPage(async (page) => {
    await open(page, 'refused');
    // As chat-footer.json places it: a progress slot, and Enter set to send.
    await page.evaluate(() => {
      document.querySelector('#composer').append(Object.assign(document.createElement('div'), { className: 'composer-progress-slot' }));
      document.querySelector('#composer .composer-input').dataset.enter = 'send';
    });
    await page.fill(field, 'hello');
    await page.press(field, 'Enter');
    await page.waitForFunction(() => document.body.innerText.includes('Model "Gone" is no longer available'));
    assert.equal(await value(page), 'hello', 'the unsent text goes back to the composer');
  });
});

test('drafts are kept per session, per agent new chat, across a reload, and cleared by a send', async () => {
  await withPage(async (page, load, errors) => {
    // Existing sessions: each keeps its own draft when switching between them.
    await open(page, 's1');
    assert.equal(await value(page), '', 'an untouched session opens empty');
    await page.fill(field, 'draft for s1\nsecond line');
    await open(page, 's2');
    assert.equal(await value(page), '', 'another session does not inherit the text');
    await page.fill(field, 'draft for s2');
    await open(page, 's1');
    assert.equal(await value(page), 'draft for s1\nsecond line', 'the first session gets its draft back');
    await open(page, 's2');
    assert.equal(await value(page), 'draft for s2');

    // New chats: each agent's new chat is its own reusable session with its own draft.
    await newChat(page, 'agent-a');
    assert.equal(await value(page), '', 'a new chat starts empty');
    await page.fill(field, 'new chat for A');
    await newChat(page, 'agent-b');
    assert.equal(await value(page), '', "another agent's new chat does not inherit the text");
    await page.fill(field, 'new chat for B');
    await open(page, 's1');
    assert.equal(await value(page), 'draft for s1\nsecond line');
    await newChat(page, 'agent-a');
    assert.equal(await value(page), 'new chat for A', "agent A's new chat gets its draft back");
    await newChat(page, 'agent-b');
    assert.equal(await value(page), 'new chat for B', "agent B's new chat gets its draft back");
    const posts = await page.evaluate(() => window.posts);
    assert.ok(posts.length >= 4 && posts.every((body) => body.reuse_draft === true), 'every new chat asks for the reusable empty session ' + JSON.stringify(posts));

    // A reload keeps every draft.
    await load();
    await open(page, 's2');
    assert.equal(await value(page), 'draft for s2', 'an existing session draft survives a reload');
    await newChat(page, 'agent-a');
    assert.equal(await value(page), 'new chat for A', 'a new chat draft survives a reload');

    // Clearing the field, as a send does, removes the saved draft.
    await page.fill(field, '');
    await open(page, 's1');
    await newChat(page, 'agent-a');
    assert.equal(await value(page), '', 'a sent (cleared) draft does not come back');
    assert.equal(await page.evaluate(() => localStorage.getItem('v3.chat.draft.draft-agent-a')), null);

    assert.deepEqual(errors, []);
  });
});
