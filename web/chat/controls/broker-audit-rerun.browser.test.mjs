// The Broker card of a task whose build auditor gave no verdict: it offers "Run the auditor again", shows a refusal
// in the broker's own words, and drops the question once the auditor runs. Runs the real chip against a static server.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><body></body>');
      return;
    }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch {
    res.statusCode = 404;
    res.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 800 }]) {
    const page = await browser.newPage({ viewport });
    await page.clock.install();
    page.setDefaultTimeout(6000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async () => {
      for (const href of ['/web/boot/boot.css', '/web/components/button/button.css', '/web/components/config-controls/config-controls.css', '/web/chat/controls/broker-chip.css']) {
        const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href });
        await new Promise((done) => { link.onload = done; link.onerror = done; document.head.append(link); });
      }
      const { createBrokerChip } = await import('/web/chat/controls/broker-chip.js');
      window.sent = []; window.notes = []; window.refuse = true; window.waits = false; window.status = 'parked';
      const task = { task_id: 'fix-login', name: 'Fix the login', status: 'parked', updated_at: 1 };
      const request = async (url, method = 'GET') => {
        if (method === 'POST') {
          window.sent.push(url);
          if (window.refuse) throw Error("this stage's auditor gave no verdict more than 2 times, so it cannot run again; its open question is the user's to answer");
          window.waits = false;
          return { task_id: 'fix-login', state: 'building' };
        }
        if (url.endsWith('/build-tasks')) return { tasks: [task] };
        window.reads = (window.reads || 0) + 1;
        await new Promise((done) => queueMicrotask(done));
        return { can_control: true, audit_rerun: window.waits, now: Date.now() / 1000,
          task: { ...task, jobs: [{ job_id: 'job-12345678', kind: 'build', status: window.status, snapshot: { job_seconds: 600, job_normal: [300, 900], remaining_seconds: [0, 0] } }] } };
      };
      const host = document.createElement('div');
      document.body.append(host);
      const chip = createBrokerChip({ request, note: (text) => window.notes.push(text), host });
      chip.open('chat-1');
      window.chip = chip;
    });
    await page.waitForFunction(() => window.chip.summary() === '1');
    await page.evaluate(() => window.chip.panel());
    const button = page.getByRole('button', { name: 'Run the auditor again' });
    await page.locator('.broker-job').waitFor();
    assert.match(await page.locator('.broker-job').textContent(), /Waiting for its audit/);
    assert.doesNotMatch(await page.locator('.broker-summary').textContent(), /past normal/);
    assert.equal(await button.count(), 0, 'nothing to ask while the audit runs');
    // The auditor fails while the card of the waiting release is open.
    await page.evaluate(() => { window.waits = true; });
    await page.clock.runFor(15500);
    await button.waitFor();
    assert.match(await page.locator('.broker-audit').textContent(), /gave no verdict, so nobody has checked this release/);
    if (process.env.SHOT_DIR) await page.screenshot({ path: process.env.SHOT_DIR + '/ask-' + viewport.width + '.png' });
    const box = await button.boundingBox();
    assert.ok(box.x >= 0 && box.x + box.width <= viewport.width, 'the button fits the width');
    await button.click();
    const alert = page.locator('.broker-audit [role="alert"]');
    await alert.waitFor();
    assert.match(await alert.textContent(), /more than 2 times, so it cannot run again/);
    assert.equal(await button.isEnabled(), true, 'a refusal leaves the button usable');
    if (process.env.SHOT_DIR) await page.screenshot({ path: process.env.SHOT_DIR + '/refused-' + viewport.width + '.png' });
    await page.evaluate(() => { window.refuse = false; });
    await button.click();
    await page.locator('.broker-audit').waitFor({ state: 'detached' });
    assert.deepEqual(await page.evaluate(() => [window.sent, window.notes]), [
      Array(2).fill('/sessions/chat-1/build-tasks/fix-login/audit-rerun'), ['The auditor runs again']]);
    await page.evaluate(() => { window.waits = true; });
    await page.clock.runFor(15500);
    await button.waitFor(); // a second failure asks again
    // The audit passes: the open card follows the release to its end.
    for (const [status, words] of [['running', /· Running/], ['completed', /· Completed/]]) {
      await page.evaluate((next) => { window.waits = false; window.status = next; }, status);
      await page.clock.runFor(15500);
      await page.waitForFunction((source) => new RegExp(source).test(document.querySelector('.broker-job-title')?.textContent || ''), words.source);
    }
    // Closing and reopening the row while its card is still being read leaves one reader.
    const reads = await page.evaluate(async () => {
      const head = document.querySelector('.xl-head');
      head.click(); head.click(); head.click(); head.click(); head.click(); head.click();
      await Promise.resolve();
      window.reads = 0;
      return document.querySelectorAll('.broker-job').length;
    });
    assert.ok(reads <= 1);
    await page.locator('.broker-job').waitFor();
    await page.evaluate(() => { window.reads = 0; });
    await page.clock.runFor(15500);
    assert.equal(await page.evaluate(() => window.reads), 1, 'one reader per open card');
    await page.close();
  }
  console.log('run the auditor again: ok');
} finally {
  await browser?.close();
  server.close();
}
