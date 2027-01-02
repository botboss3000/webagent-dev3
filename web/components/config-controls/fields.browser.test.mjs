// The shared field in its sizes, and as a surface recolours it without drawing its own.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';

const css = async (name) => readFile(new URL(name, import.meta.url), 'utf8');

test('a field fits its text, its size and the surface around it', async () => {
  const styles = (await Promise.all(['../../shell/tokens.css', './config-controls.css'].map(css))).join('\n');
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    const page = await browser.newPage({viewport: {width: 390, height: 800}});
    await page.setContent(`<!doctype html><style>${styles}</style>
      <input class="ac-input" id="one"><select class="ac-input" id="pick"><option>First</option></select>
      <textarea class="ac-input" id="many" rows="5"></textarea><input class="ac-input ac-input-lg" id="large">
      <div style="--field-bg: rgb(1, 2, 3); --field-radius: 12px; --field-border: rgb(4, 5, 6); --field-area-h: 110px">
        <input class="ac-input" id="own"><textarea class="ac-input" id="tall" rows="1"></textarea></div>`);
    for (const theme of ['dark', 'light-mode']) {
      const seen = await page.evaluate((name) => {
        document.body.className = name;
        const of = (id) => { const style = getComputedStyle(document.getElementById(id)); return {h: document.getElementById(id).offsetHeight, size: style.fontSize, bg: style.backgroundColor, edge: style.borderTopColor, corner: style.borderTopLeftRadius}; };
        return {one: of('one'), pick: of('pick'), many: of('many'), large: of('large'), own: of('own'), tall: of('tall'), over: document.documentElement.scrollWidth - innerWidth};
      }, theme);
      await page.waitForTimeout(200);
      assert.equal(seen.one.h, 30, theme); assert.equal(seen.pick.h, seen.one.h, theme);
      assert.ok(seen.many.h > 90, `${theme}: five lines show (${seen.many.h})`);
      assert.deepEqual([seen.large.h, seen.large.size], [44, '16px'], theme);
      assert.ok(seen.tall.h >= 110, `${theme}: the surface's least height (${seen.tall.h})`);
      assert.equal(seen.own.corner, '12px', theme);
      assert.ok(seen.over <= 0, `${theme}: nothing runs past a phone's edge`);
      const own = await page.evaluate(() => { const style = getComputedStyle(document.getElementById('own')); return [style.backgroundColor, style.borderTopColor]; });
      assert.deepEqual(own, ['rgb(1, 2, 3)', 'rgb(4, 5, 6)'], theme);
      // A field in use takes a stronger fill, never a line, in a setting row and anywhere else.
      await page.evaluate(() => { if (!document.getElementById('row')) document.body.insertAdjacentHTML('beforeend', '<div class="cfr-row" id="row"><input class="ac-input" id="set"></div>'); });
      const look = (id) => page.evaluate((one) => { const style = getComputedStyle(document.getElementById(one)); return [style.borderTopColor, style.backgroundColor]; }, id);
      await page.evaluate(() => document.activeElement?.blur()); await page.waitForTimeout(250);
      const rest = await look('set'); await page.focus('#set'); await page.waitForTimeout(250); const used = await look('set');
      assert.deepEqual([rest[0], used[0]], ['rgba(0, 0, 0, 0)', 'rgba(0, 0, 0, 0)'], theme); assert.notEqual(rest[1], used[1], theme);
      const before = await look('one'); assert.deepEqual(before, rest, `${theme}: one look everywhere`);
      await page.focus('#one'); await page.waitForTimeout(250); assert.deepEqual(await look('one'), used, theme);
      await page.focus('#own'); await page.waitForTimeout(250); const mine = await look('own'); assert.equal(mine[0], 'rgb(4, 5, 6)', theme); assert.notEqual(mine[1], 'rgb(1, 2, 3)', theme);
      await page.evaluate(() => document.activeElement?.blur()); // the next theme starts at rest
    }
  } finally { await browser.close(); }
});
