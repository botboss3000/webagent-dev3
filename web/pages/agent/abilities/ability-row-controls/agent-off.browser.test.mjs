// #737 follow-up: a tool switched off for the whole agent shows Off on a level's row, says why,
// and offers to turn it back on for the agent, at phone width and desktop. The real row module runs.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../../', import.meta.url);
const html = `<!doctype html><html><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;
const fixture = `
import {_buildToolRow} from '/web/pages/agent/abilities/ability-row-controls/ability-row-controls.js';
window.turnedOn = 0;
const row = (agentOff, onAgentOn) => _buildToolRow({name:'file_write', description:'Write files',
  permMode:'allow', mode:'loaded', agentOff}, {canEdit:true, showPerm:true, onAgentOn});
const host = document.getElementById('host');
const off = row(true, () => { window.turnedOn += 1; });
off.id = 'off';
const plain = row(false, () => {});
plain.id = 'plain';
host.append(off, plain);
window.ready = true;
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

test('an agent-wide Off shows on the level row with the way to turn it back on', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1280]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await page.waitForFunction(() => window.ready);
      const menu = async id => page.evaluate(async id => {
        document.querySelector('#' + id + ' .ac-state-flag').click();
        await new Promise(resolve => setTimeout(resolve, 150));
        const element = document.getElementById('files-floating-menu');
        const checked = [...element.querySelectorAll('[aria-checked="true"], .checked, .is-checked')].map(item => item.textContent.trim());
        return {text: element.textContent, checked};
      }, id);
      const plain = await menu('plain');
      assert.doesNotMatch(plain.text, /Off for the whole agent/);
      await page.keyboard.press('Escape');
      await page.waitForTimeout(300);
      const off = await menu('off');
      assert.match(off.text, /Off for the whole agent: no level can use it until it is turned back on here\./, JSON.stringify(off));
      assert.match(off.text, /Turn on for the whole agent/);
      if (off.checked.length) assert.ok(off.checked.some(label => /off/i.test(label)), JSON.stringify(off));
      // The level's own approval (Allow) stays as saved under the agent-wide Off.
      if (off.checked.length) assert.ok(off.checked.some(label => /^allow/i.test(label)), JSON.stringify(off));
      assert.equal(await page.evaluate(() => document.querySelector('#off .ac-state-flag').textContent.trim()), 'Off');
      assert.notEqual(await page.evaluate(() => document.querySelector('#plain .ac-state-flag').textContent.trim()), 'Off');
      // The action is reachable where it is drawn.
      const hit = await page.evaluate(() => {
        const item = [...document.querySelectorAll('#files-floating-menu *')]
          .find(element => element.children.length === 0 && element.textContent.trim() === 'Turn on for the whole agent');
        const target = item.closest('button,[role="menuitem"],[role="menuitemradio"]') || item;
        target.scrollIntoView({block: 'center'});
        const r = target.getBoundingClientRect();
        const at = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
        return {x: r.x + r.width / 2, y: r.y + r.height / 2, inside: target.contains(at), right: r.right, vw: innerWidth};
      });
      assert.ok(hit.inside && hit.right <= hit.vw, JSON.stringify(hit));
      await page.mouse.click(hit.x, hit.y);
      await page.waitForTimeout(150);
      assert.equal(await page.evaluate(() => window.turnedOn), 1);
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});
