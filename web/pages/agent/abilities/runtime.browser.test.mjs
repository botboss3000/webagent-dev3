// Runtime card: empty fields show built-in defaults, a save sends the level's runtime, and a
// raise that lower levels kept offers "Update lower levels", which carries the value down.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);
const html = `<!doctype html><html><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;
const fixture = `
import {buildRuntimeCard, guardAbove} from '/web/pages/agent/abilities/runtime.js';
const puts = [];
let revision = 1;
const levels = {operator:{id:'operator',revision:1,runtime:{max_steps:10}}, member:{id:'member',revision:1,runtime:{max_steps:10}}};
const request = async (url, method, body) => {
  puts.push({url, body: structuredClone(body)});
  const id = url.split('/').pop();
  levels[id] = {...body.level, revision: body.level.revision + 1};
  revision += 1;
  const kept = id === 'operator' && body.level.runtime.max_steps > levels.member.runtime.max_steps
    ? [{level:'member', key:'runtime.max_steps'}] : [];
  return {capability_levels:{revision, levels: structuredClone(levels)}, kept_lower: kept};
};
const data = {capability_levels:{revision, levels: structuredClone(levels)}};
document.getElementById('host').append(buildRuntimeCard({data, levelId:'operator', scope:'/agents/a', request}));
window.fixture = {puts, levels, guardAbove};
`;

function serve() {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (path === '/fixture.js') { res.setHeader('content-type', 'text/javascript'); res.end(fixture); return; }
    try {
      res.setHeader('content-type', 'text/javascript');
      res.end(await fs.readFile(new URL('.' + path, root)));
    } catch { res.statusCode = 404; res.end(); }
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

test('a raised limit offers to update lower levels and carries it down', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.waitForSelector('.v3-runtime-card');
    assert.equal(await page.inputValue('input[name=max_steps]'), '10');
    assert.equal(await page.getAttribute('input[name=max_attempts]', 'placeholder'), '3');
    assert.equal(await page.isChecked('input[name=repeat_guard]'), true);
    await page.fill('input[name=max_steps]', '50');
    await page.uncheck('input[name=critical_guard]');
    await page.click('text=Save runtime');
    await page.waitForSelector('text=Update lower levels');
    assert.deepEqual(await page.evaluate(() => window.fixture.puts[0].body.level.runtime), {max_steps: 50, critical_guard: false});
    await page.click('text=Update lower levels');
    await page.waitForSelector('text=Lower levels updated.');
    const second = await page.evaluate(() => window.fixture.puts[1]);
    assert.equal(second.url, '/agents/a/capability-levels/member');
    assert.equal(second.body.level.runtime.max_steps, 50);
    assert.equal(second.body.level.runtime.critical_guard, undefined, 'only the kept key is carried down');
    const above = (operator, member) => page.evaluate(([one, two]) => window.fixture.guardAbove({order: ['operator', 'member', 'visitor'],
      levels: {operator: {name: 'Operator', runtime: {critical_guard: one ?? undefined}}, member: {name: 'Member', runtime: {critical_guard: two ?? undefined}}}}, 'visitor', 'critical_guard'), [operator, member]);
    assert.deepEqual(await above(null, null), {on: true});
    assert.deepEqual(await above(false, null), {on: false, name: 'Operator'});
    assert.deepEqual(await above(false, true), {on: true, name: 'Member'});
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});
