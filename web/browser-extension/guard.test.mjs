import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {COMMANDS, consentRefusal, describeTab, dialogAnswer, forbiddenHost, frameRefusal, newTabVerdict, pickTab, shownDialogs,
  siteAllowed, tabRefusal} from './guard.js';

const APP = ['dev.webagent.live'];
const rules = {sites: ['example.com'], blocked: APP, group: 7};
const tab = (url, extra = {}) => ({id: 3, groupId: 7, url, title: 'Page', ...extra});

// `first` comes before `second` in `source`, and both are there (indexOf gives -1 for a missing
// text, which would pass a bare comparison).
function before(source, first, second) {
  const a = source.indexOf(first), b = source.indexOf(second);
  assert.ok(a >= 0, 'missing: ' + first);
  assert.ok(b >= 0, 'missing: ' + second);
  assert.ok(a < b, `${first} should come before ${second}`);
}

test('a click queued for a tab that has navigated to the app host is refused', () => {
  const refusal = tabRefusal('click', tab('https://dev.webagent.live/app?tab=admin'), rules);
  assert.match(refusal, /own address/);
  // Listed by the server or not: the app host is blocked even with it on the site list.
  const listed = {...rules, sites: ['example.com', 'dev.webagent.live', 'webagent.live']};
  for (const action of ['read', 'click', 'type', 'press', 'scroll', 'navigate']) {
    assert.match(tabRefusal(action, tab('https://dev.webagent.live/app'), listed), /never acts there/, action);
  }
  // The same click on a listed site goes ahead, and a tab on the app may still be closed.
  assert.equal(tabRefusal('click', tab('https://www.example.com/a'), rules), null);
  assert.equal(tabRefusal('close', tab('https://dev.webagent.live/app'), rules), null);
});

test('a page leaving for the app host is judged by where it goes', () => {
  const leaving = tab('https://example.com/a', {pendingUrl: 'https://dev.webagent.live/app'});
  assert.match(tabRefusal('type', leaving, rules), /own address/);
});

test('every action is checked against the tab address, not only open and navigate', () => {
  for (const action of ['read', 'click', 'type', 'press', 'scroll']) {
    assert.match(tabRefusal(action, tab('https://other.test/'), rules), /not on this agent's site list/, action);
  }
  // Off the list but not forbidden: navigating back to a listed address is still possible.
  assert.equal(tabRefusal('navigate', tab('https://other.test/'), rules), null);
  assert.match(tabRefusal('read', tab('', {pendingUrl: ''}), rules), /no address yet/);
});

test('loopback, private, link-local, Tailscale hosts and IP literals are refused even when listed', () => {
  const hosts = ['localhost', 'app.localhost', '127.0.0.1', '10.1.2.3', '192.168.1.10', '172.16.0.5',
    '169.254.169.254', '100.87.9.65', '[::1]', 'nas.local', 'db.corp.internal', 'printer.lan',
    'router.home.arpa', 'ar-server.tail1234.ts.net'];
  for (const host of hosts) {
    assert.ok(forbiddenHost(host, APP), host);
    const listed = {...rules, sites: [host.replace(/[[\]]/g, '')]};
    assert.equal(siteAllowed(`http://${host}/`, listed.sites, APP), false, host);
    assert.match(tabRefusal('read', tab(`http://${host}/x`), listed), /never acts there/, host);
  }
  // The URL parser turns other spellings of an address into the dotted form first.
  assert.ok(forbiddenHost(new URL('http://0x7f.1/').hostname, APP));
  assert.ok(forbiddenHost(new URL('http://2130706433/').hostname, APP));
  assert.equal(forbiddenHost('crm.example.com', APP), null);
  assert.equal(siteAllowed('https://crm.example.com/x', ['example.com'], APP), true);
  assert.equal(siteAllowed('file:///etc/passwd', ['example.com'], APP), false);
});

test('the agent acts only on tabs in its own tab group', () => {
  assert.match(tabRefusal('click', tab('https://example.com/', {groupId: 9}), rules), /not one of the WebAgent tabs/);
  assert.match(tabRefusal('close', tab('https://example.com/', {groupId: -1}), rules), /not one of the WebAgent tabs/);
  // With no group recorded (state lost), nothing is the agent's.
  assert.match(tabRefusal('read', tab('https://example.com/'), {...rules, group: null}), /not one of the WebAgent tabs/);
});

test('only a fixed set of DevTools commands is sent, none reading cookies, storage or other targets', () => {
  for (const method of ['Network.getCookies', 'Network.getAllCookies', 'Storage.getCookies',
    'DOMStorage.getDOMStorageItems', 'IndexedDB.requestData', 'Target.attachToTarget',
    'Target.setAutoAttach', 'Target.createTarget', 'Browser.getVersion', 'Browser.setDownloadBehavior',
    'Network.enable', 'Fetch.enable', 'Page.captureScreenshot']) {
    assert.equal(COMMANDS.has(method), false, method);
  }
  assert.ok([...COMMANDS].every(m => /^(Page|Runtime|Accessibility|DOM|Input)\./.test(m)));
  // Every command the Chrome driver sends is on the list (and nothing calls the debugger
  // directly except through cdp()).
  const source = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  const used = [...source.matchAll(/cdp\([^,]+, '([A-Za-z]+\.[A-Za-z]+)'/g)].map(m => m[1]);
  assert.ok(used.length > 15);
  for (const method of used) assert.ok(COMMANDS.has(method), method);
  assert.equal((source.match(/chrome\.debugger\.sendCommand/g) || []).length, 1);
});

test('tabs the agent may not act on show only their host', () => {
  assert.deepEqual(describeTab(tab('https://dev.webagent.live/app'), rules),
    {tab: 3, host: 'dev.webagent.live', not_allowed: true});
  assert.deepEqual(describeTab(tab('https://example.com/a'), rules),
    {tab: 3, url: 'https://example.com/a', title: 'Page'});
});

test('the overlay runs in its own script world, out of the page scripts reach', () => {
  const source = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  assert.match(source, /'Runtime\.addBinding', \{name: '__webagentUser', executionContextName: WORLD\}/);
  assert.match(source, /'Page\.addScriptToEvaluateOnNewDocument', \{source: overlaySource, worldName: WORLD\}/);
  assert.doesNotMatch(source, /expression: `window\.__webagentOverlay/);
});

test('a member of a shared agent acts only on sites they agreed to', () => {
  const member = {...rules, sites: ['example.com', 'crm.test'], consent: ['example.com']};
  // Agreed: example.com and its subdomains; not agreed: crm.test, refused for every page action.
  assert.equal(tabRefusal('click', tab('https://www.example.com/a'), member), null);
  for (const action of ['read', 'click', 'type', 'press', 'scroll']) {
    assert.match(tabRefusal(action, tab('https://crm.test/x'), member), /not agreed/, action);
  }
  assert.match(consentRefusal('https://crm.test/', member.sites, member.consent), /crm\.test.*Linked browsers/);
  assert.equal(consentRefusal('https://app.example.com/', member.sites, member.consent), null);
  // Nothing agreed yet refuses everything; owners and operators get no consent list at all.
  assert.match(tabRefusal('read', tab('https://www.example.com/'), {...member, consent: []}), /not agreed/);
  assert.equal(consentRefusal('https://crm.test/', member.sites, null), null);
  assert.equal(tabRefusal('read', tab('https://crm.test/'), {...rules, sites: ['crm.test']}), null);
  // Closing stays possible, and navigating away is judged by its target in act().
  assert.equal(tabRefusal('close', tab('https://crm.test/x'), member), null);
  assert.equal(tabRefusal('navigate', tab('https://crm.test/x'), member), null);
  const source = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(source, /consentRefusal\(args\.url, rules\.sites, rules\.consent\)/);
  assert.match(source, /consent: call\.consent \?\? null/);
});

test('a click into a frame from another site is refused, the page and its own frames are not', () => {
  const sites = ['site-a.test', 'example.com'];
  const page = 'https://www.site-a.test/form';
  assert.match(frameRefusal('https://ads.other.test/frame', page, sites), /frame from ads\.other\.test/);
  // A listed site in a frame of another listed site is still another site.
  assert.match(frameRefusal('https://example.com/embed', page, sites), /another site/);
  assert.match(frameRefusal('blob:https://other.test/1f0e', page, sites), /other\.test/);
  for (const same of [page, 'https://www.site-a.test/other', 'https://cdn.site-a.test/widget',
    'about:blank', 'about:srcdoc', 'data:text/html,hi', 'blob:https://www.site-a.test/1f0e']) {
    assert.equal(frameRefusal(same, page, sites), null, same);
  }
  const source = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(source, /frameRefusal\(await driver\.frameAt\(tab\.id, args\.ref, target\), here\.url, rules\.sites\)/);
  // The check runs before any input reaches the page, whichever driver clicks.
  before(source, 'driver.frameAt(', 'driver.click(');
});

test('the extension names its version and asks before linking to another account', () => {
  const source = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  for (const browser of ['chrome', 'firefox']) {
    const manifest = JSON.parse(readFileSync(new URL(`./manifest.${browser}.json`, import.meta.url), 'utf8'));
    assert.equal(manifest.version, '0.11.1', browser);
  }
  assert.match(source, /'x-webagent-extension': VERSION/);
  assert.match(source, /response\.status === 426/);
  // Preview first; only a different account (or app) than the last asks; the same one stays silent.
  before(source, 'preview: true', "api(previous, '/unlink')");
  assert.match(source, /last\.user_id !== target\.user_id \|\| last\.origin !== origin/);
  assert.match(source, /await confirmLink\(/);
  // Only the extension's own confirmation page can answer.
  assert.match(source, /fromConfirm = page === chrome\.runtime\.getURL\('confirm\.html'\)/);
  const builds = readFileSync(new URL('./builds.js', import.meta.url), 'utf8');
  for (const file of ['confirm.html', 'confirm.js']) assert.ok(builds.includes(`'${file}'`), file);
});

test('own agents and another owner\'s agents never share a tab', () => {
  const tabs = [{id: 1}, {id: 2}, {id: 3}];
  // Tab 3 was opened by another owner's agent: never picked by default or by number.
  assert.equal(pickTab(tabs, null, 3, [3]).id, 2);
  assert.equal(pickTab(tabs, 3, 1, [3]), null);
  assert.equal(pickTab(tabs, null, 1, [3]).id, 1);
  // With no tab of its own, nothing: the agent opens one.
  assert.equal(pickTab([{id: 3}], null, 3, [3]), null);
  // The confined call names its own tab (the server fills it in).
  assert.equal(pickTab(tabs, 3, 1, []).id, 3);
  assert.equal(pickTab(tabs, 9, 1, []), null);
});

test('a tab a page opens is adopted only on an allowed, agreed site; a popup waits for its address', () => {
  const r = {sites: ['example.com'], blocked: APP};
  assert.equal(newTabVerdict('', r), 'wait');
  assert.equal(newTabVerdict('about:blank', r), 'wait');
  assert.equal(newTabVerdict('https://shop.example.com/pay', r), 'adopt');
  // A sign-in or payment window on another site stays the person's.
  assert.equal(newTabVerdict('https://accounts.other.test/login', r), 'leave');
  assert.equal(newTabVerdict('https://dev.webagent.live/app', {...r, sites: ['webagent.live']}), 'leave');
  assert.equal(newTabVerdict('http://192.168.1.1/', r), 'leave');
  assert.equal(newTabVerdict('chrome://settings', r), 'leave');
  assert.equal(newTabVerdict('https://example.com/', {...r, consent: []}), 'leave');
  assert.equal(newTabVerdict('https://example.com/', {...r, consent: ['example.com']}), 'adopt');
});

test('alerts are closed, confirm and prompt cancelled, and leaving a page refused; text kept short', () => {
  assert.deepEqual(dialogAnswer('alert', 'Saved', 'https://shop.example.com/x'),
    {accept: true, record: {type: 'alert', text: 'Saved', answered: 'closed', host: 'shop.example.com'}});
  assert.equal(dialogAnswer('confirm', 'Delete?').accept, false);
  assert.equal(dialogAnswer('confirm', 'Delete?').record.answered, 'cancelled');
  assert.equal(dialogAnswer('prompt', 'Name?').accept, false);
  const leave = dialogAnswer('beforeunload', '');
  assert.equal(leave.accept, false);
  assert.equal(leave.record.answered, 'stayed on the page');
  assert.match(leave.record.note, /open the address in a new tab/);
  assert.equal(dialogAnswer('alert', 'x'.repeat(1000)).record.text.length, 300);
  assert.ok(COMMANDS.has('Page.handleJavaScriptDialog'));
  // Dialogs are answered only in attached (agent) tabs and never during a take-over.
  const source = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  assert.match(source, /if \(!attached\.has\(source\.tabId\) \|\| await paused\(\)\) return;/);
  const shim = readFileSync(new URL('./dialogs.js', import.meta.url), 'utf8');
  assert.match(shim, /if \(person\(\)\) return real\[type\]/);
  const builds = readFileSync(new URL('./builds.js', import.meta.url), 'utf8');
  assert.match(builds, /'dialogs\.js'/);
});

test('only a tab opened from the agent tab during its own action, outside a take-over, is a candidate', () => {
  const source = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(source, /if \(!acting \|\| tab\.openerTabId !== acting\.tab\) return;/);
  // Recorded before any wait, dropped when the person has taken over; a take-over drops them all,
  // adoption checks again, and every action clears `acting` however it ends.
  before(source, 'candidates.set(tab.id', "session.get('paused').then");
  assert.match(source, /if \(paused\) dropCandidates\(\);/);
  assert.match(source.slice(source.indexOf('async function decideNewTab')), /if \(await session\.get\('paused'\)\) return null;/);
  assert.match(source, /try \{\n    return await actIn\(args, rules\);\n  \} finally \{\n    acting = null;/);
  // Only this action's candidates are waited for; late news goes only to the same chat.
  assert.match(source, /c\.action === acting\?\.id/);
  assert.match(source, /rules\.chat \? lateNews\.filter\(n => n\.chat === rules\.chat\)/);
  // A tab left to the person is never closed.
  const decide = source.slice(source.indexOf('async function decideNewTab'), source.indexOf('async function adoptTab'));
  assert.doesNotMatch(decide, /tabs\.remove/);
});

test('dialog text is shown only from a site this call may use', () => {
  const r = {sites: ['example.com'], blocked: APP};
  const records = [dialogAnswer('alert', 'Hello', 'https://example.com/a').record,
    dialogAnswer('confirm', 'Pay?', 'https://pay.other.test/').record,
    dialogAnswer('alert', 'Admin', 'https://dev.webagent.live/app').record];
  assert.deepEqual(shownDialogs(records, r), [
    {type: 'alert', text: 'Hello', answered: 'closed'},
    {type: 'confirm', answered: 'cancelled'},
    {type: 'alert', answered: 'closed'}]);
  assert.deepEqual(shownDialogs(records.slice(0, 1), {...r, consent: []}), [{type: 'alert', answered: 'closed'}]);
});

test('Firefox collects dialogs and popups without injecting scripts', () => {
  const source = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  const collect = source.slice(source.indexOf('async function collect'), source.indexOf('async function settle'));
  assert.doesNotMatch(collect, /files:/);
  // dialogs.js (the page's own world) only where the core allows it; injecting at all only where
  // the overlay may be.
  assert.match(source, /if \(await pageWorldAllowed\(tabId\)\) \{\n    await chrome\.scripting\.executeScript\(\{injectImmediately: true, target: \{tabId\}, files: \['dialogs\.js'\]/);
  before(source, 'if (!await mayRun(tabId))', 'await injectAll(tabId);\n        continue;');
  assert.match(source, /takePopups: async tabId => await collect\(tabId, 'takePopups'\)/);
  assert.match(source, /await collect\(tabId, 'takeDialogs'\)/);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /if \(driver\.name === 'Firefox' && !await showsOverlay\(tabId\)\) return \[\];/);
  assert.match(core, /acting && await showsOverlay\(acting\.tab\) \? await driver\.takePopups/);
});

test('the acted-on tab is shown before aiming, in Chrome only, never inside startWatch', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const watch = core.slice(core.indexOf('async function startWatch'), core.indexOf('async function startWatch') + 400);
  assert.doesNotMatch(watch, /tabs\.update/);
  assert.match(core, /if \(driver\.name !== 'Chrome' \|\| tab\.active\) return;/);
  before(core, "if (['click', 'type', 'press', 'hover', 'wheel'].includes(action)) await showTab(tab);", "await pointAt(tab.id, args.ref, 'Clicking '");
});

test('a page loading during the take-over is marked before dialogs.js goes in', () => {
  const source = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  const inject = source.slice(source.indexOf('const injectAll'), source.indexOf('const attached'));
  assert.ok(inject.includes('await isPaused()'));
  before(inject, "overlay('user', [true])", "files: ['dialogs.js']");
  assert.match(source, /init\(\{showsOverlay, pageWorld, paused\}\)/);
});

test('afterAction keeps the dialogs of both page reads', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /const dialogs = \[\.\.\.result\.dialogs \|\| \[\], \.\.\.again\.dialogs \|\| \[\]\];/);
});

test('reads and opens wait for loading and say when it did not finish', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const read = core.slice(core.indexOf("if (action === 'read')"), core.indexOf("if (action === 'read')") + 1200);
  before(read, 'await driver.settle(tab.id)', 'await read(tab.id');
  assert.match(read, /if \(loaded !== true && !text\.text\.trim\(\)\)/);
  assert.match(core, /return loading\(await page\(tab\.id, rules\), loaded\);/);
  for (const name of ['driver-cdp.js', 'driver-dom.js']) {
    const source = readFileSync(new URL('./' + name, import.meta.url), 'utf8');
    assert.match(source, /return settleLoad\(\{tab: tabId,\n    status: async \(\) => \(await chrome\.tabs\.get\(tabId\)\)\.status,/, name + ' waits for the tab itself');
  }
  // Each wait is followed by the take-over check, so nothing from a taken tab is returned (open,
  // navigate, read, the start of every action, after the tab is brought to the front, before each
  // input (still), and each round of wait_for).
  assert.equal(core.split('await refuseIfTaken();').length - 1, 7);
  // A take-over ends the wait itself at once (0.11.0), in both drivers.
  for (const name of ['driver-cdp.js', 'driver-dom.js']) {
    const source = readFileSync(new URL('./' + name, import.meta.url), 'utf8');
    assert.match(source, /stopped: \(\) => isPaused\(\),/, name + ' stops waiting on a take-over');
    assert.match(source, /async function loadError\(tabId\)/, name + ' tells a failed load');
  }
  // Both reads end a dialog with the line wait_for looks for (settle.js MODAL_LINE).
  for (const name of ['driver-cdp.js', 'page.js']) {
    const source = readFileSync(new URL('./' + name, import.meta.url), 'utf8');
    assert.match(source, /MODAL_NOTE = '\(The rest of the page is hidden behind this dialog/, name);
  }
  // Every input checks for a take-over first; hover and wheel bring the tab to the front.
  assert.match(core, /const still = async \(\) => \{ await refuseIfTaken\(\); return guard\(tab\.id, action, rules\); \};/);
  assert.match(core, /\['click', 'type', 'press', 'hover', 'wheel'\]\.includes\(action\)\) await showTab\(tab\);\n.*\n  await refuseIfTaken\(\);/);
  // Firefox asks before every offer while a page loads.
  const ffLoop = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  assert.match(ffLoop, /if \(!attached\.has\(tabId\) \|\| !await showsOverlay\(tabId\)\) break;\n          await injectAll\(tabId\)/);
  // A page that did not load is refused before the tab is checked or read, except to leave it.
  before(core, "if (action !== 'navigate' && action !== 'close') await refuseIfFailed(current.id, rules);", 'const tab = await guard(current.id, action, rules);');
  assert.match(core, /const from = samePage \? undefined : await driver\.documentId\(tab\.id\)/);
  const dom = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  assert.doesNotMatch(dom, /executeScript\(\{target/, 'every Firefox script runs at once');
});

test('both reads list unmarked clickables and limit a read to an open modal (probe.js)', () => {
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  const page = readFileSync(new URL('./page.js', import.meta.url), 'utf8');
  assert.match(cdp, /clickable "\$\{label\}"/); assert.match(page, /clickable "\$\{label\}"/);
  assert.match(cdp, /p\.clickables\(\)/); assert.match(page, /__webagentProbe\.clickables\(\)/);
  assert.match(cdp, /MODAL_NOTE/); assert.match(page, /MODAL_NOTE/);
  // No new debugger command: the elements are fetched with Runtime.evaluate (guard.js COMMANDS).
  assert.doesNotMatch(cdp, /Runtime\.getProperties/);
  assert.match(cdp, /delete window\.__webagentMarked/);
});
