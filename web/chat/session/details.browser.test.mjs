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
    const launches = [];
    const request = async (url) => (url.endsWith('/tree') ? { sessions: family.slice() }
      : url.endsWith('/audit-launches') ? { launches: launches.slice() }
      : url.endsWith('/first-message') ? { text: 'First of ' + decodeURIComponent(url.split('/')[2]) } : {});
    const opened = [];
    const details = mountDetails({
      sessionId: 'main', agentId: 'a1', request, note: () => {}, sendText: () => {},
      openSession: async (id) => { opened.push(id); }, canEdit: () => false, canControl: () => false,
    });
    const settle = () => new Promise((resolve) => setTimeout(resolve, 100));
    const subagents = details.sections.find((section) => section.id === 'subagents');
    await settle();
    const before = subagents.has();
    // A sub-agent starts mid-chat, then the main agent replies.
    family.push({ id: 'child', agent_id: 'a1', title: 'Spawn', parent_session_id: 'main' });
    details.published({ role: 'assistant', id: 'm1' });
    await settle();
    const after = subagents.has();
    const summary = subagents.summary();
    // A build audit chat joins the expand list; opening its row shows its first message, pressing that opens it.
    launches.push({ role: 'prebuild', status: 'launched', verdict: 'pass', session_id: 'audit1' },
      { role: 'dispute', status: 'finished', verdict: 'revise', session_id: 'audit2' });
    await subagents.panel();
    const rows = [...subagents.host.querySelectorAll('.xl-task')].map((row) => row.querySelector('.xl-title').textContent + ' · ' + row.querySelector('.xl-tag').textContent);
    const audit = subagents.host.querySelector('.xl-task[data-id="audit1"]');
    const tappedRow = opened.length;
    audit.querySelector('.xl-head').click();
    await settle();
    const prompt = audit.querySelector('.spawn-prompt');
    const promptText = prompt?.textContent;
    prompt.click();
    return { before, after, summary, title: subagents.title, rows, summary2: subagents.summary(), tappedRow, promptText, opened };
  });
  assert.equal(result.before, false, 'no Sub-agents row before any sub-agent');
  assert.equal(result.after, true, 'Sub-agents row appears after a reply, without a reload');
  assert.equal(result.summary, '1');
  assert.equal(result.title, 'Sub-agents');
  assert.deepEqual(result.rows, ['Main session · Main', 'Sub-agent 1 · Spawn', 'Pre-build audit · passed', 'Dispute check · changes requested']);
  assert.equal(result.summary2, '3', 'audit chats count toward the row');
  assert.equal(result.tappedRow, 0, 'opening a row does not switch');
  assert.equal(result.promptText, 'First of audit1');
  assert.deepEqual(result.opened, ['audit1'], 'pressing the first message switches');
  // Chat options shows the Main Notes row only while the agent's Main Notes ability is on.
  const notesRow = await page.evaluate(async () => {
    const { mountDetails } = await import('/web/chat/session/details.js');
    const { panelItem } = await import('/web/chat/controls/details/details.js');
    const settle = () => new Promise((resolve) => setTimeout(resolve, 100));
    const state = { agent_id: 'a1', can_manage: true, ability_enabled: true, revision: 1,
      settings: { enabled: true, chat_name: 'Main', notes_name: 'My Notes' }, session_id: null, topics: {}, proposals: {} };
    const request = async (url) => (url.endsWith('/main-notes') ? structuredClone(state)
      : url.endsWith('/tree') ? { sessions: [] } : url.endsWith('/audit-launches') ? { launches: [] } : {});
    const labels = (details) => (panelItem({ surface: { chatDetails: details } }) || []).map((row) => row.textContent);
    const open = () => mountDetails({
      sessionId: 'main', agentId: 'a1', request, note: () => {}, sendText: () => {},
      openSession: async () => {}, canEdit: () => false, canControl: () => false,
    });
    state.ability_enabled = false;
    const off = open();
    await settle();
    const offSection = off.sections.find((section) => section.id === 'notes');
    const offLabels = labels(off);
    off.destroy();
    state.ability_enabled = true;
    const on = open();
    await settle();
    const onSection = on.sections.find((section) => section.id === 'notes');
    const onLabels = labels(on);
    on.destroy();
    return { offHas: offSection.has(), offLabels, onHas: onSection.has(), onLabels };
  });
  assert.equal(notesRow.offHas, false, 'Main Notes section is empty while the ability is off');
  assert.equal(notesRow.offLabels.some((label) => label.includes('Main Notes')), false, 'Chat options has no Main Notes row while the ability is off');
  assert.equal(notesRow.onHas, true, 'Main Notes section has the saved notes while the ability is on');
  assert.equal(notesRow.onLabels.some((label) => label.includes('Main Notes')), true, 'Chat options shows the Main Notes row while the ability is on');
  console.log('details sub-agents refresh and Main Notes row ability gate: ok');
} finally {
  await browser?.close();
  server.close();
}
