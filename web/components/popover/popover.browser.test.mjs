// The one floating panel: it picks the side with room, lets a field inside take the press, closes on a
// scroll that moves its anchor or an outside press, and is switched off while it fades.
import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import path from 'node:path';
import {readFile} from 'node:fs/promises';

const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json'};

test('a popover stays on screen, takes typing and closes', async () => {
  const server = http.createServer(async (request, response) => {
    const name = new URL(request.url, 'http://x').pathname;
    if (name === '/') { response.setHeader('content-type', 'text/html'); response.end(`<!doctype html><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css">
      <body style="margin:0;height:3000px"><button id="top" style="position:fixed;top:10px;left:300px">Top</button><button id="low" style="position:fixed;bottom:10px;left:10px">Low</button><div id="list" style="position:fixed;top:300px;left:10px;height:90px;width:200px;overflow:auto"><button id="row">Row</button><div style="height:600px"></div></div><div id="chat" style="position:fixed;top:300px;right:10px;height:90px;width:100px;overflow:auto"><div style="height:600px"></div></div></body>`); return; }
    const file = path.resolve(root, '.' + name);
    try { if (!file.startsWith(root + '/web/')) throw Error('outside'); const body = await readFile(file); response.setHeader('content-type', TYPES[path.extname(file)] || 'text/plain'); response.end(body); } catch { response.statusCode = 404; response.end(); }
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    for (const viewport of [{width: 1200, height: 800}, {width: 390, height: 700}]) {
      const page = await browser.newPage({viewport}), errors = [];
      page.on('pageerror', (error) => errors.push(error.message));
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      const open = async (anchor) => {
        await page.evaluate(async (id) => {
          const {openPopover} = await import('/web/components/popover/popover.js');
          const menu = document.createElement('div'); menu.className = 'popover-menu';
          menu.innerHTML = '<button class="popover-item is-checked"><span>One</span><span class="popover-check">✓</span></button><button class="popover-item"><span>Two</span><span class="popover-check">✓</span></button><div class="popover-field"><input class="ac-input" id="field"></div>' + '<div class="popover-text">More</div>'.repeat(8);
          openPopover({anchor: document.getElementById(id), content: menu, role: 'menu', label: 'Test', placement: 'auto', align: 'end', width: 260, closeOnScroll: true, onClose: () => { window.closings = (window.closings || 0) + 1; }});
        }, anchor);
        await page.locator('.popover.is-open').waitFor(); await page.waitForTimeout(350);
      };
      const inside = () => page.evaluate(() => { const box = document.querySelector('.popover.is-open').getBoundingClientRect(); return box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight; });

      await open('top');
      assert.equal(await page.locator('.popover').getAttribute('data-placement'), 'below'); assert.ok(await inside());
      assert.deepEqual(await page.$$eval('.popover-check', (ticks) => ticks.map((tick) => getComputedStyle(tick).visibility)), ['visible', 'hidden']);
      await page.locator('#field').click(); await page.keyboard.type('typed');
      assert.equal(await page.locator('#field').inputValue(), 'typed', 'a press on a field inside focuses it');
      await page.evaluate(() => scrollTo(0, 40)); await page.waitForTimeout(80);
      assert.equal(await page.locator('.popover.is-open').count(), 1, 'typing keeps it open while a phone scrolls the page');
      await page.keyboard.press('Escape');
      assert.equal(await page.locator('.popover').evaluate((panel) => panel.inert), true, 'off while it fades');
      await page.locator('.popover').waitFor({state: 'detached'});

      await open('low');
      assert.equal(await page.locator('.popover').getAttribute('data-placement'), 'above'); assert.ok(await inside());
      await page.keyboard.press('Escape'); await page.locator('.popover').waitFor({state: 'detached'});

      // Its list was scrolled just before the press, so that scroll's event arrives with the menu open.
      await page.evaluate(() => { document.getElementById('list').scrollTop = 6; });
      await open('row');
      await page.evaluate(() => { document.getElementById('chat').scrollTop = 200; }); await page.waitForTimeout(80);
      assert.equal(await page.locator('.popover.is-open').count(), 1, 'a scroll elsewhere, such as the chat, leaves it open');
      await page.evaluate(() => { document.getElementById('list').dispatchEvent(new Event('scroll')); });
      assert.equal(await page.locator('.popover.is-open').count(), 1, 'a scroll that did not move its row leaves it open');
      await page.evaluate(() => { const over = document.createElement('button'); over.id = 'over'; over.dataset.overPopover = ''; over.style.cssText = 'position:fixed;top:0;left:0;z-index:99999'; over.onclick = () => { window.overPressed = true; }; document.body.append(over); });
      await page.locator('#over').click({force: true});
      assert.deepEqual([await page.evaluate(() => window.overPressed), await page.locator('.popover.is-open').count()], [true, 1], 'a menu over the panel takes its first press');
      await page.evaluate(() => { document.getElementById('list').scrollTop = 40; }); await page.locator('.popover').waitFor({state: 'detached'});
      assert.equal(await page.evaluate(() => window.closings), 3, 'a scroll that moves its row closes it');
      assert.deepEqual(errors, []);
      await page.close();
    }
  } finally { await browser.close(); server.close(); }
});
