// Artifacts page (settings look): the Main Notes card stays, with a one-line off message and no editor,
// while the agent's Main Notes ability is off; the notes are drawn into the card when it is on. The
// UI elements and saved scripts cards say what they hold.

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
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/pages/shared/settings-look/records.css"><body></body>');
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
    const card = () => host.querySelector('.record-card');
    const hint = () => card().querySelector('.card-hint');
    const off = {
      title: card().querySelector('.card-title').textContent,
      line: hint().textContent,
      available: host._artifactsNotes.available(),
      hasEditor: card().querySelector('.main-notes-card') !== null,
      cards: [...host.querySelectorAll('.record-card .card-title')].map((title) => title.textContent),
      says: [...host.querySelectorAll('.record-card .card-hint')].slice(1).map((line) => line.textContent),
    };
    notesState.ability_enabled = true;
    notesState.revision = 1; notesState.settings = { enabled: true, chat_name: 'Main', notes_name: 'My Notes' };
    notesState.session_id = null; notesState.topics = {}; notesState.proposals = {};
    await renderArtifacts(host, request, { agentId: 'a1' });
    await new Promise((resolve) => setTimeout(resolve, 120));
    const on = {
      line: hint().textContent,
      hasEditor: card().querySelector('.main-notes-card') !== null,
      available: host._artifactsNotes.available(),
    };
    return { off, on };
  });
  assert.equal(result.off.title, 'Main Notes');
  assert.equal(result.off.line, 'Off for this agent. Saved notes are kept and return when it is on again.');
  assert.equal(result.off.available, false);
  assert.equal(result.off.hasEditor, false, 'no editor is rendered while the ability is off');
  assert.deepEqual(result.off.cards, ['Main Notes', 'UI elements', 'Saved scripts']);
  assert.deepEqual(result.off.says, ['None yet. The agent saves pages worth reusing here.', 'None yet. The agent proposes steps worth reusing here.']);
  assert.equal(result.on.line, '', 'the off line clears when the ability is on');
  assert.equal(result.on.hasEditor, true, 'the notes are drawn into the card when the ability is on');
  assert.equal(result.on.available, true);
  console.log('artifacts Main Notes ability off: ok');
} finally {
  await browser?.close();
  server.close();
}
