// The Automations page tells the agent's manager that Automation is off before the form is filled in.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../', import.meta.url);
const html = '<!doctype html><html><body><p id="notice" hidden></p><script type="module" src="/fixture.js"></script></body></html>';
const fixture = `
import {watchOffNotice} from '/web/pages/automation/off-notice.js';
const notice = document.getElementById('notice');
const abilities = {
  off: [{id:'automation',visibility:'off'}],
  on: [{id:'automation',visibility:'loaded'}],
};
const fetched = [];
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const refresh = watchOffNotice(notice, async id => {
  fetched.push(id);
  if (id === 'slow-off') { await wait(200); return abilities.off; }
  if (id === 'broken') throw Error('Abilities unavailable');
  return abilities[id];
});
window.fixture = {fetched, refresh};
`;

function serve() {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (path === '/fixture.js') { res.setHeader('content-type', 'text/javascript'); res.end(fixture); return; }
    if (!path.startsWith('/web/')) { res.statusCode = 404; res.end(); return; }
    try {
      res.setHeader('content-type', 'text/javascript');
      res.end(await fs.readFile(new URL('.' + path, root)));
    } catch { res.statusCode = 404; res.end(); }
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

test('choosing an agent with Automation off shows the notice and its Abilities link', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1280]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      const seen = await page.evaluate(async () => {
        const notice = document.getElementById('notice');
        const read = () => ({
          hidden: notice.hidden,
          text: notice.textContent,
          href: notice.querySelector('a')?.href || '',
          link: notice.querySelector('a')?.textContent || '',
        });
        await window.fixture.refresh('off', true);
        const off = read();
        await window.fixture.refresh('on', true);
        const on = read();
        await window.fixture.refresh('off', false);
        const member = read();
        const before = window.fixture.fetched.length;
        await window.fixture.refresh('member', false);
        const skipped = window.fixture.fetched.length === before;
        await window.fixture.refresh('broken', true);
        const broken = read();
        const slow = window.fixture.refresh('slow-off', true);
        await window.fixture.refresh('on', true);
        await slow;
        const stale = read();
        return {off, on, member, skipped, broken, stale};
      });
      assert.equal(seen.off.hidden, false, JSON.stringify(seen));
      assert.equal(seen.off.text, 'Automation is switched off for this agent. Switch it on in the agent\u2019s Abilities page');
      assert.equal(seen.off.link, 'Switch it on in the agent\u2019s Abilities page');
      assert.equal(seen.off.href, 'http://127.0.0.1:' + server.address().port + '/app?tab=agents&agent=off&agentView=abilities');
      assert.equal(seen.on.hidden, true, 'an agent with Automation on shows no notice');
      assert.equal(seen.member.hidden, true, 'a member who cannot change the agent sees no notice');
      assert.equal(seen.skipped, true, 'a member asks for no abilities');
      assert.equal(seen.broken.hidden, true, 'a failed read shows no notice');
      assert.equal(seen.stale.hidden, true, 'an older reply never replaces the newer choice');
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});
