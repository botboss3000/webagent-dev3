// Browser fixture: the shared carousel passes vertical wheel/trackpad and touch gestures to the
// page, scrolls horizontally on horizontal input, masks only sides with hidden content, and draws
// transparent row-sized chevron buttons outside the mask that scroll 75% of the strip's width.
// `fade` and `chevrons` switch independently, and teardown restores the strip.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json' };

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css">
<style>
*,*::before,*::after{box-sizing:border-box}html,body{margin:0}
body{padding:80px 0 1200px;font:14px system-ui}
#stage{width:260px;margin-left:20px}
.strip{display:flex;align-items:center;gap:6px;height:32px}
.chip{flex:none;width:90px;height:24px;border:0;border-radius:999px;background:#ddd}
.tall{height:46px}
</style>
<div id="stage"></div>
<div style="height:1000px"></div>
<script type="module">
import { makeCarousel } from '/web/components/carousel/carousel.js';
window.makeCarousel = makeCarousel;
window.mount = (options = {}) => {
  window.stop?.();
  const stage = document.querySelector('#stage');
  stage.replaceChildren();
  const strip = document.createElement('div');
  strip.className = 'strip' + (options.tall ? ' tall' : '');
  const count = options.few ? 2 : 8;
  for (let i = 1; i <= count; i += 1) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'chip';
    chip.textContent = 'Chip ' + i;
    strip.append(chip);
  }
  stage.append(strip);
  window.strip = strip;
  window.stop = window.makeCarousel(strip, options);
  return true;
};
window.ready = true;
</script>`;

async function withPage(viewport, run, contextOptions = {}) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') {
      response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      return response.end(PAGE);
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch {
      response.writeHead(404);
      response.end('{}');
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const context = await browser.newContext({ viewport, ...contextOptions });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    await run(page);
    assert.deepEqual(errors, []);
    await context.close();
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const mount = async (page, options = {}) => {
  await page.evaluate((options) => { window.scrollTo(0, 0); window.mount(options); }, options);
  await page.waitForFunction(() => {
    const link = document.querySelector('link[href*="carousel.css"]');
    return link?.sheet && getComputedStyle(window.strip).overflowX === 'auto';
  });
};
const state = (page) => page.evaluate(() => {
  const strip = window.strip;
  const host = strip.parentElement?.classList.contains('carousel-host') ? strip.parentElement : null;
  const buttons = host ? [...host.querySelectorAll('.carousel-chevron')] : [];
  const style = getComputedStyle(strip);
  const rect = strip.getBoundingClientRect();
  const buttonRects = buttons.map((button) => {
    const box = button.getBoundingClientRect(), svg = button.querySelector('svg')?.getBoundingClientRect();
    return { side: button.classList.contains('carousel-chevron-left') ? 'left' : 'right', hidden: button.hidden, width: box.width, height: box.height,
      centerY: box.top + box.height / 2, svg: svg ? { width: svg.width, height: svg.height } : null,
      background: getComputedStyle(button).backgroundColor, backgroundImage: getComputedStyle(button).backgroundImage,
      border: getComputedStyle(button).borderTopWidth, label: button.getAttribute('aria-label'), title: button.title };
  });
  return {
    scrollLeft: strip.scrollLeft, scrollWidth: strip.scrollWidth, clientWidth: strip.clientWidth,
    fadeLeft: strip.classList.contains('carousel-fade-left'), fadeRight: strip.classList.contains('carousel-fade-right'),
    mask: style.maskImage || style.webkitMaskImage || 'none', overflowX: style.overflowX,
    host: Boolean(host), buttonsInside: buttons.some((button) => strip.contains(button)), buttons: buttonRects,
    stripHeight: rect.height, stripCenterY: rect.top + rect.height / 2,
  };
});

test('vertical wheel and fine trackpad input scroll the page; horizontal input scrolls the strip', async () => {
  await withPage({ width: 800, height: 600 }, async (page) => {
    await mount(page);
    const overStrip = async () => {
      await page.evaluate(() => window.scrollTo(0, 0));
      const box = await page.locator('#stage').boundingBox();
      await page.mouse.move(box.x + 120, box.y + 16);
    };
    await overStrip();
    await page.mouse.wheel(0, 180);
    await page.waitForFunction(() => window.scrollY > 50);
    assert.equal(await page.evaluate(() => window.strip.scrollLeft), 0, 'a vertical wheel leaves the strip alone');

    // Fine trackpad steps in both axes.
    await overStrip();
    await page.mouse.wheel(0, 12);
    await page.waitForFunction(() => window.scrollY > 0);
    assert.equal(await page.evaluate(() => window.strip.scrollLeft), 0, 'fine vertical trackpad input leaves the strip alone');
    await overStrip();
    await page.mouse.wheel(36, 0);
    await page.waitForFunction(() => window.strip.scrollLeft > 0);
    assert.equal(await page.evaluate(() => window.scrollY), 0, 'horizontal trackpad input does not scroll the page');

    // A diagonal gesture follows its dominant axis.
    await page.evaluate(() => { window.scrollTo(0, 0); window.strip.scrollLeft = 0; });
    await overStrip();
    await page.mouse.wheel(10, 60);
    await page.waitForFunction(() => window.scrollY > 20);
    assert.equal(await page.evaluate(() => window.strip.scrollLeft), 0, 'a vertical-dominant diagonal passes to the page');
    await overStrip();
    await page.mouse.wheel(60, 10);
    await page.waitForFunction(() => window.strip.scrollLeft > 0);
  });
});

test('fade masks and row-sized transparent chevrons appear only on sides that hide content', async () => {
  await withPage({ width: 800, height: 600 }, async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await mount(page);
    await page.waitForFunction(() => !document.querySelector('.carousel-chevron-right').hidden);
    let seen = await state(page);
    assert.equal(seen.fadeRight, true);
    assert.equal(seen.fadeLeft, false);
    assert.notEqual(seen.mask, 'none', 'the right side is masked');
    assert.equal(seen.host, true);
    assert.equal(seen.buttonsInside, false, 'the buttons stay outside the masked strip');
    const right = seen.buttons.find((button) => button.side === 'right');
    const left = seen.buttons.find((button) => button.side === 'left');
    assert.equal(left.hidden, true);
    assert.equal(right.hidden, false);
    assert.equal(right.label, 'Scroll right');
    assert.equal(right.title, 'Scroll right');
    assert.equal(right.background, 'rgba(0, 0, 0, 0)');
    assert.equal(right.backgroundImage, 'none');
    assert.equal(right.border, '0px');
    assert.deepEqual(right.svg, { width: 22, height: 22 });
    assert.equal(Math.round(right.height), Math.round(seen.stripHeight));
    assert.ok(Math.abs(right.centerY - seen.stripCenterY) <= 1, 'the chevron is vertically centered in the row');
    assert.ok(right.width >= 28 && right.width <= 44, 'the chevron box follows the row height');

    await page.evaluate(() => { window.strip.scrollLeft = 200; });
    await page.waitForFunction(() => window.strip.classList.contains('carousel-fade-left') && window.strip.classList.contains('carousel-fade-right'));
    seen = await state(page);
    assert.equal(seen.fadeLeft, true);
    assert.equal(seen.buttons.every((button) => !button.hidden), true);
    assert.match(seen.mask, /linear-gradient/);

    await page.evaluate(() => { window.strip.scrollLeft = window.strip.scrollWidth; });
    await page.waitForFunction(() => !window.strip.classList.contains('carousel-fade-right') && window.strip.classList.contains('carousel-fade-left'));
    seen = await state(page);
    assert.equal(seen.buttons.find((button) => button.side === 'left').hidden, false);
    assert.equal(seen.buttons.find((button) => button.side === 'right').hidden, true);

    // Taller rows get a taller box while the glyph stays 22px and centered.
    await mount(page, { tall: true });
    await page.waitForFunction(() => !document.querySelector('.carousel-chevron-right').hidden);
    const tall = await state(page);
    const tallRight = tall.buttons.find((button) => button.side === 'right');
    assert.ok(Math.abs(tallRight.height - tall.stripHeight) <= 1);
    assert.deepEqual(tallRight.svg, { width: 22, height: 22 });
    assert.ok(Math.abs(tallRight.centerY - tall.stripCenterY) <= 1);

    // A strip that fits has no fade and no visible chevrons.
    await mount(page, { few: true });
    await page.waitForTimeout(80);
    const fits = await state(page);
    assert.equal(fits.fadeLeft, false);
    assert.equal(fits.fadeRight, false);
    assert.equal(fits.mask, 'none');
    assert.equal(fits.buttons.every((button) => button.hidden), true);
  });
});

test('chevron clicks scroll 75% of the strip width; fade and chevrons switch independently', async () => {
  await withPage({ width: 800, height: 600 }, async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await mount(page);
    await page.waitForFunction(() => !document.querySelector('.carousel-chevron-right').hidden);
    const width = await page.evaluate(() => window.strip.clientWidth);
    await page.locator('.carousel-chevron-right').click();
    await page.waitForFunction(() => window.strip.scrollLeft > 0);
    const rightStep = await page.evaluate(() => window.strip.scrollLeft);
    assert.ok(Math.abs(rightStep - width * 0.75) <= 2, `right chevron moved ${rightStep}, expected ${width * 0.75}`);
    await page.waitForFunction(() => !document.querySelector('.carousel-chevron-left').hidden);
    await page.locator('.carousel-chevron-left').click();
    await page.waitForFunction(() => window.strip.scrollLeft < 2);
    assert.ok((await page.evaluate(() => window.strip.scrollLeft)) <= 2, 'left chevron returns toward the start');

    await mount(page, { fade: false });
    await page.waitForFunction(() => !document.querySelector('.carousel-chevron-right').hidden);
    const noFade = await state(page);
    assert.equal(noFade.fadeRight, false);
    assert.equal(noFade.mask, 'none');
    assert.equal(noFade.buttons.find((button) => button.side === 'right').hidden, false);

    await mount(page, { chevrons: false });
    await page.waitForFunction(() => window.strip.classList.contains('carousel-fade-right'));
    const noButtons = await state(page);
    assert.equal(noButtons.host, false);
    assert.equal(noButtons.buttons.length, 0);
    assert.equal(noButtons.mask === 'none', false);
    assert.equal(await page.evaluate(() => window.strip.parentElement.id), 'stage');

    await mount(page, { fade: false, chevrons: false });
    await page.waitForTimeout(80);
    const plain = await state(page);
    assert.equal(plain.host, false);
    assert.equal(plain.fadeLeft || plain.fadeRight, false);
    assert.equal(plain.mask, 'none');
    assert.equal(plain.buttons.length, 0);
    // Wheel handling remains on the bare carousel.
    const box = await page.locator('#stage').boundingBox();
    await page.mouse.move(box.x + 120, box.y + 16);
    await page.mouse.wheel(60, 0);
    await page.waitForFunction(() => window.strip.scrollLeft > 0);
  });
});

test('teardown restores the strip and removes the wrapper and listeners', async () => {
  await withPage({ width: 800, height: 600 }, async (page) => {
    await mount(page);
    await page.waitForFunction(() => !document.querySelector('.carousel-chevron-right').hidden);
    const after = await page.evaluate(() => {
      window.stop();
      const strip = window.strip;
      return { parent: strip.parentElement.id, cls: strip.className, dataset: strip.dataset.carousel || '',
        host: document.querySelectorAll('.carousel-host').length, buttons: document.querySelectorAll('.carousel-chevron').length };
    });
    assert.deepEqual(after, { parent: 'stage', cls: 'strip', dataset: '', host: 0, buttons: 0 });
  });
});

test('vertical and mid-strip touch gestures are left to the browser', async () => {
  await withPage({ width: 390, height: 844 }, async (page) => {
    await mount(page);
    const result = await page.evaluate(() => {
      const strip = window.strip;
      strip.scrollLeft = 100;
      const touch = (x, y) => new Touch({ identifier: 1, target: strip, clientX: x, clientY: y });
      const start = new TouchEvent('touchstart', { bubbles: true, cancelable: true, touches: [touch(200, 16)] });
      strip.dispatchEvent(start);
      const vertical = new TouchEvent('touchmove', { bubbles: true, cancelable: true, touches: [touch(200, 40)] });
      strip.dispatchEvent(vertical);
      const horizontal = new TouchEvent('touchmove', { bubbles: true, cancelable: true, touches: [touch(180, 40)] });
      strip.dispatchEvent(horizontal);
      strip.dispatchEvent(new TouchEvent('touchend', { bubbles: true, cancelable: true, touches: [] }));
      return { vertical: vertical.defaultPrevented, horizontal: horizontal.defaultPrevented };
    });
    assert.deepEqual(result, { vertical: false, horizontal: false }, 'the carousel leaves vertical touch and mid-strip horizontal touch to the browser');
  }, { hasTouch: true, isMobile: true });
});
