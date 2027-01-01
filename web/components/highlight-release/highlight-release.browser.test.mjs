// While text is highlighted the next press only takes the highlight away: no click, no focus, no press
// on the control; the press after it works. With a mouse on a desktop and with a finger on a phone.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">
<style>body{margin:20px;font:16px/1.6 sans-serif}#bar,button{user-select:none}p{margin:20px 0}.gap{height:1500px}</style>
<p id="text">Some words to highlight here</p><p id="other">Another paragraph of plain words</p>
<div id="message" tabindex="0">Words of a message that can be focused</div><div class="wa-scrollbar" id="thumb" style="width:40px;height:40px"></div>
<div id="bar"><button id="go" type="button">Go</button> <button id="held" type="button">Keeps focus</button></div>
<p><input id="field" aria-label="Field"></p><div id="editor" contenteditable="true">Editor words</div><button id="bold" type="button">Bold</button><div class="gap"></div>
<script type="module">
import { installHighlightRelease } from '/highlight-release.js';
installHighlightRelease();
window.seen = [];
for (const id of ['go', 'held', 'bold']) for (const type of ['mousedown', 'click']) document.getElementById(id).addEventListener(type, () => seen.push(id + ' ' + type));
document.getElementById('message').addEventListener('click', () => seen.push('message click'));
document.getElementById('thumb').addEventListener('pointerdown', () => seen.push('thumb pointerdown'));
// Controls beside the message box cancel the press so it keeps focus; the browser then leaves a highlight alone.
document.getElementById('held').addEventListener('mousedown', (event) => event.preventDefault());
window.pick = (id) => { getSelection().selectAllChildren(document.getElementById(id)); seen.length = 0; };
window.ready = true;
</script>`;
const server = http.createServer(async (req, res) => {
  if (req.url === '/') { res.setHeader('content-type', 'text/html'); return res.end(PAGE); }
  if (req.url !== '/highlight-release.js') { res.statusCode = 404; return res.end(); }
  res.setHeader('content-type', 'text/javascript');
  res.end(await fs.readFile(new URL('./highlight-release.js', import.meta.url)));
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  for (const touch of [false, true]) {
    const context = await browser.newContext({ hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 } });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.waitForFunction(() => window.ready);
    const at = (id) => page.evaluate((name) => { const box = document.getElementById(name).getBoundingClientRect(); return [box.x + Math.min(box.width / 2, 60), box.y + box.height / 2]; }, id);
    const press = async (id) => { const point = await at(id); if (touch) await page.touchscreen.tap(...point); else await page.mouse.click(...point); await page.waitForTimeout(600); };
    const chosen = () => page.evaluate(() => getSelection().toString().trim());
    const seen = () => page.evaluate(() => seen.splice(0));
    const pick = async (id) => { await page.evaluate((name) => pick(name), id); assert.ok(await chosen()); };

    for (const id of ['go', 'held']) {
      await pick('text');
      await press(id);
      assert.equal(await chosen(), '', `${id}: the highlight is gone`);
      assert.deepEqual(await seen(), [], `${id}: nothing was pressed`);
      await press(id);
      assert.deepEqual(await seen(), [id + ' mousedown', id + ' click'], `${id}: the next press works`);
    }
    // A field is not focused by it either, so no keyboard opens.
    await page.evaluate(() => document.activeElement?.blur());
    await pick('text');
    await press('field');
    assert.equal(await chosen(), '');
    assert.notEqual(await page.evaluate(() => document.activeElement.id), 'field');
    await press('field');
    assert.equal(await page.evaluate(() => document.activeElement.id), 'field');
    // A button that works on the text highlighted in an editor still gets its press.
    await page.evaluate(() => document.getElementById('editor').focus());
    await pick('editor');
    await press('bold');
    assert.deepEqual(await seen(), ['bold mousedown', 'bold click']);
    // The keyboard is not a press.
    await page.evaluate(() => document.getElementById('go').focus());
    await pick('text');
    await page.evaluate(() => document.getElementById('go').focus());
    await page.keyboard.press('Enter');
    assert.deepEqual(await seen(), ['go click']);
    if (!touch) {
      // Dragging from plain text starts a new highlight, and a triple click still takes the whole paragraph.
      await pick('text');
      const box = await page.locator('#other').boundingBox();
      await page.mouse.move(box.x + 2, box.y + box.height / 2);
      await page.mouse.down();
      await page.mouse.move(box.x + 150, box.y + box.height / 2, { steps: 5 });
      await page.mouse.up();
      assert.match(await chosen(), /^Another/);
      // Over a message, which can be focused, a drag starts a new highlight too; a plain click there opens nothing.
      await pick('text');
      const message = await page.locator('#message').boundingBox();
      await page.mouse.move(message.x + 2, message.y + message.height / 2);
      await page.mouse.down();
      await page.mouse.move(message.x + 150, message.y + message.height / 2, { steps: 5 });
      await page.mouse.up();
      assert.match(await chosen(), /^Words/);
      await page.waitForTimeout(600);
      await pick('text');
      await press('message');
      assert.equal(await chosen(), '');
      assert.deepEqual(await seen(), []);
      // The drawn scrollbar works, and with Ctrl, a Mac's right-click, the highlight stays to be copied.
      await pick('text');
      const [tx, ty] = await at('thumb');
      await page.mouse.move(tx, ty);
      await page.mouse.down();
      assert.deepEqual(await seen(), ['thumb pointerdown']);
      await page.mouse.up();
      await pick('text');
      const kept = page.evaluate(() => new Promise((resolve) => addEventListener('pointerdown', () => resolve(getSelection().toString().trim()), { once: true })));
      await page.waitForTimeout(100);
      await page.keyboard.down('Control');
      await page.mouse.click(...await at('go'));
      await page.keyboard.up('Control');
      assert.equal(await kept, 'Some words to highlight here');
      await page.evaluate(() => getSelection().removeAllRanges());
      await page.waitForTimeout(600);
      await page.mouse.click(box.x + 20, box.y + box.height / 2, { clickCount: 3 });
      assert.equal(await chosen(), 'Another paragraph of plain words');
    } else {
      // A finger that scrolls keeps the highlight.
      await pick('text');
      const cdp = await context.newCDPSession(page);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: 180, y: 700 }] });
      for (let y = 680; y >= 400; y -= 20) await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: 180, y }] });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await page.waitForFunction(() => scrollY > 50);
      assert.equal(await chosen(), 'Some words to highlight here');
    }
    assert.deepEqual(errors, []);
    await context.close();
  }
} finally {
  await browser.close();
  server.close();
}
