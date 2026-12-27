// dialogs.js on a real page (Chromium): without the take-over mark it answers alert, confirm and
// prompt itself and reports them; with the mark it calls the page's real ones, for the person.
// PLAYWRIGHT_MODULE=… node web/browser-extension/dialogs.browser.test.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const dialogs = await fs.readFile(new URL('./dialogs.js', import.meta.url), 'utf8');

const browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || undefined});
const page = await browser.newPage();
const shown = [];
page.on('dialog', dialog => { shown.push(dialog.type() + ':' + dialog.message()); dialog.accept(); });
await page.setContent('<p>page</p>');
await page.evaluate(() => {
  window.reports = [];
  document.addEventListener('webagent-dialog', event => window.reports.push(JSON.parse(event.detail)));
});
await page.addScriptTag({content: dialogs});

const agent = await page.evaluate(() => [window.alert('Saved'), window.confirm('Delete?'), window.prompt('Name?')]);
assert.deepEqual(agent, [undefined, false, null], 'answered by dialogs.js: alert returns nothing, confirm and prompt cancelled');
assert.deepEqual(shown, [], 'no real dialog while the agent has the page');
assert.deepEqual(await page.evaluate(() => window.reports), [
  {type: 'alert', message: 'Saved'}, {type: 'confirm', message: 'Delete?'}, {type: 'prompt', message: 'Name?'}]);

await page.evaluate(() => document.documentElement.setAttribute('data-webagent-user', ''));
const person = await page.evaluate(() => window.confirm('Really?'));
assert.equal(person, true, "the person's own confirm is real and their answer counts");
assert.deepEqual(shown, ['confirm:Really?']);
assert.equal(await page.evaluate(() => window.reports.length), 3, "the person's dialog is not reported to the agent");

await browser.close();
console.log('ok - dialogs.js answers for the agent and leaves the person their dialogs');
