// The grid lines cards up by the space it is given, not by the window: equal columns, equal heights
// in a row, one column where space is short, and cards whose feet line up.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';

const css = async (name) => readFile(new URL(name, import.meta.url), 'utf8');

test('columns, spans and heights follow the grid\'s own width', async () => {
  const styles = (await Promise.all(['../../shell/tokens.css', './grid.css', '../card/card.css'].map(css))).join('\n');
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    const page = await browser.newPage({viewport: {width: 1400, height: 900}});
    await page.setContent(`<!doctype html><style>${styles}</style><div id="space"></div>`);
    /** Draws a grid in a space this wide: each row as [left, width, height] of its cards. */
    const rows = (width, kind, spans, style = '') => page.evaluate(([wide, name, shares, css]) => {
      const space = document.querySelector('#space');
      space.style.width = wide + 'px';
      space.innerHTML = `<div class="grid ${name}" style="${css}">${shares.map((span, at) => `<div class="card" style="--span:${span}"><div>${'word '.repeat(at % 2 ? 60 : 2)}</div><div class="card-foot">foot</div></div>`).join('')}</div>`;
      const found = new Map();
      for (const card of space.querySelectorAll('.card')) {
        const box = card.getBoundingClientRect();
        const foot = card.lastElementChild.getBoundingClientRect();
        if (!found.has(box.top)) found.set(box.top, []);
        found.get(box.top).push({left: Math.round(box.left), width: Math.round(box.width), height: Math.round(box.height), foot: Math.round(foot.bottom)});
      }
      return {rows: [...found.values()], over: space.firstElementChild.scrollWidth > wide};
    }, [width, kind, spans, style]);
    const shape = async (...given) => (await rows(...given)).rows.map((row) => row.length);
    const five = [4, 4, 4, 4, 4];

    assert.deepEqual(await shape(1000, '', five), [4, 1], 'as many as fit');
    assert.deepEqual(await shape(500, '', five), [2, 2, 1], 'fewer beside an open chat, in the same window');
    assert.deepEqual(await shape(200, '', five), [1, 1, 1, 1, 1], 'one where less than a column fits');
    assert.deepEqual(await shape(1000, '', five, '--grid-columns:2'), [2, 2, 1], 'never more than asked for');
    assert.deepEqual(await shape(300, 'grid-narrow', five, '--grid-columns:6'), [2, 2, 1], 'a number of columns still gives way');
    assert.deepEqual(await shape(1000, 'grid-one', five), [1, 1, 1, 1, 1]);
    const shares = [6, 3, 3, 12, 4];
    assert.deepEqual(await shape(1000, 'grid-twelfths', shares), [3, 1, 1], 'a half and two quarters, a whole row');
    assert.deepEqual(await shape(700, 'grid-twelfths', shares), [2, 1, 1, 1], 'halves in a narrower space, a whole row stays whole');
    assert.deepEqual(await shape(400, 'grid-twelfths', shares), [1, 1, 1, 1, 1], 'whole rows in the narrowest');

    for (const width of [200, 390, 700, 1000]) {
      for (const kind of ['', 'grid-narrow', 'grid-wide']) {
        const drawn = await rows(width, kind, five);
        assert.equal(drawn.over, false, `nothing sticks out at ${width}`);
        assert.equal(new Set(drawn.rows.flat().map((card) => card.width)).size, 1, `equal columns at ${width}`);
        for (const row of drawn.rows) {
          assert.equal(new Set(row.map((card) => card.height)).size, 1, `equal heights in a row at ${width}`);
          assert.equal(new Set(row.map((card) => card.foot)).size, 1, `feet line up at ${width}`);
        }
        assert.deepEqual(drawn.rows.at(-1).map((card) => card.left), drawn.rows[0].slice(0, drawn.rows.at(-1).length).map((card) => card.left), 'the last row keeps the column lines');
      }
    }
    const open = (await rows(1000, 'grid-top', [4, 4])).rows[0];
    assert.notEqual(open[0].height, open[1].height, 'blocks that open and close keep their own height');
  } finally { await browser.close(); }
});
