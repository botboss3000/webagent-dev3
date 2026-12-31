// In a window too short for a list and its answer, picking a row in Safety or FAQ brings its answer on screen.
import test from 'node:test';
import assert from 'node:assert/strict';
import { phone } from './landing.fixture.mjs';

for (const [width, height] of [[683, 320], [844, 390], [932, 430], [375, 480]]) {
  test(`In a ${width}x${height} window a picked row or asked question brings its answer on screen, and the page rests there`, { timeout: 90000 }, async () => {
    const page = await phone(width, height);
    // Its heading is below the header and above the end of the window, once the page has stopped in that section.
    const shown = (id, words) => page.waitForFunction(([section, text]) => {
      const head = [...document.querySelectorAll(`#${section} .fq-ans :is(h3,.q)`)].find((h) => h.textContent.includes(text) && h.getBoundingClientRect().height), r = head?.getBoundingClientRect();
      const same = window.lastY === scrollY && r && r.top >= document.querySelector('.nav').offsetHeight - 1 && r.bottom <= innerHeight;
      window.lastY = scrollY;
      window.stillFor = same ? (window.stillFor || 0) + 1 : 0;
      return window.stillFor > 15;
    }, [id, words], { timeout: 15000, polling: 60 }).catch(async () => assert.fail(`${words}: not at rest on screen, view ${await page.evaluate(() => window.viewNow())}`));
    const top = async (id) => { await page.evaluate((name) => document.querySelector(`.nav a[href="#${name}"]`).click(), id); await page.waitForTimeout(1500); };
    // A real tap, where the row is; the row is brought in first, as a visitor swipes to it.
    const tap = async (id, k) => {
      await page.evaluate(([section, at]) => document.querySelectorAll(`#${section} .fq-list button`)[at].scrollIntoView({ block: 'center', behavior: 'instant' }), [id, k]);
      await page.waitForTimeout(1300);
      const at = await page.evaluate(([section, n]) => { const r = document.querySelectorAll(`#${section} .fq-list button`)[n].getBoundingClientRect(); return { x: r.x + 60, y: r.y + r.height / 2 }; }, [id, k]);
      await page.touchscreen.tap(at.x, at.y);
    };
    const ask = async (words) => { await page.evaluate(() => document.querySelector('#fq-ask input').focus({ preventScroll: true })); await page.waitForTimeout(400); await page.keyboard.type(words); await page.keyboard.press('Enter'); };
    await top('faq'); await tap('faq', 0); await shown('faq', 'know how to code');
    await top('faq'); await tap('faq', 0); await shown('faq', 'know how to code');
    await tap('faq', 11); await shown('faq', 'match my website');
    await top('faq'); await ask('what if it makes a mistake'); await shown('faq', "doesn't know an answer");
    await top('safety'); await tap('safety', 0); await shown('safety', 'Refund my $240');
    await tap('safety', 5); await shown('safety', 'Book a haircut');
    assert.deepEqual(page.failed, []);
    await page.done();
  });
}
