// Browser fixture: the card "Sign-in From Your Website" (website-sign-in.js) on stubbed answers, at phone width
// (light) and desktop (dark): what each kind of agent shows, making and removing keys, the secret that is shown
// once, a change made elsewhere meanwhile, refusals as plain text and the code for the website's developer.
import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';

const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const CSS = ['shell/tokens.css', 'shared-assets/shared/css/design-system.css', 'components/card/card.css', 'components/grid/grid.css', 'components/list/list.css', 'components/button/button.css',
  'components/config-controls/config-controls.css', 'components/config-rows/config-rows.css', 'components/models/save-indicator.css', 'components/confirm-dialog/confirm-dialog.css',
  'pages/shared/agents.css', 'pages/shared/settings-look/settings-look.css', 'pages/shared/settings-look/records.css', 'pages/agent/embedding/embedding.css'];

async function withCard({ touch, state }, body) {
  const server = http.createServer(async (request, response) => {
    try {
      const at = new URL(request.url, 'http://localhost').pathname;
      if (at === '/') { response.setHeader('content-type', 'text/html'); response.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">' + CSS.map((file) => `<link rel="stylesheet" href="/web/${file}">`).join('') + '<main id="host" style="padding:12px"></main>'); return; }
      if (at === '/config/ui/vibrate.json') { response.setHeader('content-type', 'application/json'); response.end('{"enabled":false}'); return; }
      const file = path.resolve(root, '.' + at);
      if (!file.startsWith(root + '/web/')) throw Error('outside');
      response.setHeader('content-type', file.endsWith('.css') ? 'text/css' : 'text/javascript');
      response.end(await fs.readFile(file));
    } catch { response.statusCode = 404; response.end('missing'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const context = await browser.newContext({ hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 }, permissions: ['clipboard-read', 'clipboard-write'] });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.evaluate(async ({ given, light }) => {
      document.body.classList.toggle('light-mode', light);
      const { createWebsiteSignIn } = await import('/web/pages/agent/embedding/website-sign-in.js');
      const { recordsPage } = await import('/web/pages/shared/settings-look/records.js');
      const shown = (at) => ['made', 'up', 'words', at].join('-');
      const stub = window.stub = { calls: [], made: 0, state: { accounts: 'own', enabled: false, revision: 0, keys: [], refused: [], agents: [], max_lifetime_seconds: 600, ...given } };
      const request = async (url, method = 'GET', sent) => {
        stub.calls.push([method, url, sent]);
        if (stub.status) throw Object.assign(Error("Only the agent's owner can set up sign-in from a website"), { status: stub.status });
        const now = stub.state;
        if (method === 'PUT') { if (sent.expected_revision !== now.revision) throw Object.assign(Error('This changed meanwhile; reload the page'), { status: 409 }); Object.assign(now, { enabled: sent.enabled, revision: now.revision + 1, restored_at: sent.enabled ? null : now.restored_at }); }
        if (method === 'DELETE') Object.assign(now, { keys: now.keys.filter((key) => !url.endsWith(key.kid)), revision: now.revision + 1 });
        if (method === 'POST') { const kid = 'kid-' + ++stub.made; now.connection_id = 'connection-1'; now.revision += 1; now.keys.push({ kid, created_at: 1766740000, last_used_at: null }); return { connection_id: 'connection-1', kid, secret: shown(stub.made) }; }
        return structuredClone(now);
      };
      stub.status = given.status;
      const made = createWebsiteSignIn(recordsPage(document.querySelector('#host'), 'Embedding Options'), request, { agentId: 'one' });
      await made.ready;
      stub.absent = made.absent;
    }, { given: state, light: touch });
    const fits = async () => assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), true, 'no sideways scroll');
    const shot = async (label) => { if (process.env.SHOTS) await page.screenshot({ path: path.join(process.env.SHOTS, `card-${label}-${touch ? 'phone' : 'desktop'}.png`), fullPage: true }); };
    await body({ page, fits, shot });
    await fits();
    assert.deepEqual(errors, []);
  } finally { await browser.close(); server.close(); }
}

for (const touch of [true, false]) {
  test(`${touch ? 'phone' : 'desktop'}: after a backup the owner is told to look through the keys`, async () => {
    const key = (kid) => ({ kid, created_at: 1766740000, last_used_at: null });
    await withCard({ touch, state: { connection_id: 'connection-1', keys: [key('kid-old'), key('kid-new')], restored_at: 1766750000 } }, async ({ page, fits, shot }) => {
      const told = page.getByText('keys you had removed may be here again');
      await told.waitFor();
      await shot('restored');
      await fits();
      await page.getByRole('button', { name: 'Remove key kid-old' }).click();
      await page.getByRole('button', { name: 'Remove key', exact: true }).click();
      await page.waitForFunction(() => window.stub.state.keys.length === 1);
      assert.equal(await told.count(), 1, 'removing one key is not the whole look');
      await page.getByRole('switch', { name: 'Let people in from your website' }).or(page.getByRole('checkbox', { name: 'Let people in from your website' })).first().press('Space');
      await told.waitFor({ state: 'detached' });
    });
  });
  test(`${touch ? 'phone' : 'desktop'}: a key, its secret once, the switch, and its removal`, async () => {
    await withCard({ touch, state: { agents: [{ id: 'two', name: 'Second helper', known: true }, { id: 'three', known: false }] } }, async ({ page, fits, shot }) => {
      await page.getByText('The same people and keys count for Second helper.').waitFor();
      await page.getByText('For 1 of your agents this could not be read.').waitFor();
      const toggle = page.getByRole('switch', { name: 'Let people in from your website' }).or(page.getByRole('checkbox', { name: 'Let people in from your website' })).first();
      assert.equal(await toggle.isDisabled(), true, 'no key yet');
      await page.getByRole('button', { name: 'New key' }).click();
      await page.getByText('made-up-words-1', { exact: true }).waitFor();
      await page.getByRole('button', { name: 'Copy secret' }).click();
      await page.getByRole('button', { name: 'Copied' }).waitFor();
      assert.equal(await page.evaluate(() => navigator.clipboard.readText()), 'made-up-words-1');
      // Switching on keeps the secret on screen: it cannot be shown again.
      await toggle.press('Space');
      await page.waitForFunction(() => window.stub.state.enabled === true);
      await page.getByText('made-up-words-1', { exact: true }).waitFor();
      await shot('secret');
      // The developer's part names this connection and the newest key, and never the secret.
      await page.getByText('For your website’s developer').click();
      const code = page.locator('details .embed-tag');
      assert.match(await code.first().textContent(), /keyid: 'kid-1', audience: 'connection-1'/);
      await page.getByRole('combobox', { name: 'On your server' }).selectOption({ label: 'Python (PyJWT)' });
      assert.match(await code.first().textContent(), /"aud": "connection-1"[^]*"kid": "kid-1"/);
      assert.match(await code.last().textContent(), /data-agent="one" data-identify="chatPass"/);
      assert.equal((await code.allTextContents()).some((text) => text.includes('made-up-words')), false);
      await fits();
      await shot('developer');
      await page.getByRole('button', { name: 'New key' }).click();
      await page.getByText('made-up-words-2', { exact: true }).waitFor();
      assert.equal(await page.getByText('made-up-words-1', { exact: true }).count(), 0);
      assert.equal(await page.getByRole('button', { name: 'New key' }).count(), 0, 'two keys at most');
      // Cancel changes nothing; approving removes that key only.
      await page.getByRole('button', { name: 'Remove key kid-1' }).click();
      await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
      assert.equal(await page.evaluate(() => window.stub.state.keys.length), 2);
      await page.getByRole('button', { name: 'Remove key kid-1' }).click();
      await page.getByRole('dialog').getByText('Everybody who came in with it is signed out').waitFor();
      await page.getByRole('dialog').getByRole('button', { name: 'Remove key' }).click();
      await page.getByRole('button', { name: 'Remove key kid-1' }).waitFor({ state: 'detached' });
      assert.deepEqual(await page.evaluate(() => window.stub.state.keys.map((key) => key.kid)), ['kid-2']);
    });
  });

  test(`${touch ? 'phone' : 'desktop'}: a change made elsewhere is shown, and refusals are only text`, async () => {
    const refused = [{ reason: 'too_long', explanation: 'The pass was valid for 60 minutes; the most is 10.', origin: 'https://shop.example', kid: null, first_at: 1766740000, last_at: 1766750000, repeats: 3 },
      { reason: 'x', explanation: '<img src=x onerror="window.ran=1">\u202Eabc', origin: '<script>window.ran=1</script>', kid: '<b>k</b>', first_at: 1, last_at: 2, repeats: 1 }];
    await withCard({ touch, state: { enabled: true, revision: 4, connection_id: 'connection-1', keys: [{ kid: 'kid-9', created_at: 1766740000, last_used_at: 1766750000 }], refused } }, async ({ page, shot }) => {
      await page.getByText('Refused lately').click();
      await page.getByText('The pass was valid for 60 minutes; the most is 10.').waitFor();
      await page.getByText(/3 times · https:\/\/shop\.example/).waitFor();
      await page.getByText('<script>window.ran=1</script>', { exact: false }).waitFor();
      assert.deepEqual(await page.evaluate(() => [window.ran, document.querySelectorAll('.site-sign-in img, .site-sign-in b, .site-sign-in script').length]), [undefined, 0]);
      await shot('refused');
      await page.evaluate(() => { Object.assign(window.stub.state, { revision: 5, enabled: false }); });
      await page.getByRole('switch').or(page.getByRole('checkbox')).first().press('Space');
      await page.getByText('This changed meanwhile; reload the page').first().waitFor();
      await page.waitForTimeout(50);
      assert.equal(await page.getByRole('switch').or(page.getByRole('checkbox')).first().isChecked(), false, 'as the server has it');
    });
  });
}

test('an agent with the accounts of the app is sent to Members & Access, or sees nothing where that is not offered', async () => {
  await withCard({ touch: true, state: { accounts: 'app', own_possible: true } }, async ({ page, shot }) => {
    assert.equal(await page.getByRole('link', { name: 'Members & Access' }).getAttribute('href'), '/agent/one/members');
    assert.equal(await page.evaluate(() => window.stub.absent), false);
    assert.equal(await page.getByRole('button').count(), 0);
    await shot('app-accounts');
  });
  for (const state of [{ accounts: 'app', own_possible: false }, { status: 403 }]) {
    await withCard({ touch: true, state }, async ({ page }) => { assert.equal(await page.evaluate(() => window.stub.absent), true, JSON.stringify(state)); });
  }
});
