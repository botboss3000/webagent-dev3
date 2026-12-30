// Browser fixture: the web chat renderer is safe for hostile message content. It runs the real
// text.js / bubble.js with the shipped marked and DOMPurify in Chromium, because DOMPurify needs a
// real DOM. Every payload tries to run script (a flag, window.__pwned) or to plant a script, an
// event-handler attribute, or a javascript:/data: link; none may survive, and user text stays text.
// (A bare <form> may survive DOMPurify's defaults; its javascript: action may not, which is checked.)

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
const PAGE = `<!doctype html><meta charset="utf-8"><body><div id="host"></div>
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<script type="module">
import { fillBubble } from '/web/chat/messages/text.js';
import { createBubbleRow } from '/web/chat/messages/bubble.js';
window.fillBubble = fillBubble;
window.createBubbleRow = createBubbleRow;
window.ready = true;
</script>`;

// App-address requests the fixture server saw (any path under /api/), and every path it was asked for.
const apiHits = [];
const allHits = [];

async function withPage(run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname.startsWith('/api/')) apiHits.push(url.pathname);
    allHits.push(url.pathname);
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    try {
      const file = path.join(WEB, '..', path.normalize(url.pathname));
      if (!file.startsWith(WEB)) throw new Error('outside');
      const body = await readFile(file); // read first: a missing file must answer 404, not 200 then 404
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(body);
    } catch { response.writeHead(404); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const page = await browser.newPage();
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    await run(page);
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

// Fills a bubble through `fillBubble` and reports what ended up in the DOM. `libs: false` removes
// marked and DOMPurify first, the plain-text path. A payload that runs sets window.__pwned.
function render(page, role, text, libs = true) {
  return page.evaluate(async ({ role, text, libs }) => {
    window.__pwned = 0;
    const saved = { marked: window.marked, DOMPurify: window.DOMPurify };
    if (!libs) { window.marked = undefined; window.DOMPurify = undefined; }
    const bubble = document.createElement('div');
    document.querySelector('#host').replaceChildren(bubble);
    window.fillBubble(bubble, role, text);
    Object.assign(window, saved);
    await new Promise((resolve) => setTimeout(resolve, 150)); // let any onerror/onload payload fire
    return report(bubble);
    function report(node) {
      const all = [...node.querySelectorAll('*')];
      const handlers = all.flatMap((el) => [...el.attributes].filter((a) => /^on/i.test(a.name)).map((a) => `${el.tagName}.${a.name}`));
      const urls = all.flatMap((el) => ['href', 'src', 'action', 'formaction', 'xlink:href', 'srcdoc'].map((n) => el.getAttribute(n)).filter(Boolean));
      return {
        text: node.textContent, html: node.innerHTML, children: node.childElementCount, pwned: window.__pwned,
        scripts: node.querySelectorAll('script').length,
        active: node.querySelectorAll('script,iframe,object,embed,base,meta,link,style').length,
        styled: node.querySelectorAll('[style]').length,
        handlers, badUrls: urls.filter((u) => /^\s*(javascript|vbscript|data):/i.test(u)),
      };
    }
  }, { role, text, libs });
}

const clean = (r) => {
  assert.equal(r.pwned, 0, 'no payload ran');
  assert.equal(r.active, 0, `no script/iframe/object/embed/base/meta/link/style: ${r.html}`);
  assert.deepEqual(r.handlers, [], 'no on* attributes');
  assert.deepEqual(r.badUrls, [], 'no javascript:, vbscript: or data: URL');
};

const SCRIPT = '<script>unsafe()</script>';

test('plain-text path (no markdown libraries): script text is shown as text, no element', async () => {
  await withPage(async (page) => {
    const r = await render(page, 'agent', SCRIPT, false);
    assert.equal(r.text, SCRIPT);
    assert.equal(r.children, 0);
    assert.equal(r.scripts, 0);
    clean(r);
  });
});

test('plain-text path: markup and handlers stay text too', async () => {
  await withPage(async (page) => {
    const text = '<img src=x onerror="window.__pwned=1"> [a](javascript:window.__pwned=1)';
    const r = await render(page, 'agent', text, false);
    assert.equal(r.text, text);
    assert.equal(r.children, 0);
    clean(r);
  });
});

test('assistant Markdown with a script tag: the element is dropped and nothing runs', async () => {
  await withPage(async (page) => {
    for (const text of [SCRIPT, `hello ${SCRIPT} world`, '<script>window.__pwned=1</script>', '<SCRIPT SRC=//x.test/a.js></SCRIPT>', '<svg><script>window.__pwned=1</script></svg>']) {
      const r = await render(page, 'agent', text);
      assert.equal(r.scripts, 0, text);
      clean(r);
    }
  });
});

test('assistant Markdown: onerror, onclick, onload and similar attributes are stripped', async () => {
  await withPage(async (page) => {
    for (const text of [
      '<img src=x onerror="window.__pwned=1">',
      '<a href="https://example.test" onclick="window.__pwned=1">click</a>',
      '<svg onload="window.__pwned=1"></svg>',
      '<body onload="window.__pwned=1">',
      '<details open ontoggle="window.__pwned=1">x</details>',
      '<div onmouseover="window.__pwned=1" style="position:fixed;inset:0">cover</div>',
      '![x](x" onerror="window.__pwned=1)',
      '<math><mtext><img src=x onerror="window.__pwned=1"></mtext></math>',
    ]) clean(await render(page, 'agent', text));
  });
});

test('assistant Markdown: style attributes are stripped (no layout overlay)', async () => {
  await withPage(async (page) => {
    for (const text of ['<div style="position:fixed;inset:0">cover</div>', 'a <span style="position:fixed;inset:0">x</span>', '<a href="https://example.test" style="position:fixed;inset:0">x</a>']) {
      const r = await render(page, 'agent', text);
      assert.equal(r.styled, 0, `no style attribute: ${r.html}`);
    }
  });
});

test('assistant Markdown: javascript:, vbscript: and data: links and images are not kept', async () => {
  await withPage(async (page) => {
    for (const text of [
      '[x](javascript:window.__pwned=1)',
      '[x](JaVaScRiPt:window.__pwned=1)',
      '[x](&#106;avascript:window.__pwned=1)',
      '<a href="javascript:window.__pwned=1">x</a>',
      '<a href=" javascript:window.__pwned=1">x</a>',
      '[x](data:text/html,<script>window.__pwned=1</script>)',
      '<a href="data:text/html;base64,PHNjcmlwdD53aW5kb3cuX19wd25lZD0xPC9zY3JpcHQ+">x</a>',
      '<iframe src="data:text/html,<script>window.__pwned=1</script>"></iframe>',
      '<iframe srcdoc="<script>window.__pwned=1</script>"></iframe>',
      '<object data="data:text/html,<script>window.__pwned=1</script>"></object>',
      '<embed src="javascript:window.__pwned=1">',
      '<form action="javascript:window.__pwned=1"><button>go</button></form>',
      '![x](javascript:window.__pwned=1)',
    ]) clean(await render(page, 'agent', text));
  });
});

test('assistant Markdown: safe formatting and links still render, and links open safely', async () => {
  await withPage(async (page) => {
    const r = await render(page, 'agent', '**bold** and [site](https://example.test/a)');
    assert.match(r.html, /<strong>bold<\/strong>/);
    const link = await page.evaluate(() => { const a = document.querySelector('#host a'); return { href: a.href, target: a.target, rel: a.rel }; });
    assert.deepEqual(link, { href: 'https://example.test/a', target: '_blank', rel: 'noopener noreferrer' });
  });
});

test('assistant Markdown: images and media never load an app /api/ address by themselves', async () => {
  await withPage(async (page) => {
    apiHits.length = 0;
    const r = await render(page, 'agent', [
      '![x](/api/v3/sessions/s/ui-preview/option-a)',
      '<img src="/api/v3/a"><img srcset="/x.png 1x, /api/v3/b 2x"><img src="/x/../API/v3/c">',
      '<style>@import "/api/v3/g"; div{background:url(/api/v3/h)}</style><div>s</div>',
      '<svg><filter id="f"><feImage href="/api/v3/i"/><feImage xlink:href="/api/v3/j"/></filter><rect filter="url(#f)" width="9" height="9"/></svg>',
      '<video poster="/api/v3/d" src="/api/v3/e"></video><table background="/api/v3/f"><tr><td>t</td></tr></table>',
      '![ok](/web/ok.png)',
    ].join('\n\n'));
    await new Promise((resolve) => setTimeout(resolve, 300));
    assert.deepEqual(apiHits, [], `no /api/ request: ${r.html}`);
    assert.match(r.html, /src="\/web\/ok\.png"/, 'other images keep their address');
  });
});

test('assistant Markdown: maths keeps its TeX (data-tex with backslashes) after sanitising', async () => {
  await withPage(async (page) => {
    const r = await render(page, 'agent', 'Area <span class="md-math" data-tex="\\pi r^2">x</span>\n\n<div class="md-math md-math-block" data-tex="\\frac{1}{2}" data-display="true">y</div>');
    clean(r);
    const kept = await page.evaluate(() => [...document.querySelectorAll('#host .md-math')].map(el => [el.dataset.tex, el.dataset.display || '']));
    assert.deepEqual(kept, [['\\pi r^2', ''], ['\\frac{1}{2}', 'true']], r.html);
  });
});

test('assistant Markdown: an attachment content image loads, an /app image does not', async () => {
  await withPage(async (page) => {
    apiHits.length = 0;
    allHits.length = 0;
    const content = '/api/v3/sessions/s1/attachments/f1/content';
    const r = await render(page, 'agent', `![file](${content})\n\n![app](/app)`);
    await new Promise((resolve) => setTimeout(resolve, 300));
    // The fixture answers 404 for the missing file; the request still reached it.
    assert.deepEqual(apiHits, [content], `the attachment loads: ${r.html}`);
    assert.ok(!allHits.includes('/app'), `no /app request: ${allHits.join(', ')}`);
    assert.match(r.html, /src="\/api\/v3\/sessions\/s1\/attachments\/f1\/content"/);
    assert.doesNotMatch(r.html, /src="\/app"/);
  });
});

test('user messages: hostile content is sanitized Markdown with the libraries, plain text without them', async () => {
  await withPage(async (page) => {
    for (const text of [SCRIPT, '<img src=x onerror="window.__pwned=1">', '**not bold** [x](javascript:window.__pwned=1)', '<a href="javascript:window.__pwned=1">x</a>']) {
      const rich = await render(page, 'user', text, true);
      clean(rich);
      const plain = await render(page, 'user', text, false);
      assert.equal(plain.text, text);
      assert.equal(plain.children, 0);
      clean(plain);
    }
  });
});

test('user Markdown renders formatting and lists, with no maths typesetting', async () => {
  await withPage(async (page) => {
    const r = await render(page, 'user', '**bold** and a [site](https://example.test/a)\n\n- one\n- two');
    clean(r);
    assert.match(r.html, /<strong>bold<\/strong>/);
    assert.match(r.html, /<ul>[\s\S]*<li>one<\/li>[\s\S]*<li>two<\/li>/);
    const link = await page.evaluate(() => { const a = document.querySelector('#host a'); return { href: a.href, target: a.target, rel: a.rel }; });
    assert.deepEqual(link, { href: 'https://example.test/a', target: '_blank', rel: 'noopener noreferrer' });
    const maths = await render(page, 'user', 'Area $x^2$ and \\(y\\)');
    clean(maths);
    assert.doesNotMatch(maths.html, /md-math|katex/);
  });
});

test('whole rows built by createBubbleRow: user and assistant bodies are safe', async () => {
  await withPage(async (page) => {
    const rows = await page.evaluate(async ({ SCRIPT }) => {
      window.__pwned = 0;
      const host = document.querySelector('#host');
      const make = (role, content) => window.createBubbleRow({ id: `m-${role}`, role, content }, { spec: {}, how: {}, paintSurface: null, host });
      const out = {};
      for (const [role, content] of [['user', SCRIPT], ['assistant', `${SCRIPT}<img src=x onerror="window.__pwned=1">`]]) {
        const row = make(role, content);
        host.replaceChildren(row);
        await new Promise((resolve) => setTimeout(resolve, 150));
        const bubble = row.querySelector('.bubble');
        out[role] = { text: bubble.textContent, children: bubble.childElementCount, scripts: row.querySelectorAll('script').length, handlers: row.querySelectorAll('[onerror],[onclick],[onload]').length, pwned: window.__pwned };
      }
      return out;
    }, { SCRIPT });
    assert.equal(rows.user.scripts, 0);
    assert.equal(rows.user.handlers, 0);
    assert.equal(rows.user.pwned, 0);
    assert.equal(rows.assistant.scripts, 0);
    assert.equal(rows.assistant.handlers, 0);
    assert.equal(rows.assistant.pwned, 0);
  });
});
