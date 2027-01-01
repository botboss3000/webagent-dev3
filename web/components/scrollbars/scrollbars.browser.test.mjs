// The faded edge of new content is whole in the first painted frame, not eased in or moved later:
// the first rows that do not fit, inside a wrapper, and rows with pinned headings that replace a
// table's body. Real scrollbars.js and scrollbars.css, with a mouse and with a finger.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const here = path.dirname(new URL(import.meta.url).pathname);
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  for (const touch of [false, true]) {
    const page = await browser.newPage({ hasTouch: touch, isMobile: touch, viewport: { width: 390, height: 844 } });
    await page.setContent('<style>:root{--brand-rgb:1,2,3}.box{height:300px;overflow-y:auto}td,th{height:30px;padding:0}th{position:sticky;top:0;bottom:0}</style><div class="box" id="chat"><div></div></div><div class="box" id="table"><table><tbody></tbody></table></div>');
    await page.addStyleTag({ content: await fs.readFile(path.join(here, 'scrollbars.css'), 'utf8') });
    await page.addScriptTag({ content: await fs.readFile(path.join(here, 'scrollbars.js'), 'utf8') });
    await page.waitForTimeout(300);
    const first = (id, html) => page.evaluate(([id, html]) => new Promise((resolve) => {
      const box = document.getElementById(id);
      box.querySelector('tbody, div').innerHTML = html;
      requestAnimationFrame(() => setTimeout(() => {
        const style = getComputedStyle(box);
        resolve([style.getPropertyValue('--wa-fade-bottom'), style.getPropertyValue('--wa-fade-bottom-at') || '0px']);
      }));
    }), [id, html]);
    assert.deepEqual(await first('chat', '<p>row</p>'.repeat(60)), ['32px', '0px'], 'the first rows that do not fit');
    const rows = '<tr><td>row</td></tr>'.repeat(60);
    await page.evaluate(() => { document.querySelector('table').style.width = '100%'; });
    assert.deepEqual(await first('table', rows), ['32px', '0px']);
    await page.waitForTimeout(300);
    assert.deepEqual(await first('table', rows + '<tr><th>Heading</th></tr>'), ['32px', '30px'], 'the fade ends at the pinned heading');
    // Blocks added one into the other in one frame: each element is looked at once, before the paint and
    // in the pass after it. A heavy page took 20 seconds this way in the browser inside the app.
    const looks = await page.evaluate(() => new Promise((resolve) => {
      const seen = new Map(), real = window.getComputedStyle;
      window.getComputedStyle = (el, ...rest) => { if (el.classList.contains('deep')) seen.set(el, (seen.get(el) || 0) + 1); return real(el, ...rest); };
      let into = document.body.appendChild(document.createElement('div'));
      for (let i = 0; i < 20; i++) { into = into.appendChild(document.createElement('div')); into.className = 'deep'; into.innerHTML = '<svg><g><circle class="deep" r="1"/></g></svg>'; }
      setTimeout(() => { window.getComputedStyle = real; resolve([seen.size, Math.max(...seen.values())]); }, 400);
    }));
    assert.deepEqual([looks[0], looks[1] <= 2], [20, true], `each added element once a pass, no drawing inside a picture: ${looks}`);
    await page.close();
  }
  console.log('PASS the faded edge is whole in the first frame of new content');
} finally {
  await browser.close();
}
