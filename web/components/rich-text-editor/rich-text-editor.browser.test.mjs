// Browser fixture: the Markdown editor's list formatting. It shows and continues the centered-dot
// bullet, keeps code fences as written, stores "- " bullets, and keeps Enter, Shift+Enter,
// Backspace, the toolbar, maxLength and undo working in a contenteditable field.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<body><div id="host"></div>
<script type="module">
import { createRichTextEditor } from '/web/components/rich-text-editor/rich-text-editor.js';
window.createRichTextEditor = createRichTextEditor;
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
    const context = await browser.newContext({ viewport: { width: 800, height: 700 } });
    const page = await context.newPage();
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

// Mounts one editor into #host; returns its value through the editor's own API and its visible text.
async function mount(page, options = {}) {
  await page.evaluate((options) => {
    document.querySelector('#host').replaceChildren();
    window.editor = window.createRichTextEditor(options);
    document.querySelector('#host').append(window.editor.element);
  }, options);
}
const area = page => page.locator('.rte-doc');
const shown = page => page.evaluate(() => window.editor.area.innerText.replace(/\n$/, ''));
const stored = page => page.evaluate(() => window.editor.getValue());
const type = async (page, text) => { await area(page).click(); await page.keyboard.type(text); };

test('bullet lines show the centered dot on load, read-only and through setValue, and store "- "', async () => {
  await withPage(async (page) => {
    await mount(page, { value: '- one\n- two\n* three\n+ four\n\n```\n- code\n```' });
    assert.equal(await shown(page), '• one\n• two\n• three\n• four\n\n```\n- code\n```');
    assert.equal(await stored(page), '- one\n- two\n- three\n- four\n\n```\n- code\n```');
    await mount(page, { value: '- read only', readOnly: true });
    assert.equal(await shown(page), '• read only');
    await page.evaluate(() => window.editor.setValue('- changed\n- lines'));
    assert.equal(await shown(page), '• changed\n• lines');
    assert.equal(await stored(page), '- changed\n- lines');
  });
});

test('typing triggers normalizes to the centered dot and the next number, and stores Markdown', async () => {
  await withPage(async (page) => {
    await mount(page, {});
    await type(page, '- ');
    assert.equal(await shown(page), '• ');
    await page.keyboard.type('first');
    await page.keyboard.press('Enter');
    await page.keyboard.type('second');
    assert.equal(await shown(page), '• first\n• second');
    assert.equal(await stored(page), '- first\n- second');
    await page.keyboard.press('Enter');
    await page.keyboard.press('Enter');
    assert.equal(await stored(page), '- first\n- second\n');

    await mount(page, {});
    await type(page, '1) one');
    await page.keyboard.press('Enter');
    await page.keyboard.type('two');
    assert.equal(await shown(page), '1. one\n2. two');
    assert.equal(await stored(page), '1. one\n2. two');
  });
});

test('an ordered trigger formats its line as soon as the space is typed, before any next line', async () => {
  await withPage(async (page) => {
    await mount(page, {});
    await area(page).click();
    await page.keyboard.press('1');
    assert.equal(await shown(page), '1');
    await page.keyboard.press(')');
    assert.equal(await shown(page), '1)');
    await page.keyboard.press('Space');
    assert.equal(await shown(page), '1. ', 'the ordered marker formats on the space itself');
    await page.keyboard.type('one');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('two');
    assert.equal(await shown(page), '1. one\n2. two');
    assert.equal(await stored(page), '1. one\n2. two');
  });
});

test('a continuation scrolls the editor down so the new line is visible', async () => {
  await withPage(async (page) => {
    await mount(page, { minHeight: 40, maxHeight: 60, value: '- one\n- two\n- three\n- four\n- five\n- six' });
    await page.evaluate(() => {
      const doc = window.editor.area;
      doc.focus();
      const range = document.createRange();
      range.selectNodeContents(doc);
      range.collapse(false);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      doc.scrollTop = 0;
    });
    await page.keyboard.press('Enter');
    await page.keyboard.type('seven');
    const seen = await page.evaluate(() => {
      const doc = window.editor.area;
      return { text: window.editor.getValue(), scrollTop: doc.scrollTop, visible: doc.scrollHeight - doc.scrollTop - doc.clientHeight, pad: parseFloat(getComputedStyle(doc).paddingBottom) };
    });
    assert.equal(seen.text, '- one\n- two\n- three\n- four\n- five\n- six\n- seven');
    assert.ok(seen.scrollTop > 0, 'the editor scrolled down to the new line');
    assert.ok(seen.visible <= seen.pad + 1, 'the new line sits at the bottom of the visible area');
  });
});

test('exiting a list in a scrolled editor keeps the caret line in view, and Backspace after a marker does too', async () => {
  await withPage(async (page) => {
    const caretView = () => page.evaluate(() => {
      const doc = window.editor.area;
      const box = doc.getBoundingClientRect();
      const lineHeight = parseFloat(getComputedStyle(doc).lineHeight) || 16;
      const range = getSelection().getRangeAt(0);
      const first = range.getClientRects()[0];
      let top;
      let bottom;
      if (first && (first.width || first.height || first.top || first.bottom)) {
        top = first.top;
        bottom = first.height ? first.bottom : first.top + lineHeight;
      } else {
        const node = range.startContainer;
        let element = null;
        if (node.nodeType === Node.ELEMENT_NODE) {
          const child = node.childNodes[range.startOffset] || node.childNodes[range.startOffset - 1] || null;
          element = child ? (child.nodeType === Node.ELEMENT_NODE ? child : child.parentElement) : (node !== doc ? node : null);
        } else if (node.nodeType === Node.TEXT_NODE) {
          element = node.parentElement;
        }
        const rect = element ? element.getBoundingClientRect() : null;
        top = rect ? rect.top : null;
        bottom = rect ? rect.top + lineHeight : null;
      }
      return { text: window.editor.getValue(), scrollTop: doc.scrollTop, boxTop: box.top, boxBottom: box.bottom, top, bottom };
    });
    const atEnd = () => page.evaluate(() => {
      const doc = window.editor.area;
      doc.focus();
      const range = document.createRange();
      range.selectNodeContents(doc);
      range.collapse(false);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      doc.scrollTop = doc.scrollHeight;
    });
    await page.evaluate(() => { document.querySelector('#host').style.paddingTop = '200px'; });
    const LONG = '- one\n- two\n- three\n- four\n- five\n- six';

    await mount(page, { minHeight: 40, maxHeight: 60, value: LONG });
    await atEnd();
    assert.ok(await page.evaluate(() => window.editor.area.scrollTop) > 0, 'the editor starts scrolled to the end');
    await page.keyboard.press('Enter');
    await page.keyboard.press('Enter');
    const exited = await caretView();
    assert.equal(exited.text, LONG + '\n');
    assert.ok(exited.scrollTop > 0, 'exiting the list keeps the editor scrolled down');
    assert.ok(exited.top >= exited.boxTop - 1 && exited.bottom <= exited.boxBottom + 1, `the empty line stays in view (${JSON.stringify(exited)})`);

    await mount(page, { minHeight: 40, maxHeight: 60, value: LONG });
    await atEnd();
    await page.keyboard.press('Enter');
    await page.keyboard.type('seven');
    await page.evaluate(() => { window.editor.area.scrollTop = window.editor.area.scrollHeight; });
    await page.keyboard.press('Home');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    const before = await page.evaluate(() => window.editor.area.scrollTop);
    assert.ok(before > 0);
    await page.keyboard.press('Backspace');
    const removed = await caretView();
    assert.equal(removed.text, LONG + '\nseven');
    assert.ok(removed.scrollTop >= before - 1 && removed.scrollTop > 0, 'removing the marker keeps the editor scrolled down');
    assert.ok(removed.top >= removed.boxTop - 1 && removed.bottom <= removed.boxBottom + 1, `the line stays in view (${JSON.stringify(removed)})`);
  });
});

test('Enter exits an empty item, Shift+Enter continues the list and Backspace removes a marker', async () => {
  await withPage(async (page) => {
    await mount(page, {});
    await type(page, '- item');
    await page.keyboard.press('Enter');
    await page.keyboard.press('Enter');
    assert.equal(await stored(page), '- item\n');
    await page.keyboard.type('plain');
    assert.equal(await stored(page), '- item\nplain');

    await mount(page, {});
    await type(page, '- soft');
    await page.keyboard.press('Shift+Enter');
    await page.keyboard.type('line');
    assert.equal(await shown(page), '• soft\n• line');
    assert.equal(await stored(page), '- soft\n- line');

    await mount(page, {});
    await type(page, '- abc');
    await page.keyboard.press('Home');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('Backspace');
    assert.equal(await shown(page), 'abc');
    assert.equal(await stored(page), 'abc');
  });
});

test('paste is never reformatted, the toolbar inserts the centered dot and maxLength blocks list edits', async () => {
  await withPage(async (page) => {
    await mount(page, {});
    await area(page).click();
    await page.evaluate(() => navigator.clipboard?.writeText('- pasted\n- lines'));
    await page.keyboard.press('Control+V');
    assert.equal(await stored(page), '- pasted\n- lines');

    await mount(page, { value: 'x' });
    await area(page).click();
    await page.evaluate(() => {
      window.editor.area.focus();
      const range = document.createRange();
      range.selectNodeContents(window.editor.area);
      range.collapse(true);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      window.editor.element.setAttribute('data-bar-open', '');
    });
    await page.locator('[data-tool="bullet"]').click();
    assert.equal(await shown(page), '• x');
    assert.equal(await stored(page), '- x');

    await mount(page, { maxLength: 10 });
    await type(page, '- 12345678');
    assert.equal(await stored(page), '- 12345678');
    await page.keyboard.press('Enter');
    assert.equal(await stored(page), '- 12345678', 'the continuation respects maxLength');
  });
});

test('undo reverses a list continuation and onChange receives stored Markdown', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => {
      document.querySelector('#host').replaceChildren();
      window.editor = window.createRichTextEditor({ value: '- one', onChange: (next) => { window.lastChange = next; } });
      document.querySelector('#host').append(window.editor.element);
    });
    await area(page).click();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await page.keyboard.type('two');
    assert.equal(await stored(page), '- one\n- two');
    assert.equal(await page.evaluate(() => window.lastChange.replace(/\n$/, '')), '- one\n- two');
    await page.keyboard.press('Control+z');
    assert.notEqual(await stored(page), '- one\n- two', 'undo takes back the typed text and continuation');
  });
});

test('fenced code blocks keep typed markers and bullet lines as written, and resume after the fence', async () => {
  await withPage(async (page) => {
    await mount(page, {});
    await type(page, '```yaml');
    await page.keyboard.press('Enter');
    await page.keyboard.type('- name: x');
    assert.equal(await shown(page), '```yaml\n- name: x');
    assert.equal(await stored(page), '```yaml\n- name: x');
    await page.keyboard.press('Enter');
    await page.keyboard.type('```');
    await page.keyboard.press('Enter');
    await page.keyboard.type('- item');
    assert.equal(await shown(page), '```yaml\n- name: x\n```\n• item');
    assert.equal(await stored(page), '```yaml\n- name: x\n```\n- item');

    await mount(page, { value: '````\n```\n* keep\n````\n* show' });
    assert.equal(await shown(page), '````\n```\n* keep\n````\n• show');
    assert.equal(await stored(page), '````\n```\n* keep\n````\n- show');

    await mount(page, { value: '```code```\n• store' });
    assert.equal(await stored(page), '```code```\n- store', 'a one-line backtick run opens no fence');
  });
});

test('a narrow toolbar scrolls as a shared carousel and its chevrons keep the caret', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => { document.querySelector('#host').style.width = '200px'; });
    await mount(page, { value: 'x' });
    await area(page).click();
    await page.evaluate(() => {
      window.editor.area.focus();
      const range = document.createRange();
      range.selectNodeContents(window.editor.area);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      window.editor.element.setAttribute('data-bar-open', '');
    });
    await page.waitForFunction(() => {
      const bar = document.querySelector('.rte-bar');
      return bar?.parentElement?.classList.contains('carousel-host') && bar.scrollWidth > bar.clientWidth + 1
        && !bar.parentElement.querySelector('.carousel-chevron-right')?.hidden;
    });
    const seen = await page.evaluate(() => {
      const bar = document.querySelector('.rte-bar'), host = bar.parentElement;
      return { carousel: bar.classList.contains('carousel'), host: host.classList.contains('carousel-host'),
        fadeRight: bar.classList.contains('carousel-fade-right'), buttons: host.querySelectorAll('.carousel-chevron').length,
        inside: [...host.querySelectorAll('.carousel-chevron')].some((button) => bar.contains(button)) };
    });
    assert.deepEqual(seen, { carousel: true, host: true, fadeRight: true, buttons: 2, inside: false });
    await page.locator('.carousel-chevron-right').click();
    await page.waitForFunction(() => document.querySelector('.rte-bar').scrollLeft > 0);
    await page.locator('[data-tool="bold"]').click();
    assert.equal(await stored(page), '**x**', 'the selection survives the chevron press');
  });
});
