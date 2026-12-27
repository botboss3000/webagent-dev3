// One List draws every kind of row: a setting, a row to press, one that opens in place, and the
// larger rows that open a page, which must not change the settings shown inside them.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';

const css = async (name) => readFile(new URL(name, import.meta.url), 'utf8');

test('rows keep their shape, at a narrow width too', async () => {
  const styles = (await Promise.all(['../../shell/tokens.css', './list.css'].map(css))).join('\n');
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    const page = await browser.newPage();
    const long = 'A long line that says a good deal more than one row of a phone can hold beside a control';
    const text = (title, hint = '') => `<span class="list-text"><span class="list-title">${title}</span>${hint && `<span class="list-hint">${hint}</span>`}</span>`;
    await page.setContent(`<!doctype html><style>${styles}</style>
      <div class="list" id="list">
        <div class="list-row" id="setting">${text(long, long)}<span class="list-control"><button>Change</button></span></div>
        <button type="button" class="list-row" id="press">${text('Press')}<span class="list-trailing">2m</span></button>
        <div class="list-item" id="opens"><div class="list-row">${text('Opens')}</div><div class="list-body">Inside</div></div>
        <div class="list-row" id="gone" hidden>${text('Hidden')}</div>
      </div>
      <div class="list-pages" id="pages">
        <button type="button" class="list-row list-row-page" id="first"><span class="list-tile"></span>${text('General', long)}</button>
        <div><button type="button" class="list-row list-row-page"><span class="list-tile"></span>${text('Open here')}</button>
          <div class="list-row" id="inner">${text('Inner setting', 'Its hint')}<span class="list-control"><button>Change</button></span></div></div>
      </div>`);
    for (const width of [1000, 340]) {
      await page.setViewportSize({width, height: 800});
      const seen = await page.evaluate(() => {
        const box = (at) => document.querySelector(at).getBoundingClientRect();
        const style = (at) => getComputedStyle(document.querySelector(at));
        return {
          over: document.documentElement.scrollWidth - innerWidth,
          hintBelow: box('#setting .list-hint').top >= box('#setting .list-title').bottom,
          right: Math.round(box('#setting').right - box('#setting .list-control').right),
          lines: ['#press', '#opens'].map((at) => style(at).borderTopStyle),
          pressWide: Math.round(box('#press').width - box('#setting').width),
          starts: ['#setting', '#press', '#opens'].map((at) => Math.round(box(at + ' .list-title').left)),
          body: style('#opens .list-body').display, gone: style('#gone').display,
          frame: style('#pages').borderTopStyle, pageHint: style('#first .list-hint').whiteSpace,
          tileBeside: box('#first .list-title').left > box('#first .list-tile').right,
          inner: style('#inner .list-title').whiteSpace + ' ' + style('#inner .list-text').display,
        };
      });
      assert.ok(seen.over <= 0, 'nothing wider than the window');
      assert.ok(seen.hintBelow, 'the hint is on its own line');
      assert.equal(seen.right, 14, 'the control stands at the right edge');
      assert.deepEqual(seen.lines, ['solid', 'solid'], 'a line above every row, a pressed one too');
      assert.equal(seen.pressWide, 0);
      assert.equal(new Set(seen.starts).size, 1, 'titles line up');
      assert.deepEqual([seen.body, seen.gone], ['none', 'none']);
      assert.deepEqual([seen.frame, seen.pageHint, seen.tileBeside], ['none', 'nowrap', true]);
      assert.equal(seen.inner, 'nowrap contents', 'a setting inside a page row keeps the plain look');
    }
    await page.evaluate(() => document.querySelector('#opens').classList.add('expanded'));
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('#opens .list-body')).display), 'block');
  } finally {
    await browser.close();
  }
});
