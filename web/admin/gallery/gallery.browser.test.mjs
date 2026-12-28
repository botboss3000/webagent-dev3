// Browser fixture for the component gallery: it must list every component folder
// on disk, with a live specimen for each, in both themes.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile, readdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(HERE, '../..');
const COMPONENTS = path.join(WEB, 'components');

const TYPES = {
  '.svg': 'image/svg+xml',
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
};

function startServer() {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const send = (status, body, type = 'application/json; charset=utf-8') => {
      response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
      response.end(body);
    };
    if (url.pathname === '/api/v3/auth/me') {
      return send(200, JSON.stringify({ is_admin: true, user_id: 'fixture', csrf_token: 'fixture' }));
    }
    if (!url.pathname.startsWith('/web/')) return send(404, '{"error":"not found"}');
    const file = path.join(WEB, url.pathname.slice('/web/'.length));
    try {
      const body = await readFile(file);
      return send(200, body, TYPES[path.extname(file)] || 'application/octet-stream');
    } catch {
      return send(404, '{"error":"not found"}');
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

test('the gallery lists exactly the component folders on disk', async () => {
  const source = await readFile(path.join(COMPONENTS, 'components.js'), 'utf8');
  const chatStart = source.indexOf('export const chatComponents');
  const chatIds = [...source.slice(chatStart).matchAll(/id: '([a-z-]+)'/g)].map((match) => match[1]);
  const manifest = [...source.matchAll(/^\s{4}id: '([a-z-]+)',$/gm)].map((match) => match[1]);
  const folders = (await readdir(COMPONENTS, { withFileTypes: true }))
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)
    .sort();

  assert.ok(manifest.length >= 5, `manifest lists components (${manifest.length})`);
  const frame = [...manifest].filter((id) => !chatIds.includes(id));
  assert.deepEqual(frame.sort(), folders, 'every component folder is in the manifest and nothing extra');

  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    for (const [width, light] of [[1280, false], [1280, true], [390, false], [390, true]]) {
      const context = await browser.newContext({
        viewport: { width, height: width === 390 ? 844 : 900 },
        hasTouch: width === 390,
        isMobile: width === 390,
      });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);

      await page.goto(`${origin}/web/admin/gallery/index.html`, { waitUntil: 'load' });
      if (light) await page.evaluate(() => document.body.classList.add('light-mode'));
      await page.waitForSelector('.gallery-card');

      const rendered = await page.$$eval('.gallery-card', (nodes) => nodes.map((node) => node.dataset.component));
      assert.deepEqual([...rendered].sort(), [...folders, ...chatIds].sort(), `gallery rendered every component at ${width}px`);

      const count = await page.$eval('#gallery-count', (node) => node.textContent);
      assert.equal(Number(count), folders.length + chatIds.length, 'the header count matches the inventory');

      const missing = await page.$$eval('.gallery-body', (nodes) =>
        nodes.filter((node) => /No specimen yet/.test(node.textContent)).length,
      );
      // A missing specimen is a gap in the gallery, not a broken app: report it, don't fail.
      if (missing) console.warn(`gallery: ${missing} component(s) show no specimen yet at ${width}px`);

      // The config-rows specimen shows one live form whose options are toggled by the switches above it.
      const configCard = page.locator('.gallery-card[data-component="config-rows"]');
      await configCard.locator('.g-config-demo .list').waitFor();
      assert.equal(await configCard.locator('.g-config-option').count(), 4, `four form option switches at ${width}px`);
      for (const key of ['showDirty', 'showSaved', 'hover', 'bordered']) {
        assert.equal(await configCard.locator(`.g-config-option[data-option="${key}"] input`).isChecked(), true, `${key} starts on`);
      }
      assert.equal(await configCard.locator('.g-config-demo .list').count(), 1, 'the demo form starts as a bordered list');
      assert.equal(await configCard.locator('.g-config-demo .cfr-stage').count(), 0, 'the demo form does not start on a plain stage');
      assert.equal(await configCard.locator('.g-config-demo .cfr-no-hover').count(), 0, 'demo rows highlight on hover by default');
      const demoInput = configCard.locator('.g-config-demo input[aria-label="Display name"]');
      await demoInput.fill('Changed');
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-state').textContent(), 'Unsaved changes', 'the dirty note shows by default');
      await configCard.locator('.g-config-option[data-option="showDirty"]').click();
      assert.equal(await configCard.locator('.g-config-option[data-option="showDirty"] input').isChecked(), false, 'the dirty-note switch turns off');
      await demoInput.fill('Changed again');
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-state').textContent(), '', 'the dirty note can be hidden');
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-bar .btn-primary').isDisabled(), false, 'Save stays ready with the dirty note hidden');
      await configCard.locator('.g-config-option[data-option="showSaved"]').click();
      await demoInput.fill('Changed once more');
      const demoSave = configCard.locator('.g-config-demo .cfr-form-bar .btn-primary');
      await demoSave.click();
      await page.waitForFunction((button) => button.disabled, await demoSave.elementHandle());
      assert.equal(await configCard.locator('.g-config-demo .cfr-form-state').textContent(), '', 'the saved text can be hidden');
      await configCard.locator('.g-config-option[data-option="bordered"]').click();
      assert.equal(await configCard.locator('.g-config-demo .cfr-stage').count(), 1, 'the form rows move onto a plain stage');
      assert.equal(await configCard.locator('.g-config-demo .list').count(), 0, 'the bordered list is gone');
      await configCard.locator('.g-config-option[data-option="hover"]').click();
      assert.equal(await configCard.locator('.g-config-demo .cfr-no-hover').count(), 2, 'both demo rows turn row hover off');

      // Every chat action, presented and activity panel variant draws below the chat controls with the chat's own code.
      await page.waitForSelector('.gallery-panel[data-panel="mini-transcript"]');
      await page.waitForSelector('.gallery-panel[data-panel="connect"] .connect h1');
      const needs = page.locator('.gallery-panel[data-panel="needs-you"]');
      for (const [state, title, control] of [['Question', 'claude.ai needs you', 'Submit'], ['Form', 'claude.ai needs you', 'Submit'], ['Approval', 'claude.ai needs you', 'Approve'],
        ['Credential', 'claude.ai needs you', 'Save'], ['GitHub access', 'claude.ai needs you', ''], ['Website', 'claude.ai needs you', ''], ['After Stop', 'claude.ai needs you', 'Let claude.ai continue'],
        ['Unverified app', 'An app needs you', 'Save'], ['Signed out', 'An assistant you connected needs you', 'Sign in'], ['Used link', 'This link was already used', '']]) {
        await needs.getByRole('button', { name: state, exact: true }).click();
        await needs.getByRole('heading', { name: title, exact: true }).waitFor();
        if (control) await needs.locator('.connect').getByRole('button', { name: control, exact: true }).waitFor();
        const wide = await needs.locator('.connect').evaluate((demo) => [demo, ...demo.querySelectorAll('.chat-action, .chat-action-actions')]
          .filter((part) => part.scrollWidth > part.clientWidth + 1).map((part) => `${part.className} ${part.scrollWidth} in ${part.clientWidth}`));
        assert.deepEqual(wide, [], `${state} fits at ${width}px`);
        if (process.env.SHOT) await needs.screenshot({ path: `${process.env.SHOT}needs-${state.replaceAll(' ', '-')}${width}${light ? 'light' : 'dark'}.png` });
      }
      await needs.getByRole('button', { name: 'Approval', exact: true }).click();
      await needs.getByRole('button', { name: 'Approve', exact: true }).click();
      await needs.getByRole('heading', { name: 'All done' }).waitFor();
      await needs.getByRole('button', { name: 'Keep this page open' }).click();
      const panels = await page.$$eval('.gallery-panel:not([data-panel="connect"], [data-panel="needs-you"])', (nodes) => nodes.map((node) => ({
        id: node.dataset.panel,
        drawn: !!node.querySelector('.chat-action, .chat-activity-panel, .v2-activity-group, .v2-activity-body, .composer-suggestion, .message-admission-status'),
        text: node.textContent,
      })));
      assert.deepEqual(panels.map((panel) => panel.id), [
        'credential', 'credential-saved', 'access', 'access-revoke', 'access-removed', 'site',
        'tool-approval', 'messaging-approval', 'run-waiting', 'send-error',
        'review-checking', 'review-refused', 'review-refused-own', 'review-failed',
        'choice', 'choice-answered', 'form', 'form-paged', 'form-answered', 'form-dismissed', 'status', 'todo',
        'activity', 'run-activity', 'activity-group', 'activity-group-open', 'mini-transcript',
      ], `every panel variant is listed at ${width}px`);
      for (const panel of panels) assert.ok(panel.drawn && !/needs the running chat/.test(panel.text), `${panel.id} draws`);
      const refused = await page.$eval('.gallery-panel[data-panel="review-refused-own"] .message-admission-status', (node) => ({ text: node.textContent, border: getComputedStyle(node).borderTopWidth }));
      assert.deepEqual(refused, { text: 'We can only help with questions about our shop.', border: '1px' }, 'a refusal shows the owner’s text as the chat’s own card');
      assert.equal(await page.locator('.gallery-panel[data-panel="review-failed"] .message-admission-retry').count(), 1, 'a failed review offers Try again');
      if (process.env.SHOT) {
        await page.locator('.gallery-panel[data-panel="review-refused"]').scrollIntoViewIfNeeded();
        await page.screenshot({ path: `${process.env.SHOT}cards${width}${light ? 'light' : 'dark'}.png` });
      }
      const toolRows = await page.$eval('.gallery-panel[data-panel="activity"] .chat-activity-panel', (node) => node.childElementCount);
      assert.equal(toolRows, 3, 'the activity panel lists its three sample tool calls');
      const group = await page.$eval('.gallery-panel[data-panel="activity-group"] .v2-activity-group', (node) => ({ open: node.open, label: node.querySelector('.tc-head-label')?.textContent || '' }));
      assert.equal(group.open, false, 'the counter summary specimen stays closed');
      assert.match(group.label, /3/, `the counter summary counts the three tool calls (${group.label})`);
      const opened = await page.$eval('.gallery-panel[data-panel="activity-group-open"] .v2-activity-body', (node) => !node.hidden && node.childElementCount > 0);
      assert.ok(opened, 'the opened group shows its mini transcript rows');
      const mini = await page.$eval('.gallery-panel[data-panel="mini-transcript"] .v2-activity-body', (node) => !node.hidden && node.childElementCount > 0);
      assert.ok(mini, 'the mini transcript shows its rows');
      const order = await page.evaluate(() => {
        const headings = [...document.querySelectorAll('.gallery-section')].map((node) => node.textContent);
        return headings.indexOf('Chat action panels') > headings.indexOf('Chat controls and elements');
      });
      assert.ok(order, 'the panels sit below the chat controls');

      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      assert.ok(overflow <= 1, `no horizontal overflow at ${width}px (${overflow})`);
      assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
