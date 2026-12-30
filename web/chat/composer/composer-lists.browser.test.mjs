// Browser fixture: list editing in the chat composer's textarea. It types real keys in Chromium
// and checks the canonical markers, Enter/Shift+Enter in both list_enter modes, Backspace, paste,
// selections, Ctrl+Enter passing through to the send policy, IME composition and undo.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<body><div id="host"><textarea class="composer-input"></textarea></div>
<script type="module">
import { mountComposerLists, bindListTextarea } from '/web/chat/composer/composer-lists.js';
import { create as createInput } from '/web/chat/controls/input/input.js';
import { enterSubmits } from '/web/chat/core/composer-enter.js';
window.mountComposerLists = mountComposerLists;
window.bindListTextarea = bindListTextarea;
window.createInput = createInput;
window.enterSubmits = enterSubmits;
window.ready = true;
</script>`;

async function withPage(run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    try {
      const file = path.join(WEB, '..', path.normalize(url.pathname));
      if (!file.startsWith(WEB)) throw new Error('outside');
      const body = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(body);
    } catch { response.writeHead(404); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const page = await (await browser.newContext({ viewport: { width: 800, height: 600 } })).newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    await run(page, errors);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const field = '#host .composer-input';
const value = page => page.locator(field).inputValue();

// A fresh field bound the way mountComposer binds it; mode is list_enter.
async function fresh(page, mode = 'list') {
  await page.evaluate((mode) => {
    const host = document.querySelector('#host');
    host.replaceChildren(Object.assign(document.createElement('textarea'), { className: 'composer-input' }));
    host.firstChild.dataset.listEnter = mode;
    window.mountComposerLists(host);
  }, mode);
  await page.locator(field).click();
}

test('the input control carries list_enter on the field, defaulting to list', async () => {
  await withPage(async (page) => {
    const seen = await page.evaluate(() => {
      const read = (settings) => window.createInput(settings).dataset;
      const a = read({});
      const b = read({ list_enter: 'send', enter_behavior: 'send' });
      const c = read({ list_enter: 'nonsense' });
      return [a.listEnter, a.enter, b.listEnter, b.enter, c.listEnter];
    });
    assert.deepEqual(seen, ['list', 'newline', 'send', 'send', 'list']);
  });
});

test('typing triggers normalize bullets to the centered dot and ordered markers to N. and continue on Enter', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.keyboard.type('- ');
    assert.equal(await value(page), '• ');
    await page.keyboard.type('first');
    await page.keyboard.press('Enter');
    await page.keyboard.type('second');
    assert.equal(await value(page), '• first\n• second');
    // Enter on the new empty item removes its marker, leaving an empty plain line.
    await page.keyboard.press('Enter');
    await page.keyboard.press('Enter');
    await page.keyboard.type('plain');
    assert.equal(await value(page), '• first\n• second\nplain');

    await fresh(page);
    await page.keyboard.type('* star');
    await page.keyboard.press('Enter');
    await page.keyboard.type('more');
    assert.equal(await value(page), '• star\n• more');

    await fresh(page);
    await page.keyboard.type('2) paren');
    assert.equal(await value(page), '2. paren');
    await page.keyboard.press('Enter');
    await page.keyboard.type('three');
    assert.equal(await value(page), '2. paren\n3. three');

    await fresh(page);
    await page.keyboard.type('1. one');
    await page.keyboard.press('Enter');
    await page.keyboard.type('two');
    assert.equal(await value(page), '1. one\n2. two');
  });
});

test('Shift+Enter continues the list in both list_enter modes, and Enter continues on a newline in send mode', async () => {
  await withPage(async (page) => {
    await fresh(page, 'list');
    await page.keyboard.type('- soft');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('line');
    assert.equal(await value(page), '• soft\n• line');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('next');
    assert.equal(await value(page), '• soft\n• line\n• next');

    await fresh(page, 'send');
    await page.keyboard.type('- item');
    await page.keyboard.press('Enter');
    assert.equal(await value(page), '• item\n• ', 'a newline inserted by Enter continues the list in send mode');
    await page.keyboard.type('continued');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('next');
    assert.equal(await value(page), '• item\n• continued\n• next');
  });
});

test('Ctrl/Cmd+Enter still submits on a list item; Enter on a selection falls through', async () => {
  await withPage(async (page) => {
    await fresh(page, 'list');
    await page.evaluate(() => {
      window.seen = [];
      // A composer-level keydown listener like session.js's: a handled Enter never reaches it.
      document.querySelector('#host').addEventListener('keydown', (event) => {
        if (event.key !== 'Enter') return;
        window.seen.push([event.key, event.ctrlKey || event.metaKey, window.enterSubmits(event, 'send', false), event.defaultPrevented]);
      });
    });
    await page.keyboard.type('- item');
    await page.evaluate(() => { window.seen = []; });
    await page.keyboard.press('Enter');
    assert.deepEqual(await page.evaluate(() => window.seen), [], 'list editing keeps Enter from the send policy');
    await page.evaluate(() => { window.seen = []; });
    await page.keyboard.press('Control+Enter');
    assert.deepEqual(await page.evaluate(() => window.seen), [['Enter', true, true, false]], 'Ctrl+Enter passes through to send');
    assert.equal(await value(page), '• item\n• ');

    await fresh(page, 'list');
    await page.keyboard.type('- selected');
    await page.evaluate(() => { const field = document.querySelector('#host .composer-input'); field.setSelectionRange(2, 6); });
    await page.keyboard.press('Enter');
    assert.equal(await value(page), '• \ncted');
  });
});

test('Backspace removes the marker right after it and falls through elsewhere', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.keyboard.type('- abc');
    await page.evaluate(() => { const field = document.querySelector('#host .composer-input'); field.setSelectionRange(2, 2); });
    await page.keyboard.press('Backspace');
    assert.equal(await value(page), 'abc');

    await fresh(page);
    await page.keyboard.type('- abc');
    await page.evaluate(() => { const field = document.querySelector('#host .composer-input'); field.setSelectionRange(1, 1); });
    await page.keyboard.press('Backspace');
    assert.equal(await value(page), ' abc', 'inside the marker the browser deletes one character');
  });
});

test('paste is never reformatted and a pasted non-canonical marker continues with its own form', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.evaluate(() => navigator.clipboard.writeText('- pasted\n1) paren'));
    await page.keyboard.press('Control+V');
    assert.equal(await value(page), '- pasted\n1) paren');
    await page.keyboard.press('Enter');
    await page.keyboard.type('next');
    assert.equal(await value(page), '- pasted\n1) paren\n2) next');
  });
});

test('an ordered trigger formats the line as soon as its space is typed, before any next line', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.keyboard.press('1');
    assert.equal(await value(page), '1');
    await page.keyboard.press(')');
    assert.equal(await value(page), '1)');
    await page.keyboard.press('Space');
    assert.equal(await value(page), '1. ', 'the ordered marker normalizes on the space itself');
    await page.keyboard.type('first');
    assert.equal(await value(page), '1. first');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('second');
    assert.equal(await value(page), '1. first\n2. second');

    await fresh(page);
    await page.keyboard.type('1. ');
    assert.equal(await value(page), '1. ', 'the canonical ordered marker is already formatted');
    await page.keyboard.type('one');
    await page.keyboard.press('Enter');
    await page.keyboard.type('two');
    assert.equal(await value(page), '1. one\n2. two');

    await fresh(page);
    await page.keyboard.type('12) twelve');
    assert.equal(await value(page), '12. twelve');
  });
});

test('an untrusted insertText event is never reformatted', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.evaluate(() => {
      const field = document.querySelector('#host .composer-input');
      field.value = '1) ';
      field.focus();
      field.setSelectionRange(3, 3);
      field.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: null }));
    });
    assert.equal(await value(page), '1) ', 'only trusted typing is reformatted');
  });
});

test('a continuation scrolls the field down so the new line is visible', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => {
      const host = document.querySelector('#host');
      host.replaceChildren(Object.assign(document.createElement('textarea'), { className: 'composer-input' }));
      const field = host.firstChild;
      field.dataset.listEnter = 'list';
      Object.assign(field.style, { height: '60px', width: '240px', overflowY: 'auto', whiteSpace: 'pre-wrap', overflowWrap: 'anywhere', font: '14px/20px sans-serif', padding: '4px', boxSizing: 'border-box' });
      field.value = '• one\n• two\n• three\n• four\n• five\n• six';
      field.focus();
      field.setSelectionRange(field.value.length, field.value.length);
      field.scrollTop = 0;
      window.mountComposerLists(host);
    });
    assert.equal(await page.evaluate(() => document.querySelector('#host .composer-input').scrollTop), 0);
    await page.keyboard.press('Enter');
    await page.keyboard.type('seven');
    const seen = await page.evaluate(() => {
      const field = document.querySelector('#host .composer-input');
      return { value: field.value, scrollTop: field.scrollTop, visible: field.scrollHeight - field.scrollTop - field.clientHeight, pad: parseFloat(getComputedStyle(field).paddingBottom) };
    });
    assert.equal(seen.value, '• one\n• two\n• three\n• four\n• five\n• six\n• seven');
    assert.ok(seen.scrollTop > 0, 'the field scrolled down to the new line');
    assert.ok(seen.visible <= seen.pad + 1, 'the new line sits at the bottom of the visible area');

    await page.evaluate(() => {
      const field = document.querySelector('#host .composer-input');
      field.value = '• one\n• two\n• three\n• four\n• five\n• six';
      field.focus();
      field.setSelectionRange(field.value.length, field.value.length);
      field.scrollTop = 0;
    });
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('seven');
    const shifted = await page.evaluate(() => {
      const field = document.querySelector('#host .composer-input');
      return { value: field.value, scrollTop: field.scrollTop, visible: field.scrollHeight - field.scrollTop - field.clientHeight, pad: parseFloat(getComputedStyle(field).paddingBottom) };
    });
    assert.equal(shifted.value, '• one\n• two\n• three\n• four\n• five\n• six\n• seven');
    assert.ok(shifted.scrollTop > 0, 'Shift+Enter also scrolls to the new line');
    assert.ok(shifted.visible <= shifted.pad + 1);
  });
});

test('IME composition is skipped until it ends, and undo reverses a continuation', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.evaluate(() => document.querySelector('#host .composer-input').dispatchEvent(new CompositionEvent('compositionstart')));
    await page.keyboard.type('- ');
    assert.equal(await value(page), '- ', 'no normalization during composition');
    await page.evaluate(() => document.querySelector('#host .composer-input').dispatchEvent(new CompositionEvent('compositionend')));
    await page.waitForFunction(() => document.querySelector('#host .composer-input').value === '• ');

    await fresh(page);
    await page.keyboard.type('- one');
    await page.keyboard.press('Enter');
    await page.keyboard.type('two');
    assert.equal(await value(page), '• one\n• two');
    await page.keyboard.press('Control+z');
    assert.notEqual(await value(page), '• one\n• two', 'undo takes back the last edit');
  });
});

test('fenced code blocks keep typed list markers as written and resume formatting after the fence', async () => {
  await withPage(async (page) => {
    await fresh(page);
    await page.keyboard.type('```yaml');
    await page.keyboard.press('Enter');
    await page.keyboard.type('- name: x');
    assert.equal(await value(page), '```yaml\n- name: x');
    await page.keyboard.press('Enter');
    await page.keyboard.type('other');
    assert.equal(await value(page), '```yaml\n- name: x\nother', 'Enter inside the fence does not continue a list');
    await page.keyboard.press('Enter');
    await page.keyboard.type('```');
    await page.keyboard.press('Enter');
    await page.keyboard.type('- item');
    assert.equal(await value(page), '```yaml\n- name: x\nother\n```\n• item');

    await fresh(page);
    await page.keyboard.type('```');
    await page.keyboard.press('Enter');
    await page.keyboard.type('- abc');
    await page.evaluate(() => { const field = document.querySelector('#host .composer-input'); field.setSelectionRange(6, 6); });
    await page.keyboard.press('Backspace');
    assert.equal(await value(page), '```\n-abc', 'Backspace inside the fence deletes one character instead of the marker');
  });
});
