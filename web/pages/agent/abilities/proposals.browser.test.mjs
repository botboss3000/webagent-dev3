// New ability: the form sends one proposal with its fields and a reference, a resend after a lost answer
// keeps that reference, and only this agent's proposals are listed with their stage.
// The real page module runs; only the backend responses are fixtures.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);
const html = `<!doctype html><html><head><link rel="stylesheet" href="/web/pages/agent/agent-page.css"></head><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;
const fixture = `
import {buildProposals} from '/web/pages/agent/abilities/proposals.js';
const sent = [];
let fail = 1;
const rows = [{entry: 9, agent: 'other', title: 'Not this agent', stage: 'in_review', stage_reason: ''}];
const send = async (path, method = 'GET', body) => {
  if (method === 'POST') {
    sent.push(structuredClone(body));
    if (fail-- > 0) throw new Error('network');
    rows.unshift({entry: 10, agent: 'a', title: body.what, stage: 'submitted', stage_reason: ''});
    return rows[0];
  }
  return {proposals: rows};
};
window.fixture = {sent};
document.getElementById('host').append(buildProposals({agentId: 'a', send}));
`;

function serve() {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (path === '/fixture.js') { res.setHeader('content-type', 'text/javascript'); res.end(fixture); return; }
    if (!path.startsWith('/web/')) { res.statusCode = 404; res.end(); return; }
    try {
      const body = await fs.readFile(new URL('.' + path, root));
      res.setHeader('content-type', path.endsWith('.css') ? 'text/css' : 'text/javascript');
      res.end(body);
    } catch { res.statusCode = 404; res.end(); }
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

test('New ability sends one proposal and lists only this agent\'s', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1280]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await page.waitForSelector('button');
      const seen = await page.evaluate(async () => {
        const wait = () => new Promise(resolve => setTimeout(resolve, 100));
        const press = text => [...document.querySelectorAll('button')].find(b => b.textContent === text && !b.hidden).click();
        await wait();
        const listedBefore = document.querySelectorAll('.v3-proposal-row').length;
        press('New ability');
        const send = [...document.querySelectorAll('button')].find(b => b.textContent === 'Send proposal');
        const lockedEmpty = send.disabled;
        const box = name => document.querySelector(`textarea[aria-label="${name}"]`);
        box('What should it do?').value = 'Read my calendar';
        box('An example of using it').value = 'What is next?';
        box('What should it do?').dispatchEvent(new Event('input'));
        send.click(); await wait();
        const failed = document.querySelector('.v3-proposal-result').textContent;
        send.click(); await wait();
        const rect = document.querySelector('.v3-proposals').getBoundingClientRect();
        return {listedBefore, lockedEmpty, failed, sent: window.fixture.sent,
          rows: [...document.querySelectorAll('.v3-proposal-row')].map(r => r.textContent),
          fits: rect.right <= innerWidth + 1};
      });
      assert.equal(seen.listedBefore, 0, 'another agent\'s proposal is not listed');
      assert.equal(seen.lockedEmpty, true);
      assert.match(seen.failed, /Not sent/);
      assert.equal(seen.sent.length, 2);
      assert.equal(seen.sent[0].reference, seen.sent[1].reference, 'a resend keeps its reference');
      assert.deepEqual(Object.keys(seen.sent[1]).sort(), ['agent', 'example', 'needs', 'reference', 'what']);
      assert.equal(seen.sent[1].agent, 'a');
      assert.deepEqual(seen.rows, ['Read my calendarSubmitted']);
      assert.equal(seen.fits, true, 'the card fits at ' + width);
      await page.close();
    }
  } finally {
    await browser?.close();
    server.close();
  }
});
