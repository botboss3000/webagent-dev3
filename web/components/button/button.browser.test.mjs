// The one button: hidden means hidden, a panel's look reaches it, phones get 44 px, and a button
// that asks for a confirming press runs its action only on the second one.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const read = (name) => readFile(new URL(name, import.meta.url), 'utf8');

test('one button: looks, states, sizes and the confirming press', async () => {
  const styles = (await Promise.all(['../../shell/tokens.css', './button.css'].map(read))).join('\n');
  const script = (await read('./button.js')).replace('export function', 'window.createButton = function');
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const phone of [false, true]) {
      const context = await browser.newContext(phone ? { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true } : { viewport: { width: 1000, height: 700 } });
      const page = await context.newPage();
      await page.setContent(`<!doctype html><meta name="viewport" content="width=device-width"><style>${styles}</style>
        <button id="plain" class="btn">Plain</button><button id="main" class="btn btn-primary">Main</button><button id="small" class="btn btn-sm">Small</button>
        <button id="gone" class="btn" hidden>Gone</button><a id="link" class="btn" href="#x">Link</a><button id="busy" class="btn is-working" disabled>Busy</button>
        <div style="--btn-radius: 20px; --btn-fill: rgb(1, 2, 3); --btn-edge: rgb(4, 5, 6)"><button id="worn" class="btn">Worn</button><button id="wornmain" class="btn btn-primary">Main</button></div>
        <div id="made"></div>`);
      const look = (id) => page.$eval('#' + id, (node) => { const s = getComputedStyle(node); return { height: node.offsetHeight, radius: s.borderTopLeftRadius, fill: s.backgroundColor, edge: s.borderTopColor, display: s.display, line: s.textDecorationLine }; });
      assert.equal((await look('gone')).display, 'none', 'a hidden button is not drawn');
      assert.equal((await look('plain')).height, phone ? 44 : 34);
      assert.equal((await look('small')).height, phone ? 38 : 28);
      assert.equal((await look('link')).height, (await look('plain')).height, 'a link is as tall as a button');
      assert.equal((await look('link')).line, 'none');
      const worn = await look('worn');
      assert.deepEqual([worn.radius, worn.fill, worn.edge], ['20px', 'rgb(1, 2, 3)', 'rgb(4, 5, 6)'], 'takes the look of the panel around it');
      assert.equal((await look('wornmain')).fill, (await look('main')).fill, 'the main action keeps its fill in any look');
      assert.equal(await page.$eval('#busy', (node) => getComputedStyle(node, '::after').animationName), 'btn-spin');

      await page.addScriptTag({ content: script });
      await page.evaluate(() => {
        window.ran = 0;
        window.made = window.createButton({ label: 'Archive', kind: 'danger', confirm: 'Archive?', confirmMs: 300, onPress: () => { window.ran += 1; } });
        document.querySelector('#made').append(window.made.element);
      });
      const made = page.locator('#made .btn');
      const press = () => (phone ? made.tap() : made.click());
      await press();
      assert.deepEqual([await made.innerText(), await page.evaluate(() => window.ran)], ['Archive?', 0], 'the first press only asks');
      await page.waitForFunction(() => !window.made.element.classList.contains('is-armed'));
      assert.equal(await made.innerText(), 'Archive', 'it stops asking by itself');
      await press();
      await press();
      assert.deepEqual([await made.innerText(), await page.evaluate(() => window.ran)], ['Archive', 1], 'the second press runs it once');
      await context.close();
    }
  } finally { await browser.close(); }
});
