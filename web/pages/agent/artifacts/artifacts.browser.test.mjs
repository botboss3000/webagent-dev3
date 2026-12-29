// Artifacts page: the Main Notes heading stays, with a one-line off message and no editor, while
// the agent's Main Notes ability is off; the editor returns when the ability is on.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><body></body>');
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
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(6000);
  await page.goto('http://127.0.0.1:' + server.address().port + '/');
  const result = await page.evaluate(async () => {
    const { renderArtifacts } = await import('/web/pages/agent/artifacts/page.js');
    const host = document.createElement('main');
    document.body.append(host);
    const notesState = { agent_id: 'a1', can_manage: true, ability_enabled: false };
    const request = async (url) => (url.endsWith('/main-notes') ? structuredClone(notesState)
      : url.endsWith('/saved-scripts') ? { proposals: {}, scripts: {}, max_saved: 5 }
      : url.endsWith('/ui-elements') ? { mine: [], shared: [], max_elements: 5 } : {});
    await renderArtifacts(host, request, { agentId: 'a1' });
    await new Promise((resolve) => setTimeout(resolve, 120));
    const section = () => host.querySelector('section.artifacts-section');
    const offLine = () => [...section().querySelectorAll('p')].find((p) => p.textContent.startsWith('Main Notes is off'));
    const chip = () => section().querySelector('#chat-main-notes-chip');
    const off = {
      title: section().querySelector('.members-section-title').textContent,
      line: offLine()?.textContent || '',
      lineShown: !offLine()?.hidden,
      chipHidden: chip()?.hidden === true,
      available: host._artifactsNotes.available(),
      hasEditor: section().querySelector('.main-notes-editor') !== null || section().textContent.includes('Add topic'),
    };
    notesState.ability_enabled = true;
    notesState.revision = 1; notesState.settings = { enabled: true, chat_name: 'Main', notes_name: 'My Notes' };
    notesState.session_id = null; notesState.topics = {}; notesState.proposals = {};
    await renderArtifacts(host, request, { agentId: 'a1' });
    await new Promise((resolve) => setTimeout(resolve, 120));
    const on = {
      lineHidden: offLine()?.hidden === true,
      chipShown: !!chip() && chip().hidden === false,
      available: host._artifactsNotes.available(),
    };
    return { off, on };
  });
  assert.equal(result.off.title, 'Main Notes');
  assert.equal(result.off.line, 'Main Notes is off for this agent. Saved notes are kept and return when the ability is turned on.');
  assert.equal(result.off.lineShown, true, 'the off message shows under the heading');
  assert.equal(result.off.chipHidden, true, 'the editor control hides while the ability is off');
  assert.equal(result.off.available, false);
  assert.equal(result.off.hasEditor, false, 'no editor is rendered while the ability is off');
  assert.equal(result.on.lineHidden, true, 'the off line hides when the ability is on');
  assert.equal(result.on.chipShown, true, 'the editor control shows when the ability is on');
  assert.equal(result.on.available, true);
  console.log('artifacts Main Notes ability off: ok');
} finally {
  await browser?.close();
  server.close();
}
