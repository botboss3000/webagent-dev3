// Session details: the Sub-agents section learns of a sub-agent started after the chat opened.
// A new assistant reply reloads the session family, so Chat options shows the Sub-agents row
// without a page reload. Runs the real details module against a static server.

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
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  await page.goto('http://127.0.0.1:' + server.address().port + '/');
  const result = await page.evaluate(async () => {
    const { mountDetails } = await import('/web/chat/session/details.js');
    const family = [{ id: 'main', agent_id: 'a1', title: 'Main' }];
    const request = async (url) => (url.endsWith('/tree') ? { sessions: family.slice() } : {});
    const details = mountDetails({
      sessionId: 'main', agentId: 'a1', request, note: () => {}, sendText: () => {},
      openSession: async () => {}, canEdit: () => false, canControl: () => false,
    });
    const settle = () => new Promise((resolve) => setTimeout(resolve, 100));
    const subagents = details.sections.find((section) => section.id === 'subagents');
    await settle();
    const before = subagents.has();
    // A sub-agent starts mid-chat, then the main agent replies.
    family.push({ id: 'child', agent_id: 'a1', title: 'Spawn', parent_session_id: 'main' });
    details.published({ role: 'assistant', id: 'm1' });
    await settle();
    return { before, after: subagents.has(), summary: subagents.summary() };
  });
  assert.equal(result.before, false, 'no Sub-agents row before any sub-agent');
  assert.equal(result.after, true, 'Sub-agents row appears after a reply, without a reload');
  assert.equal(result.summary, '1');
  console.log('details sub-agents refresh: ok');
} finally {
  await browser?.close();
  server.close();
}
