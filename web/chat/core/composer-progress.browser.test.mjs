// A non-administrator has no run log, so a queued run waiting to retry its model call (it carries
// an error) must say so instead of a bare "Queued…" that never ends.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const PAGE = `<!doctype html><div id="root"><div id="chat-input-area"><div id="chat-above-pill"></div><div id="chat-input-row"></div></div></div>`;

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  if (url.pathname === '/') { response.writeHead(200, { 'content-type': 'text/html' }); return response.end(PAGE); }
  try {
    const file = path.resolve(WEB, '.' + url.pathname.replace(/^\/web/, ''));
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': file.endsWith('.css') ? 'text/css' : 'text/javascript' });
    response.end(body);
  } catch { response.writeHead(404); response.end(''); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

test('a non-administrator sees a retrying run as an unreachable model, a plain queued run as queued', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const label = await page.evaluate(async () => {
    const { mountComposerProgress } = await import('/web/chat/core/composer-progress.js');
    const profile = { idle_footer: { above_pill: { rows: [{ center: ['activity'] }] } } };
    const progress = mountComposerProgress({ root: document.getElementById('root'), getProfile: () => profile, isAdmin: () => false });
    progress.open('s1');
    const text = () => document.querySelector('.chat-activity-text').textContent;
    progress.update([{ id: 'r1', session_id: 's1', status: 'queued', error: 'The model is unreachable' }]);
    const retrying = text();
    progress.update([{ id: 'r2', session_id: 's1', status: 'queued', error: null }]);
    return { retrying, queued: text() };
  });
  assert.equal(label.retrying, 'The model is unreachable; retrying…');
  assert.equal(label.queued, 'Queued…');
  await page.close();
});
