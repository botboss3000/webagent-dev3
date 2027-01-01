// How a picture for the agent is made (screenshot.js `develop`), in a real worker: covered where it must be, and small enough to send.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const WORKER = `import { develop } from '/web/pages/agent/browser/screenshot.js';
self.onmessage = async ({ data: { width, height, noise, boxes, scale } }) => {
  const image = new ImageData(width, height);
  for (let at = 0; at < image.data.length; at += 65536) if (noise) crypto.getRandomValues(image.data.subarray(at, at + 65536)); else image.data.fill(255, at, at + 65536);
  for (let at = 3; at < image.data.length; at += 4) image.data[at] = 255;
  try { self.postMessage(await develop(image, boxes, scale)); } catch (error) { self.postMessage({ error: error.message }); }
};`;
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/') { res.setHeader('content-type', 'text/html'); res.end('<!doctype html>'); return; }
  res.setHeader('content-type', 'text/javascript');
  if (pathname === '/worker.js') { res.end(WORKER); return; }
  const file = path.resolve(root, '.' + pathname);
  if (!file.startsWith(root + '/web/')) { res.statusCode = 404; res.end(); return; }
  res.end(await fs.readFile(file).catch(() => { res.statusCode = 404; return ''; }));
});
await new Promise((done) => { server.listen(0, '127.0.0.1', done); });
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  const page = await browser.newPage();
  await page.goto('http://127.0.0.1:' + server.address().port);
  /** What develop() made, and its colour at some points. */
  const make = (asked, points = []) => page.evaluate(async ([given, at]) => {
    const worker = new Worker('/worker.js', { type: 'module' });
    const made = await new Promise((done, fail) => { worker.onmessage = ({ data }) => done(data); worker.onerror = (event) => fail(Error(event.message)); worker.postMessage(given); });
    worker.terminate();
    if (made.error) return made;
    const picture = await createImageBitmap(await (await fetch(`data:${made.mime};base64,${made.image}`)).blob());
    const paper = new OffscreenCanvas(picture.width, picture.height).getContext('2d');
    paper.drawImage(picture, 0, 0);
    return { ...made, length: made.image.length, real: [picture.width, picture.height], colours: at.map(([x, y]) => [...paper.getImageData(x, y, 1, 1).data.slice(0, 3)]) };
  }, [asked, points]);

  const plain = await make({ width: 800, height: 600, scale: 2, boxes: [{ x: 50.4, y: 20, width: 100, height: 30.2 }] }, [[200, 70], [303, 103], [10, 10], [310, 70]]);
  assert.equal(plain.mime, 'image/png');
  assert.deepEqual(plain.real, [800, 600]);
  const grey = [138, 138, 138];
  const white = [255, 255, 255];
  assert.deepEqual(plain.colours, [grey, white, white, white]);
  assert.ok((await make({ width: 800, height: 600, scale: 2, boxes: [{ x: 50, y: 20, width: 100, height: 30 }] }, [[100, 40], [299, 99]])).colours.every((colour) => colour.every((part) => part === 138)), 'to the edge');

  // A phone's whole screen and a wide window, as hard to make small as pictures get.
  for (const [width, height] of [[780, 1688], [2560, 1440], [560, 2400]]) {
    const made = await make({ width, height, noise: true, scale: 1, boxes: [] });
    assert.equal(made.error, undefined, `${width}x${height}`);
    assert.ok(made.length <= 150_000, `${width}x${height}: ${made.length}`);
    assert.deepEqual(made.real, [made.width, made.height]);
    assert.ok(made.width <= 1280 && made.height <= 4096);
  }

  // The script that says when a page shows a password in plain letters.
  const told = await page.evaluate(async (module) => {
    const { REVEALED, WATCH_SECRETS } = await import(module);
    let count = 0;
    globalThis[REVEALED] = () => { count++; };
    (0, eval)(WATCH_SECRETS);
    const after = (change, type = 'password') => { const field = document.createElement('input'); field.type = type; count = 0; change(field); return count > 0; };
    // The rarer ways are told a moment later, for a field on the page or in a closed part of it.
    const later = async (change, type = 'password', closed = false) => {
      const home = document.body.appendChild(document.createElement('div'));
      const field = (closed ? home.attachShadow({ mode: 'closed' }) : home).appendChild(document.createElement('input'));
      field.setAttribute('type', type);
      await 0;
      count = 0;
      change(field);
      await 0;
      home.remove();
      return count > 0;
    };
    const byNamespace = (f) => f.setAttributeNS(null, 'type', 'text');
    const rare = [byNamespace, (f) => f.toggleAttribute('type'), (f) => f.removeAttributeNS(null, 'type'), (f) => { f.getAttributeNode('type').value = 'text'; }, (f) => { f.attributes.type.textContent = 'text'; }, (f) => f.attributes.removeNamedItem('type')];
    return {
      rare: [...await rare.reduce(async (done, change) => [...await done, await later(change)], []), await later(byNamespace, 'password', true)],
      rareOther: [await later(byNamespace, 'email'), await later((f) => f.setAttributeNS(null, 'type', 'password'))],
      hidden: !(REVEALED in globalThis),
      shown: [(f) => { f.type = 'text'; }, (f) => f.setAttribute('type', 'text'), (f) => f.setAttribute('TYPE', 'text'), (f) => f.setAttribute({ toString: () => 'type' }, 'text'), (f) => f.removeAttribute('type')].map((change) => after(change)),
      other: [after((f) => f.setAttribute('name', 'x')), after((f) => f.setAttribute('type', 'password')), after((f) => { f.type = 'text'; }, 'email')],
      works: (() => { const box = document.createElement('div'); box.setAttribute('class', 'a'); box.setAttribute('type', 'b'); return box.outerHTML; })(),
    };
  }, '/web/pages/agent/browser/screenshot.js');
  assert.deepEqual(told, { rare: Array(7).fill(true), rareOther: [false, false], hidden: true, shown: [true, true, true, true, true], other: [false, false, false], works: '<div class="a" type="b"></div>' });
  console.log('ok: the picture for the agent');
} finally {
  await browser.close();
  server.close();
}
