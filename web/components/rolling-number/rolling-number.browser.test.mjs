// The digits roll up as the count grows and down as it shrinks, then rest on the new number; with motion reduced it is there at once.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/') { res.setHeader('content-type', 'text/html'); return res.end('<!doctype html><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><div id="host" style="width:300px"></div>'); }
  try {
    res.setHeader('content-type', pathname.endsWith('.css') ? 'text/css' : 'text/javascript');
    res.end(await fs.readFile(path.join(root, path.normalize(pathname))));
  } catch { res.statusCode = 404; res.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  for (const reducedMotion of ['no-preference', 'reduce']) {
    const page = await (await browser.newContext({ reducedMotion, viewport: { width: 390, height: 800 } })).newPage();
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    const seen = await page.evaluate(async () => {
      const { createTextArea } = await import('/web/components/config-controls/config-controls.js');
      const field = createTextArea({ label: 'Text', value: 'x'.repeat(9), maxLength: 500 });
      document.getElementById('host').append(field.element);
      await new Promise((resolve) => setTimeout(resolve, 300));
      const shift = () => [...field.element.querySelectorAll('.rolling-strip')].map((strip) => new DOMMatrix(getComputedStyle(strip).transform).m42);
      const type = async (text) => {
        field.input.value = text; field.input.dispatchEvent(new Event('input', { bubbles: true }));
        const from = shift(); await new Promise((resolve) => setTimeout(resolve, 60)); const way = shift();
        await new Promise((resolve) => setTimeout(resolve, 500));
        return { from, way, rest: shift(), text: field.element.querySelector('.ctl-area-count').innerText.replace(/\s+/g, '') };
      };
      const box = field.element.getBoundingClientRect(), count = field.element.querySelector('.ctl-area-count').getBoundingClientRect();
      return { grown: await type('x'.repeat(10)), shrunk: await type('x'.repeat(8)), corner: [box.right - count.right, box.bottom - count.bottom],
        beside: (([line, grip]) => [grip.left - line.right, (grip.top + grip.bottom - line.top - line.bottom) / 2])(
          [field.element.querySelector('.ctl-area-count > :last-child'), field.element.querySelector('.ctl-area-grip svg')].map((part) => part.getBoundingClientRect())) };
    });
    assert.equal(seen.grown.text, '10/500'); assert.equal(seen.shrunk.text, '8/500');
    assert.ok(seen.grown.rest.concat(seen.shrunk.rest).every((y) => y === 0), 'at rest: ' + JSON.stringify(seen));
    assert.ok(seen.corner.every((gap) => gap >= 0 && gap < 16), 'the count is at the bottom right: ' + seen.corner);
    assert.ok(seen.beside[0] >= 2 && seen.beside[0] < 12 && Math.abs(seen.beside[1]) < 1.5, 'the resize corner is beside the count, on its line: ' + seen.beside);
    if (reducedMotion === 'reduce') { assert.ok(seen.grown.way.every((y) => y === 0)); continue; }
    assert.ok(seen.grown.way.at(-1) < seen.grown.from.at(-1), 'it rolls up as the count grows');
    assert.ok(seen.shrunk.way.at(-1) > seen.shrunk.from.at(-1), 'and down as it shrinks');
  }
} finally { await browser.close(); server.close(); }
