// Browser fixture: user bubbles render sanitized Markdown without maths typesetting, agent bubbles
// keep the maths pipeline, one shared stylesheet gives every rendered Markdown surface the same
// centered-dot bullet and hanging indent, and a long Markdown user bubble still folds by height.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">
<link rel="stylesheet" href="/web/chat/messages/messages.css">
<link rel="stylesheet" href="/web/shared-assets/shared/css/markdown.css">
<style>body{margin:0}#host{width:640px;padding:16px}.bubble{--font-body:14px;font-size:14px;line-height:1.4}</style>
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><div id="host"></div>
<script type="module">
import { fillBubble } from '/web/chat/messages/text.js';
import { createBubbleRow } from '/web/chat/messages/bubble.js';
window.fillBubble = fillBubble;
window.createBubbleRow = createBubbleRow;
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
    const page = await browser.newPage({ viewport: { width: 900, height: 800 } });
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

test('user bubbles render Markdown lists and formatting without maths typesetting, agent bubbles keep maths', async () => {
  await withPage(async (page) => {
    const result = await page.evaluate(() => {
      const host = document.querySelector('#host');
      const bubble = document.createElement('div');
      bubble.className = 'bubble bubble-user';
      host.replaceChildren(bubble);
      window.fillBubble(bubble, 'user', '**bold**\n\n- one\n- two\n\n1. first\n2. second\n\nArea $x^2$');
      const user = {
        strong: bubble.querySelector('strong')?.textContent,
        ul: [...bubble.querySelectorAll('ul > li')].map((li) => li.textContent),
        ol: [...bubble.querySelectorAll('ol > li')].map((li) => li.textContent),
        maths: bubble.querySelectorAll('.md-math, .katex').length,
        text: bubble.textContent,
      };
      const agent = document.createElement('div');
      agent.className = 'bubble bubble-agent';
      host.append(agent);
      window.fillBubble(agent, 'agent', 'Area $x^2$');
      return { user, agentMaths: agent.querySelectorAll('.md-math').length };
    });
    assert.equal(result.user.strong, 'bold');
    assert.deepEqual(result.user.ul, ['one', 'two']);
    assert.deepEqual(result.user.ol, ['first', 'second']);
    assert.equal(result.user.maths, 0);
    assert.match(result.user.text, /Area \$x\^2\$/);
    assert.equal(result.agentMaths, 1, 'agent replies still take the maths pipeline');
  });
});

test('one shared stylesheet gives every Markdown surface the same centered-dot bullets and hanging indent', async () => {
  await withPage(async (page) => {
    const styles = await page.evaluate(() => {
      const host = document.querySelector('#host');
      host.replaceChildren();
      const surfaces = ['bubble-md', 'v2-mini-content', 'files-markdown-preview', 'wiki-reader-body', 'wa-wiki-reader-body'];
      const out = {};
      for (const name of surfaces) {
        const box = document.createElement('div');
        box.className = name;
        box.innerHTML = '<ul><li>one</li></ul><ol><li>two</li></ol>';
        host.append(box);
        const ul = box.querySelector('ul'), ol = box.querySelector('ol');
        const read = (el) => {
          const style = getComputedStyle(el);
          const size = parseFloat(style.fontSize);
          return { type: style.listStyleType, indent: parseFloat(style.paddingInlineStart) / size };
        };
        out[name] = { ul: read(ul), ol: read(ol) };
      }
      return out;
    });
    for (const [name, surface] of Object.entries(styles)) {
      assert.equal(surface.ul.type, 'disc', name + ' bullet');
      assert.equal(surface.ol.type, 'decimal', name + ' ordered');
      assert.ok(Math.abs(surface.ul.indent - 1.4) < 0.05, name + ' indent ' + surface.ul.indent);
      assert.ok(Math.abs(surface.ol.indent - 1.4) < 0.05, name + ' ordered indent ' + surface.ol.indent);
    }
  });
});

test('a long Markdown user bubble folds by height with See more and expands again', async () => {
  await withPage(async (page) => {
    const result = await page.evaluate(async () => {
      const host = document.querySelector('#host');
      host.replaceChildren();
      const transcript = document.createElement('div');
      transcript.className = 'chat-messages';
      host.append(transcript);
      const lines = Array.from({ length: 12 }, (_, index) => '- item ' + (index + 1)).join('\n');
      const row = window.createBubbleRow({ id: 'm1', role: 'user', content: lines },
        { spec: { user: {}, user_clamp: { enabled: true, max_lines: 3, expand_label: 'See more', collapse_label: 'Show less' } }, how: {}, paintSurface: null, host: transcript });
      transcript.append(row);
      await new Promise((resolve) => setTimeout(resolve, 200));
      const toggle = row.querySelector('.user-clamp-toggle');
      const text = row.querySelector('.bubble-clamp-text');
      const bubble = row.querySelector('.bubble');
      const lineHeight = parseFloat(getComputedStyle(bubble).lineHeight) || 20;
      const folded = { hasToggle: !!toggle, label: toggle?.textContent, height: text?.getBoundingClientRect().height, lineHeight,
        listItems: text?.querySelectorAll('li').length, expanded: text?.classList.contains('is-expanded') };
      toggle?.click();
      await new Promise((resolve) => setTimeout(resolve, 50));
      const opened = { label: toggle?.textContent, height: text?.getBoundingClientRect().height, expanded: text?.classList.contains('is-expanded') };
      return { folded, opened };
    });
    assert.equal(result.folded.hasToggle, true);
    assert.equal(result.folded.label, 'See more');
    assert.equal(result.folded.expanded, false);
    assert.equal(result.folded.listItems, 12);
    assert.ok(result.folded.height <= result.folded.lineHeight * 3 + 2, 'folded height ' + result.folded.height + ' vs line ' + result.folded.lineHeight);
    assert.equal(result.opened.expanded, true);
    assert.equal(result.opened.label, 'Show less');
    assert.ok(result.opened.height > result.folded.height + 20, 'expanding shows the rest');
  });
});
