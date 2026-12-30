// Browser fixture: the real connectSession with list editing mounted on its composer. Typing
// shows and continues centered-dot bullets; the message sent to the server stores "- " bullets;
// a refused send and an undo put centered-dot bullets back; drafts keep what the composer shows.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><div id="surface"><div id="chat-messages" class="chat-messages"><div id="chat-messages-inner" class="chat-messages-inner"></div></div>
<div id="composer"><textarea class="composer-input"></textarea><div class="composer-progress-slot"></div></div></div>
<script type="module">
import { connectSession } from '/web/chat/session/session.js';
import { mountComposerLists } from '/web/chat/composer/composer-lists.js';
import { createHistoryActions } from '/web/chat/session/history-actions.js';
const surface = document.querySelector('#surface');
const transcript = surface.querySelector('#chat-messages');
for (const name of ['showTranscript', 'showStatus', 'addMessage', 'setRepeatSimilarity']) transcript[name] = () => {};
const field = surface.querySelector('.composer-input');
field.dataset.enter = 'send';
mountComposerLists(document.querySelector('#composer'));
window.sent = []; window.refuse = false;
const request = async (url, method = 'GET', body) => {
  if (url === '/auth/me') return { user_id: 'u1' };
  if (method === 'POST' && url === '/sessions/s1/messages') {
    if (window.refuse) throw Object.assign(Error('Refused for the test'), { status: 409 });
    window.sent.push(body.text);
    return { run_id: 'r1' };
  }
  if (method === 'GET' && url.startsWith('/sessions/') && url.includes('?')) {
    const id = decodeURIComponent(url.slice('/sessions/'.length).split('?')[0]);
    if (!id.includes('/')) return { session: { id }, messages: [], runs: [], last_seq: 0, access: { can_send: true, can_control: true, can_manage_queue: true } };
  }
  if (url.startsWith('/sessions?')) return { sessions: [] };
  return {};
};
const transport = { request, me: { user_id: 'u1' }, connect: false, createStream: () => ({ addEventListener() {}, removeEventListener() {}, close() {} }) };
let leave = () => {};
window.openSession = async (id) => {
  leave();
  leave = await connectSession(surface, 'agent-a', { id, agent_id: 'agent-a' }, transport);
};
window.undoText = '- restored\\n- lines';
window.runUndo = async () => {
  const actions = createHistoryActions({
    client: { undo: async () => ({ text: window.undoText }) },
    keys: { keyId: () => 'undo-key', forgetKey: () => {} },
    composer: document.querySelector('#composer'),
    getSession: () => 's1', getLastSeq: () => 0,
    reopen: async () => {}, openSession: async () => {}, note: () => {}, isBusy: () => false,
  });
  await actions.run('undo', { id: 'm1' });
};
window.ready = true;
</script>`;

async function withPage(run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const body = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(body);
    } catch { response.writeHead(404, { 'content-type': 'application/json' }); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const page = await (await browser.newContext({ viewport: { width: 800, height: 700 } })).newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
    await run(page, errors);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const field = '#composer .composer-input';
const value = page => page.locator(field).inputValue();
const sent = page => page.evaluate(() => window.sent);

test('the composer shows and continues centered dots, sends "- " bullets and keeps Enter for the list in list mode', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => window.openSession('s1'));
    await page.locator(field).click();
    await page.keyboard.type('- first');
    await page.keyboard.press('Enter');
    await page.keyboard.type('second');
    assert.equal(await value(page), '• first\n• second');
    // Enter on a list item never sends, even with enter_behavior send.
    await page.keyboard.press('Enter');
    await page.keyboard.press('Enter');
    await page.keyboard.type('plain');
    assert.equal(await value(page), '• first\n• second\nplain');
    assert.deepEqual(await sent(page), []);
    await page.keyboard.press('Control+Enter');
    await page.waitForFunction(() => window.sent.length === 1);
    assert.deepEqual(await sent(page), ['- first\n- second\nplain']);
    assert.equal(await value(page), '', 'the field clears after the send');
  });
});

test('Shift+Enter continues a list in list mode too and scrolls the field to the new line', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => {
      const style = document.createElement('style');
      style.textContent = '.composer-input { height: 60px; overflow-y: auto; white-space: pre-wrap; overflow-wrap: anywhere; font: 14px/20px sans-serif; padding: 4px; box-sizing: border-box; width: 240px; }';
      document.head.append(style);
      return window.openSession('s1');
    });
    await page.locator(field).click();
    await page.evaluate(() => {
      const input = document.querySelector('#composer .composer-input');
      input.value = '• one\n• two\n• three\n• four\n• five\n• six';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.focus();
      input.setSelectionRange(input.value.length, input.value.length);
      input.scrollTop = 0;
    });
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('seven');
    assert.equal(await value(page), '• one\n• two\n• three\n• four\n• five\n• six\n• seven');
    assert.deepEqual(await sent(page), [], 'Shift+Enter does not send');
    const scroll = await page.evaluate(() => {
      const input = document.querySelector('#composer .composer-input');
      return { top: input.scrollTop, visible: input.scrollHeight - input.scrollTop - input.clientHeight, pad: parseFloat(getComputedStyle(input).paddingBottom) };
    });
    assert.ok(scroll.top > 0, 'the field scrolled down to the new line');
    assert.ok(scroll.visible <= scroll.pad + 1, 'the new line is at the bottom of the visible area');
  });
});

test('in send mode Enter sends the list item as Markdown and Shift+Enter continues the list', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => window.openSession('s1'));
    await page.locator(field).click();
    await page.evaluate(() => { document.querySelector('#composer .composer-input').dataset.listEnter = 'send'; });
    await page.keyboard.type('- one');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.sent.length === 1);
    assert.deepEqual(await sent(page), ['- one']);
    await page.keyboard.type('- two');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('next');
    assert.equal(await value(page), '• two\n• next');
    await page.keyboard.press('Control+Enter');
    await page.waitForFunction(() => window.sent.length === 2);
    assert.deepEqual(await sent(page), ['- one', '- two\n- next']);
  });
});

test('in send mode with enter_behavior newline, Enter continues the list instead of sending', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => window.openSession('s1'));
    await page.locator(field).click();
    await page.evaluate(() => {
      const input = document.querySelector('#composer .composer-input');
      input.dataset.listEnter = 'send';
      input.dataset.enter = 'newline';
    });
    await page.keyboard.type('- one');
    await page.keyboard.press('Enter');
    await page.keyboard.type('two');
    assert.equal(await value(page), '• one\n• two');
    assert.deepEqual(await sent(page), []);
    await page.keyboard.press('Control+Enter');
    await page.waitForFunction(() => window.sent.length === 1);
    assert.deepEqual(await sent(page), ['- one\n- two']);
  });
});

test('a refused send puts centered-dot bullets back in the composer', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => { window.refuse = true; return window.openSession('s1'); });
    await page.locator(field).click();
    await page.keyboard.type('- kept');
    await page.keyboard.press('Control+Enter');
    await page.waitForFunction(() => document.body.innerText.includes('Refused for the test'));
    assert.equal(await value(page), '• kept');
  });
});

test('drafts save what the composer shows, and undo returns stored bullets as centered dots', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => window.openSession('s1'));
    await page.locator(field).click();
    await page.keyboard.type('- draft');
    await page.evaluate(() => window.openSession('s2'));
    await page.evaluate(() => window.openSession('s1'));
    assert.equal(await value(page), '• draft');
    assert.match(await page.evaluate(() => localStorage.getItem('v3.chat.draft.s1')), /• draft/);

    await page.evaluate(() => { document.querySelector('#composer .composer-input').value = ''; });
    await page.evaluate(() => { void window.runUndo(); });
    await page.getByRole('button', { name: 'Undo', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('#composer .composer-input').value.includes('restored'));
    assert.equal(await value(page), '• restored\n• lines');
  });
});

test('a fenced code block is typed and sent exactly as written, with no bullet conversion', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => window.openSession('s1'));
    await page.locator(field).click();
    await page.keyboard.type('```yaml');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('- name: x');
    assert.equal(await value(page), '```yaml\n- name: x');
    assert.deepEqual(await sent(page), [], 'Enter outside a list still sends, so the fixture breaks lines with Shift+Enter');
    await page.keyboard.press('Control+Enter');
    await page.waitForFunction(() => window.sent.length === 1);
    assert.deepEqual(await sent(page), ['```yaml\n- name: x']);
  });
});
