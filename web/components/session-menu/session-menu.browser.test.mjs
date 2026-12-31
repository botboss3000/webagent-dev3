// The session menu never shows its rows unstyled: while a stylesheet is late it shows a glimmer,
// a failed download is retried, and a long press that opens it selects no text in it.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><div id="rows"><div class="row" style="height:60px;margin-top:40px">First session</div></div>');
      return;
    }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const touch of [false, true]) for (const light of [false, true]) {
    const context = await browser.newContext({ reducedMotion: 'reduce', hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 } });
    // `sheet` names the stylesheet to hold back; `serve(route)` decides what it gets.
    const open = async (sheet, serve, shared = false) => {
      const page = await context.newPage();
      page.setDefaultTimeout(8000);
      if (shared) await page.addInitScript(() => { window.sharedRow = true; });
      if (sheet) await page.route('**/' + sheet, serve);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await page.evaluate(async (light) => {
        document.body.classList.toggle('light-mode', light);
        const { bindSessionMenu } = await import('/web/components/session-menu/session-menu.js');
        window.failures = [];
        const none = () => {};
        bindSessionMenu(document.getElementById('rows'), {
          rowSelector: '.row',
          itemFor: () => ({ id: '47836811-181c-44f6-a896-0079e3e87681', agent_id: 'agent-b45439f9ccad494a2f5a6f40249cc524', ...(window.sharedRow ? { shared: true, can_delete: false, owner_name: 'Ann' } : {}) }),
          actionsFor: () => ({ pin: none, rename: none, refresh: none, flag: none, settle: none, archive: none, leave: () => { window.left = true; } }),
          onError: (error) => window.failures.push(error.message),
        });
      }, light);
      return page;
    };
    const press = async (page, hold = 650) => {
      if (!touch) { await page.locator('.row').click({ button: 'right', position: { x: 60, y: 20 } }); return; }
      const cdp = await context.newCDPSession(page);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: 60, y: 60 }] });
      await page.waitForTimeout(hold);
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    };
    const styled = async (page) => {
      const pin = page.locator('.session-menu [data-action="pin"]');
      await pin.waitFor();
      const look = await pin.evaluate((node) => {
        const style = getComputedStyle(node);
        const box = node.closest('.popover').getBoundingClientRect();
        return { display: style.display, border: style.borderTopWidth, select: style.userSelect, glimmer: document.querySelectorAll('.session-menu-loading').length, inside: box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight };
      });
      assert.deepEqual(look, { display: 'flex', border: '0px', select: 'none', glimmer: 0, inside: true });
    };

    // A chat somebody else shared offers Leave chat and nothing only its owner may do; one's own has no Leave.
    let shared = await open('', null, true);
    await press(shared);
    await shared.getByRole('menuitem', { name: 'Leave chat' }).waitFor();
    assert.equal(await shared.locator('.session-menu :is([data-action="archive"], [data-action="rename"], [data-action="pin"])').count(), 0);
    await shared.getByRole('menuitem', { name: 'Leave chat' }).click();
    assert.equal(await shared.evaluate(() => window.left), true);
    await shared.close();
    shared = await open('', null);
    await press(shared);
    await shared.locator('.session-menu [data-action="pin"]').waitFor();
    assert.equal(await shared.locator('.session-menu [data-action="leave"]').count(), 0);
    // Settle is there in both list views. Session id shows no id; it copies the agent's and the session's.
    assert.equal(await shared.locator('.session-menu [data-action="settle"]').innerText(), 'Settle session');
    assert.equal(await shared.locator('.session-menu [data-action="copy_agent_id"]').count(), 0);
    const ids = shared.locator('.session-menu [data-action="copy_session_id"]');
    assert.equal(await ids.innerText(), 'Session id');
    await shared.evaluate(() => { Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text) => { window.copied = text; } } }); });
    await ids.click();
    assert.equal(await ids.innerText(), 'Copied ✓');
    assert.equal(await shared.evaluate(() => window.copied), 'agent-b45439f9ccad494a2f5a6f40249cc524, session: 47836811-181c-44f6-a896-0079e3e87681');
    await shared.waitForSelector('.popover', { state: 'detached' });
    await shared.evaluate(() => localStorage.setItem('v3:sessions-mode', 'list'));
    await shared.waitForTimeout(750);
    await press(shared);
    await shared.locator('.session-menu [data-action="settle"]').waitFor();
    await shared.evaluate(() => localStorage.removeItem('v3:sessions-mode'));
    await shared.close();

    // A late stylesheet: the glimmer, not bare buttons, then the finished menu.
    let release;
    const held = new Promise((resolve) => { release = resolve; });
    let page = await open('session-menu.css', async (route) => { await held; await route.continue(); });
    await press(page);
    await page.locator('.session-menu-loading .sk-shimmer').first().waitFor();
    assert.equal(await page.locator('.session-menu button').count(), 0);
    release();
    await styled(page);
    await page.close();

    // The popover's own late stylesheet: nothing is visible until it applies.
    let releasePopover;
    const heldPopover = new Promise((resolve) => { releasePopover = resolve; });
    page = await open('popover.css', async (route) => { await heldPopover; await route.continue(); });
    await press(page);
    await page.locator('.popover').waitFor({ state: 'attached' });
    assert.equal(await page.locator('.popover').isVisible(), false);
    releasePopover();
    await styled(page);
    await page.close();

    // One failed download is retried without a reload.
    let failed = 0;
    page = await open('session-menu.css', (route) => (failed++ ? route.continue() : route.abort()));
    await press(page);
    await styled(page);
    await page.close();

    // Downloads that keep failing close the menu and say so; the next press starts over.
    let broken = true;
    page = await open('session-menu.css', (route) => (broken ? route.abort() : route.continue()));
    await page.waitForTimeout(1800);
    await press(page);
    await page.waitForFunction(() => window.failures.length === 1);
    await page.waitForFunction(() => !document.querySelector('.popover'));
    broken = false;
    await press(page);
    await styled(page);
    await page.close();

    // Held long after the menu opened: no text is selected, and the system's own menu stays away.
    page = await open();
    await press(page, 2000);
    await styled(page);
    assert.equal(await page.evaluate(() => String(getSelection())), '');
    assert.equal(await page.locator('.session-menu span').first().evaluate((node) => node.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))), false);
    await context.close();
  }
} finally {
  await browser?.close();
  server.close();
}
