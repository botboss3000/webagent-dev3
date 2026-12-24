// A non-administrator has no run log, so a queued run waiting to retry its model call (it carries
// an error) must say so; a plain queued run tells the reader it is waiting for the agent.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const PAGE = `<!doctype html><link rel="stylesheet" href="/web/chat/composer-above.css"><link rel="stylesheet" href="/web/chat/session/attachments.css"><div id="root"></div>`
  + `<footer id="composer"><div class="chat-footer-notices" data-composer-keep></div><div class="composer-zones">`
  + `<div class="composer-zone-above">above</div><div class="composer-surface">bar</div></div></footer>`;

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

test('a non-administrator sees a retrying run as an unreachable model, a plain queued run as waiting for the agent', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const label = await page.evaluate(async () => {
    const { mountComposerProgress } = await import('/web/chat/core/composer-progress.js');
    const progress = mountComposerProgress({ host: document.getElementById('root'), isAdmin: () => false });
    progress.open('s1');
    const text = () => document.querySelector('.chat-activity-text').textContent;
    progress.update([{ id: 'r1', session_id: 's1', status: 'queued', error: 'The model is unreachable' }]);
    const retrying = text();
    progress.update([{ id: 'r3', session_id: 's1', status: 'queued', error: "The app's database is busy; a retry is scheduled" }]);
    const database = text();
    progress.update([{ id: 'r4', session_id: 's1', status: 'queued', error: "The app's database is busy; a retry is scheduled", provider_retry_at: Math.floor(Date.now() / 1000) + 65 }]);
    const countdown = text();
    progress.update([{ id: 'r2', session_id: 's1', status: 'queued', error: null }]);
    return { retrying, database, countdown, queued: text() };
  });
  assert.equal(label.retrying, 'The model is unreachable; retrying…');
  assert.match(label.countdown, /^App database busy; retrying in 1:0\d$/);
  assert.equal(label.database, "The app's database is busy; retrying…");
  assert.equal(label.queued, 'Waiting for the agent - your reply will start soon');
  await page.close();
});

test('a queued run with a scheduled attempt counts down to it instead of only waiting', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const shown = await page.evaluate(async () => {
    const { mountComposerProgress } = await import('/web/chat/core/composer-progress.js');
    const progress = mountComposerProgress({ host: document.getElementById('root'), isAdmin: () => false });
    progress.open('s1');
    const at = Math.floor(Date.now() / 1000) + 65;
    progress.update([{ id: 'r1', session_id: 's1', status: 'queued', error: 'No client for this model is connected; the run retries automatically', provider_retry_at: at }]);
    const first = document.querySelector('.chat-activity-text').textContent;
    await new Promise((done) => setTimeout(done, 2100));
    return { first, later: document.querySelector('.chat-activity-text').textContent };
  });
  // The note names the wait and the counter runs down toward the server's next attempt.
  assert.match(shown.first, /^Retrying in 1:0\d$/);
  assert.match(shown.later, /^Retrying in 1:0\d$/);
  assert.notEqual(shown.first, shown.later, 'the countdown ticks');
  await page.close();
});

test('the waiting note shows whole at phone and desktop widths', async () => {
  for (const viewport of [{ width: 390, height: 844 }, { width: 1200, height: 900 }]) {
    const page = await browser.newPage({ viewport });
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.evaluate(async () => {
      const { mountComposerProgress } = await import('/web/chat/core/composer-progress.js');
      const progress = mountComposerProgress({ host: document.getElementById('root'), isAdmin: () => false });
      progress.open('s1');
      progress.update([{ id: 'r1', session_id: 's1', status: 'queued', error: null }]);
    });
    // Measured once the elapsed counter shows, so the widest form of the note is checked.
    await page.waitForFunction(() => / · \d+s$/.test(document.querySelector('.chat-activity-text')?.textContent || ''), null, { timeout: 10000 });
    const shown = await page.evaluate(() => {
      const text = document.querySelector('.chat-activity-text');
      const box = text.getBoundingClientRect();
      return { label: text.textContent, clipped: text.scrollWidth > text.clientWidth + 1,
        inside: box.left >= 0 && box.right <= innerWidth, overflow: document.documentElement.scrollWidth > innerWidth };
    });
    assert.match(shown.label, /^Waiting for the agent - your reply will start soon · \d+s$/);
    assert.equal(shown.clipped, false, `clipped at ${viewport.width}px`);
    assert.equal(shown.inside, true, `outside the screen at ${viewport.width}px`);
    assert.equal(shown.overflow, false);
    await page.close();
  }
});

test('a queued run waiting in the people line shows its place, capped, and wraps whole at phone and desktop widths', async () => {
  for (const viewport of [{ width: 390, height: 844 }, { width: 1200, height: 900 }]) {
    const page = await browser.newPage({ viewport });
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const texts = await page.evaluate(async () => {
      const { mountComposerProgress, ordinal } = await import('/web/chat/core/composer-progress.js');
      const progress = mountComposerProgress({ host: document.getElementById('root'), isAdmin: () => false });
      progress.open('s1');
      progress.update([{ id: 'r1', session_id: 's1', status: 'queued', error: null }]);
      const text = () => document.querySelector('.chat-activity-text').textContent.replace(/ · \d+s$/, '');
      const seen = {};
      for (const place of [3, 1, 21, null]) { progress.line(place); seen[place] = text(); }
      progress.line(21);
      return { seen, ordinals: [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 101, 111].map(ordinal) };
    });
    assert.equal(texts.seen[3], 'You are 3rd in line - your reply will start soon');
    assert.equal(texts.seen[1], 'You are next in line - your reply will start soon');
    assert.equal(texts.seen[21], 'More than 20 people are ahead of you - your reply will start soon');
    assert.equal(texts.seen[null], 'Waiting for the agent - your reply will start soon');
    assert.deepEqual(texts.ordinals, ['1st', '2nd', '3rd', '4th', '11th', '12th', '13th', '21st', '22nd', '23rd', '101st', '111th']);
    // The longest note, with its elapsed counter, stays whole on screen.
    await page.waitForFunction(() => / · \d+s$/.test(document.querySelector('.chat-activity-text')?.textContent || ''), null, { timeout: 10000 });
    const shown = await page.evaluate(() => {
      const text = document.querySelector('.chat-activity-text');
      const box = text.getBoundingClientRect();
      return { wraps: text.classList.contains('wrap'), clipped: text.scrollWidth > text.clientWidth + 1,
        inside: box.left >= 0 && box.right <= innerWidth, overflow: document.documentElement.scrollWidth > innerWidth };
    });
    assert.equal(shown.wraps, true);
    assert.equal(shown.clipped, false, `clipped at ${viewport.width}px`);
    assert.equal(shown.inside, true, `outside the screen at ${viewport.width}px`);
    assert.equal(shown.overflow, false);
    await page.close();
  }
});

test('an approval card in the notices strip takes the place of the composer above band', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const shown = () => page.evaluate(() => getComputedStyle(document.querySelector('.composer-zone-above')).display !== 'none');
  assert.equal(await shown(), true);
  await page.evaluate(() => { const card = document.createElement('section'); card.className = 'chat-action'; document.querySelector('.chat-footer-notices').append(card); });
  assert.equal(await shown(), false);
  await page.evaluate(() => document.querySelector('.chat-action').remove());
  assert.equal(await shown(), true);
  await page.close();
});

test('staged files sit inside the composer bar, follow it across a rebuild and leave the above band shown', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const result = await page.evaluate(async () => {
    const { mountAttachments } = await import('/web/chat/session/attachments.js');
    const composer = document.getElementById('composer');
    const client = { upload: () => new Promise(() => {}), removeUpload: async () => {} };
    const staging = mountAttachments({ surface: document.body, composer, sessionId: 's1', client });
    const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
    const inBar = () => document.querySelector('.chat-staged-files')?.parentElement === composer.querySelector('.composer-surface');
    document.body.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [new File(['x'], 'a.txt', { type: 'text/plain' })] } }));
    await tick();
    const first = inBar();
    const stacked = getComputedStyle(composer.querySelector('.composer-surface')).flexDirection;
    const next = Object.assign(document.createElement('div'), { className: 'composer-surface' });
    composer.querySelector('.composer-surface').replaceWith(next);
    await tick();
    const rebuilt = inBar() && staging.count() === 1;
    const above = getComputedStyle(composer.querySelector('.composer-zone-above')).display !== 'none';
    return { first, stacked, rebuilt, above };
  });
  assert.deepEqual(result, { first: true, stacked: 'column', rebuilt: true, above: true });
  await page.close();
});

test('a file over the size limit is refused with the limit named and never sent', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const result = await page.evaluate(async () => {
    const { mountAttachments } = await import('/web/chat/session/attachments.js');
    const sent = [], notes = [];
    const client = { upload: async (_, body) => { sent.push(body.name); return {}; }, removeUpload: async () => {},
      controls: async () => ({ composer: { attachment_limits: { max_file_size_mb: 2 } } }) };
    const staging = mountAttachments({ surface: document.body, composer: document.getElementById('composer'), sessionId: 's1', client, note: (text) => notes.push(text) });
    const file = (name, bytes) => new File([new Uint8Array(bytes)], name, { type: 'text/plain' });
    const limit = 2 * 1024 * 1024;
    document.body.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [file('fits.txt', limit), file('large.txt', limit + 1)] } }));
    for (let i = 0; i < 100 && !(sent.length && notes.length); i++) await new Promise((resolve) => setTimeout(resolve, 50));
    return { sent, notes, count: staging.count() };
  });
  assert.deepEqual(result, { sent: ['fits.txt'], notes: ['large.txt: larger than the 2 MB limit for one file.'], count: 1 });
  await page.close();
});

test('the first staged file opens the row and only a newly added thumbnail pops in', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const result = await page.evaluate(async () => {
    const { mountAttachments } = await import('/web/chat/session/attachments.js');
    const composer = document.getElementById('composer');
    const client = { upload: () => new Promise(() => {}), removeUpload: async () => {} };
    mountAttachments({ surface: document.body, composer, sessionId: 's1', client });
    const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
    const attach = async (name) => {
      document.body.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [new File(['x'], name, { type: 'text/plain' })] } }));
      await tick();
    };
    const fresh = () => [...document.querySelectorAll('.chat-preview-item')].map((card) => card.classList.contains('is-new'));
    await attach('a.txt');
    const opening = document.querySelector('.chat-staged-files').classList.contains('is-opening');
    const one = fresh();
    // Let the first pop finish (0.12s delay + 0.34s) so only the second file is new.
    await new Promise((resolve) => setTimeout(resolve, 700));
    await attach('b.txt');
    return { opening, one, two: fresh() };
  });
  assert.equal(result.opening, true, 'row opens on the first file');
  assert.deepEqual(result.one, [true], 'first thumbnail pops');
  assert.deepEqual(result.two, [false, true], 'only the second thumbnail pops');
  await page.close();
});

test('removing the last staged file shrinks it out and closes the row before it goes', async () => {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  const result = await page.evaluate(async () => {
    const { mountAttachments } = await import('/web/chat/session/attachments.js');
    const composer = document.getElementById('composer');
    const client = { upload: () => new Promise(() => {}), removeUpload: async () => {} };
    const staging = mountAttachments({ surface: document.body, composer, sessionId: 's1', client });
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    document.body.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [new File(['x'], 'a.txt', { type: 'text/plain' })] } }));
    await wait(700);
    const bar = document.querySelector('.chat-staged-files');
    document.querySelector('.chat-preview-remove').click();
    const leaving = document.querySelector('.chat-preview-item')?.classList.contains('is-leaving') ?? false;
    const closing = bar.classList.contains('is-closing');
    const count = staging.count();
    await wait(600);
    return { leaving, closing, count, cards: bar.childElementCount, hidden: bar.style.display === 'none' };
  });
  assert.equal(result.leaving, true, 'the removed thumbnail shrinks out');
  assert.equal(result.closing, true, 'the last removal closes the row');
  assert.equal(result.count, 0, 'the file leaves the staged list at once');
  assert.equal(result.cards, 0, 'the thumbnail is gone after the animation');
  assert.equal(result.hidden, true, 'the row is hidden after the animation');
  await page.close();
});
