import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {selectorRefusal, SCREEN_PRESETS, emulationLabel, emulationOf, nextEmulation, samplePixels, testRefusal, ACTIONS, BLOCKED_MARK, COMMANDS, NO_EFFECT_COMMANDS, effectTracker, addWindow, agentWindow, pinchWay, blockedSite, blockedSites, consentRefusal, exclusive, frameInputIsPerson, pinchPath, pinchReach, reloadForUpdate, describeTab, dialogAnswer, forbiddenHost, frameRefusal, newTabVerdict, pickTab, goneText, GONE, refusalKind, shownDialogs,
  overlayGate, siteAllowed, tabRefusal} from './guard.js';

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
    'Network.enable', 'Fetch.enable']) {
    assert.equal(COMMANDS.has(method), false, method);
  }
  assert.ok([...COMMANDS].every(m => /^(Page|Runtime|Accessibility|DOM|Input)\./.test(m)
    || ['Emulation.setDeviceMetricsOverride', 'Emulation.clearDeviceMetricsOverride', 'Emulation.setTouchEmulationEnabled', 'Emulation.setEmulatedMedia'].includes(m)), [...COMMANDS].join());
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
  assert.match(source, /'Page\.addScriptToEvaluateOnNewDocument', \{source: gated\.get\(tabId\), worldName: WORLD\}/);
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

test('any site is open but the blocked, private and app ones, and agreed to by name (0.16.0)', () => {
  const any = ['*', 'example.com'];
  const blocked = [...APP, ...blockedSites(['bad.test'])];
  assert.equal(siteAllowed('https://other.test/a', any, blocked), true);
  for (const url of ['https://www.bad.test/', 'https://dev.webagent.live/', 'http://10.0.0.1/', 'http://nas.local/', 'file:///etc/passwd']) {
    assert.equal(siteAllowed(url, any, blocked), false, url);
  }
  assert.equal(consentRefusal('https://a.other.test/', any, null), null);
  assert.match(consentRefusal('https://a.other.test/', any, []), /a\.other\.test/);
  assert.match(consentRefusal('https://a.other.test/', any, ['*']), /a\.other\.test/);
  assert.equal(consentRefusal('https://a.other.test/', any, ['other.test']), null);
  // An agreement counts only while its site is open to the agent.
  assert.match(consentRefusal('https://a.other.test/', ['example.com'], ['other.test']), /a\.other\.test/);
  // Another site's frame stays another site.
  assert.match(frameRefusal('https://ads.test/f', 'https://other.test/', any), /another site/);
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
  assert.match(source, /frameRefusal\(await driver\.frameAt\(tab\.id, args\.ref, target\), here\.url, rules\.sites, 'click', rules\.blocked\)/);
  // The check runs before any input reaches the page, whichever driver clicks.
  before(source, 'driver.frameAt(', 'driver.click(');
});

test('the extension names its version and asks before linking to another account', () => {
  const source = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  for (const browser of ['chrome', 'firefox']) {
    const manifest = JSON.parse(readFileSync(new URL(`./manifest.${browser}.json`, import.meta.url), 'utf8'));
    assert.equal(manifest.version, '0.23.0', browser);
    // The version the server is told is this code's own, equal to both manifests (0.17.0).
    assert.equal(source.match(/const VERSION = '([^']+)';/)[1], manifest.version, browser);
  }
  assert.doesNotMatch(source, /VERSION = chrome\.runtime\.getManifest/);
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
  // Paused before the page settings are put back (0.18.0): no input goes out during the undo.
  assert.match(source, /await session\.set\('paused', paused\);\n[^\n]*\n  if \(paused\) await markAll\('the person took over'\);/);
  // The undo runs behind the answer to the person, never awaited (0.18.1).
  assert.match(source, /markAll\('the person took over'\);\n(?:[^\n]*\n){2}  if \(paused\) undoAll\('the person took over'\)\.catch\(\(\) => \{\}\);\n(?:[^\n]*\n){2}  await Promise\.race\(\[sleep\(REPAINT_WAIT_MS\)/);
  assert.match(source.slice(source.indexOf('async function decideNewTab')), /if \(await session\.get\('paused'\)\) return null;/);
  assert.match(source, /try \{\n    const output = await actIn\(args, rules\);[\s\S]{0,900}?\n  \} finally \{\n    acting = null;/);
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
  before(core, "if (['click', 'type', 'press', 'hover', 'wheel', 'scroll', 'screenshot', 'touch', 'pinch'].includes(action)) await showTab(tab);", "await pointAt(tab.id, args.ref, 'Clicking '");
});

test('a page loading during the take-over is marked before dialogs.js goes in', () => {
  const source = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  const inject = source.slice(source.indexOf('const injectAll'), source.indexOf('const attached'));
  assert.ok(inject.includes('await isPaused()'));
  before(inject, "overlay('user', [true])", "files: ['dialogs.js']");
  assert.match(source, /init\(\{showsOverlay, pageWorld, paused, markEffect\}\)/);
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
  assert.match(core, /\['click', 'type', 'press', 'hover', 'wheel', 'scroll', 'screenshot', 'touch', 'pinch'\]\.includes\(action\)\) await showTab\(tab\);\n.*\n  await refuseIfTaken\(\);/);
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

test('the Chrome overlay script stops on the hosts it never shows on', () => {
  const runs = (href, top = true) => {
    const where = new URL(href);
    let ran = false;
    const frame = {addEventListener: () => {}};
    const win = top ? frame : Object.assign(frame, {top: {}});
    if (top) frame.top = frame;
    new Function('location', 'window', 'mark', `${overlayGate(APP)}{ mark(); }`)(where, win, () => { ran = true; });
    return ran;
  };
  assert.equal(runs('https://example.com/a'), true);
  // Never the bar in a child frame (0.13.0): there the agent's real click would read as the person's.
  assert.equal(runs('https://example.com/a', false), false);
  assert.equal(runs('https://dev.webagent.live/app'), false);
  assert.equal(runs('https://api.dev.webagent.live/'), false);
  assert.equal(runs('http://127.0.0.1:8080/'), false);
  assert.equal(runs('http://[::1]/'), false);
  assert.equal(runs('http://printer.local/'), false);
  assert.equal(runs('http://box.ts.net/'), false);
  assert.equal(runs('file:///etc/hosts'), false);
  assert.equal(runs('about:blank'), false);
  // Same verdict as forbiddenHost for web pages.
  for (const host of ['example.com', 'dev.webagent.live', '10.0.0.1', 'a.lan']) {
    assert.equal(runs(`https://${host}/`), forbiddenHost(host, APP) === null, host);
  }
});

test('the Chrome driver registers only the gated overlay script', () => {
  const source = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  assert.ok(source.includes('overlayGate(blocked)'));
  assert.equal((source.match(/source: overlaySource/g) || []).length, 0);
  assert.equal((source.match(/inWorld\(tabId, overlaySource/g) || []).length, 0);
  assert.equal((source.match(/\$\{overlaySource\}\\nwindow/g) || []).length, 0);
});

test('Page.captureScreenshot is allowed, with its reason, and used only between two cover checks', () => {
  assert.ok(COMMANDS.has('Page.captureScreenshot'));
  const guard = readFileSync(new URL('./guard.js', import.meta.url), 'utf8');
  before(guard, 'the visible part of the agent\'s own tab only', "'Page.captureScreenshot'");
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  assert.equal(cdp.split("'Page.captureScreenshot'").length - 1, 1);
  const shot = cdp.slice(cdp.indexOf('async function shot'), cdp.indexOf('// The overlay script returns at once'));
  before(shot, 'await closedRefusal(tabId)', '.mask(${rules})');
  before(shot, '.mask(${rules})', '.painted()');
  before(shot, '.painted()', 'wrong = await check()');
  before(shot, 'wrong = await check()', "'Page.captureScreenshot'");
  assert.match(shot, /wrong = await check\(\) \|\| await closedRefusal\(tabId\);/);
  assert.match(shot, /limited\(cdp\(tabId, 'Page\.captureScreenshot'/);
  // The whole-tree read has a time limit too, and no element is skipped by its name: a page may
  // call its own element webagent-overlay.
  assert.match(cdp, /limited\(cdp\(tabId, 'DOM\.getDocument', \{depth: -1, pierce: true\}\)/);
  const closed = cdp.slice(cdp.indexOf('async function closedRefusal'), cdp.indexOf('async function closedRefusal') + 2000);
  assert.doesNotMatch(closed, /WEBAGENT-OVERLAY|webagent-overlay/i);
  // Fail closed: only true passes, in both drivers.
  assert.match(shot, /return holds === true \? null :/);
  assert.match(cdp, /returnByValue: true, awaitPromise\}/);
  assert.ok(shot.lastIndexOf('await check()') > shot.indexOf("'Page.captureScreenshot'"), 'checked again after the capture');
  before(shot, '} finally {', '.unmask()');
  // Firefox names the tab itself; captureVisibleTab would take whatever tab the window shows.
  const dom = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  assert.match(dom, /tabs\.captureTab\(tabId, /);
  assert.doesNotMatch(dom, /captureVisibleTab\(/);
  const fire = dom.slice(dom.indexOf('async function shot'), dom.indexOf('export const driver'));
  before(fire, 'await check()', 'captureTab');
  assert.ok(fire.lastIndexOf('await check()') > fire.indexOf('captureTab'), 'checked again after the capture');
  before(fire, '} finally {', "cover('unmask')");
  assert.match(fire, /return holds === true \? null :/);
  before(fire, "cover('painted')", 'captureTab');
  assert.match(fire, /setTimeout\(\(\) => done\(null\), SHOT_WAIT_MS\)/);
  assert.match(dom, /func: async \(name, list\) => window\.__webagentPage \? \{value: await window\.__webagentPage\[name\]/);
});

test('a screenshot is refused like a read off the list, and the result is checked again after the capture', () => {
  assert.match(tabRefusal('screenshot', tab('https://other.test/'), rules), /not on this agent's site list/);
  assert.match(tabRefusal('screenshot', tab('https://dev.webagent.live/app'), rules), /never acts there/);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const shot = core.slice(core.indexOf("if (action === 'screenshot')"), core.indexOf("if (action === 'screenshot')") + 1200);
  before(shot, 'const before = await still();', 'driver.shot(');
  before(shot, 'driver.shot(', 'const after = await still();');
  before(shot, 'const after = await still();', 'fitImage(');
  assert.match(core, /const SHOT_MAX = 180000;/);
});

// A store as chrome.storage.local is used (get/set by key), in memory.
const memory = () => { const data = new Map(); return {get: async k => data.get(k), set: async (k, v) => { data.set(k, v); }}; };

test('files replaced on disk without a reload: the background reloads once per manifest version, never in a loop', async () => {
  const store = memory();
  let reloads = 0;
  const reload = () => { reloads += 1; };
  // Same version: never.
  assert.equal(await reloadForUpdate('0.13.0', '0.13.0', store, reload), false);
  assert.equal(reloads, 0);
  // The manifest on disk is newer than this code: once ...
  assert.equal(await reloadForUpdate('0.13.0', '0.14.0', store, reload), true);
  assert.equal(reloads, 1);
  // ... and a second start with the same difference does not reload again.
  assert.equal(await reloadForUpdate('0.13.0', '0.14.0', store, reload), false);
  assert.equal(reloads, 1);
  // A later version on disk gets its own one reload.
  assert.equal(await reloadForUpdate('0.13.0', '0.15.0', store, reload), true);
  assert.equal(reloads, 2);
  // Matching again never reloads.
  assert.equal(await reloadForUpdate('0.15.0', '0.15.0', store, reload), false);
  assert.equal(reloads, 2);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  // Never while the person has taken over (a reload empties session storage and would hand control
  // back): nothing is written, so a later start still reloads once.
  const held = memory();
  let heldReloads = 0;
  assert.equal(await reloadForUpdate('0.13.0', '0.14.0', held, () => { heldReloads += 1; }, async () => true), false);
  assert.equal(await held.get('reloaded_for'), undefined);
  assert.equal(await reloadForUpdate('0.13.0', '0.14.0', held, () => { heldReloads += 1; }, async () => false), true);
  assert.equal(heldReloads, 1);
  // Checked at start with the take-over flag, and polling for work waits for it.
  before(core, 'updating = reloadForUpdate(VERSION, chrome.runtime.getManifest().version', 'poll();');
  assert.match(core, /async \(\) => await session\.get\('paused'\) === true\)\.catch/);
  assert.match(core, /const poll = exclusive\(async \(\) => \{\n  if \(await updating\) return;/);
});

test('one polling loop at a time, also for calls in the same moment and while the start reloads', async () => {
  let release, loops = 0;
  const updating = new Promise(r => { release = r; });
  // As core.js poll: wait for the reload check, then loop until told to stop.
  let stop;
  const stopped = new Promise(r => { stop = r; });
  const poll = exclusive(async () => {
    if (await updating) return;
    loops += 1;
    await stopped;
  });
  // Several start events while the reload check is still pending.
  const first = [poll(), poll(), poll()];
  assert.equal(poll.running(), true);
  release(false);
  await new Promise(r => setTimeout(r, 10));
  // And again after it settled, while the one loop runs.
  const later = [poll(), poll()];
  await Promise.all(later);
  assert.equal(loops, 1);
  stop();
  await Promise.all(first);
  assert.equal(poll.running(), false);
  // A run that ends (a reload is due, or the loop stopped) lets the next call start one again.
  await Promise.race([poll(), new Promise(r => setTimeout(r, 10))]);
  assert.equal(loops, 2);
});

test('an unknown action, a pinch the browser cannot do and bad touch/pinch arguments are refused before anything in a tab', () => {
  for (const action of ['tabs', 'open', 'navigate', 'close', 'read', 'screenshot', 'click', 'type', 'press', 'wait_for',
    'hover', 'wheel', 'scroll', 'touch', 'pinch']) assert.ok(ACTIONS.has(action), action);
  assert.equal(ACTIONS.has('script'), false);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const start = core.slice(core.indexOf('async function actIn('));
  for (const check of ['!ACTIONS.has(action)', "action === 'pinch' && !driver.pinch", "action === 'touch' && args.ref == null",
    "action === 'pinch' && !(Number(args.scale) >= 0.25"]) {
    before(start, check, 'await refuseIfTaken();');
    before(start, check, 'currentTab(');
  }
  // Every action the core handles is on the list, and the list holds nothing else.
  const handled = new Set([...core.matchAll(/action === '([a-z_]+)'/g)].map(m => m[1]));
  for (const action of handled) assert.ok(ACTIONS.has(action), action);
  // The Firefox driver has no pinch (Firefox gives extensions no two-finger gestures); Chrome has both.
  assert.match(readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8'), /pinch: null,/);
});

test('touch and pinch (0.13.0): three new commands, each for its stated use', () => {
  for (const method of ['Input.dispatchTouchEvent', 'Input.synthesizePinchGesture', 'DOM.getFrameOwner']) assert.ok(COMMANDS.has(method), method);
  // No touch emulation (it would stay on in the tab): nothing from the Emulation domain.
  // No Emulation command but browser_test's four page settings (0.18.0).
  assert.deepEqual([...COMMANDS].filter(m => m.startsWith('Emulation.')).sort(), ['Emulation.clearDeviceMetricsOverride', 'Emulation.setDeviceMetricsOverride', 'Emulation.setEmulatedMedia', 'Emulation.setTouchEmulationEnabled']);
  const source = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  // A touch left down by a failed end is cancelled.
  before(source, "type: 'touchEnd'", "type: 'touchCancel'");
  assert.match(source, /gestureSourceType: 'touch'/);
  // The frame owner is asked only while aiming into a child frame.
  assert.equal((source.match(/'DOM\.getFrameOwner'/g) || []).length, 1);
  before(source, 'async function pointInFrame(', "'DOM.getFrameOwner'");
  // Touch and pinch are aimed and checked as a click is, and come to the front first.
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /\['hover', 'wheel', 'touch', 'pinch'\]\.includes\(action\)/);
  assert.match(core, /'screenshot', 'touch', 'pinch'\]\.includes\(action\)\) await showTab/);
  assert.equal(frameRefusal('https://other.test/f', 'https://example.com/', ['example.com'], 'touch').startsWith('The tap would land'), true);
  assert.equal(frameRefusal('https://other.test/f', 'https://example.com/', ['example.com'], 'pinch').startsWith('The pinch would land'), true);
});

test('a pinch is checked along its fingers\' whole path, which reaches past what Chrome was measured to use', () => {
  // Chrome 159, either finger from the anchor: 265 px at 0.25, 140 at 0.5, 155 at 2, 310 at 4.
  for (const [scale, measured] of [[0.25, 265], [0.5, 140], [2, 155], [4, 310]]) assert.ok(pinchReach(scale) >= measured, String(scale));
  const path = pinchPath({x: 100, y: 500}, 2);
  assert.deepEqual(path[0], {x: 100, y: 500 - pinchReach(2)});
  assert.deepEqual(path.at(-1), {x: 100, y: 500 + pinchReach(2)});
  assert.ok(path.every((p, i) => i === 0 || p.y - path[i - 1].y <= 40));
  assert.ok(path.some(p => p.y === 500 - pinchReach(2) + 40 * Math.floor(pinchReach(2) / 40)));
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  // Checked before anything reaches the page, at every point of the path.
  before(core, 'await refusePinchPath(tab, target, Number(args.scale), rules);', 'await driver.pinch(');
  const check = core.slice(core.indexOf('async function refusePinchPath('), core.indexOf('async function pointAt('));
  assert.match(check, /for \(const point of pinchPath\(at, scale\)\)/);
  assert.match(check, /frameRefusal\(await driver\.frameAt\(tab\.id, null, point, 'pinch', pinchWay\(at, scale\)\)/);
  assert.match(check, /outside the control/);
  assert.match(check, /past the edge of the window/);
});

test('a child frame only watches for the person\'s input and reports it with its time', () => {
  const watch = (href, top) => {
    const listeners = {}, sent = [];
    // Each type's listeners in order; the input guard's (B4, 0.17.0) come first, in every frame.
    const win = {addEventListener: (type, fn, capture) => { (listeners[type] ??= []).push({fn, capture}); },
      __webagentUser: payload => sent.push(payload)};
    win.top = top ? win : {};
    new Function('location', 'window', 'mark', `${overlayGate(APP)}{ mark(); }`)(new URL(href), win, () => sent.push('bar'));
    return {listeners, sent, win};
  };
  const GUARDED = ['beforeinput', 'change', 'click', 'input', 'keydown', 'keypress', 'keyup', 'mousedown', 'mouseup',
    'pointerdown', 'pointerup', 'submit', 'touchend', 'touchstart'];
  const frame = watch('https://shop.example/pay', false);
  assert.deepEqual(Object.keys(frame.listeners).sort(), [...GUARDED, 'wheel'].sort());
  assert.ok(Object.values(frame.listeners).flat().every(l => l.capture === true));
  // The frame watch: one more listener for pointerdown, keydown and wheel, after the guard's.
  const own = type => frame.listeners[type].at(-1).fn;
  assert.deepEqual(Object.entries(frame.listeners).filter(([, list]) => list.length === 2)
    .map(([type]) => type).sort(), ['keydown', 'pointerdown']);
  own('pointerdown')({isTrusted: false, timeStamp: performance.now()});
  assert.deepEqual(frame.sent, []);
  const now = Date.now();
  // Stamped 1.5 s before it is handled (a busy page): the report says when it happened.
  own('keydown')({isTrusted: true, timeStamp: performance.now() - 1500});
  assert.equal(frame.sent.length, 1);
  assert.match(frame.sent[0], /^frame-input:\d+$/);
  const at = Number(frame.sent[0].split(':')[1]);
  assert.ok(at >= now - 1510 && at <= now - 1490, String(at - now));
  // The app's own pages and private hosts get no watch either.
  assert.deepEqual(Object.keys(watch('https://dev.webagent.live/app', false).listeners), []);
  assert.deepEqual(Object.keys(watch('http://127.0.0.1/', false).listeners), []);
  // The top page gets the bar (and the guard), not the frame watch.
  const top = watch('https://shop.example/', true);
  assert.deepEqual(top.sent, ['bar']);
  assert.deepEqual(Object.keys(top.listeners).sort(), GUARDED);
  assert.ok(Object.values(top.listeners).every(list => list.length === 1));
});

test('a frame report inside the input the agent announced is the agent\'s; any other is the person\'s', () => {
  const windows = [[1_000_000, 1_000_800], [1_001_500, 1_002_300]];
  assert.equal(frameInputIsPerson('frame-input:1000400', windows), false);
  assert.equal(frameInputIsPerson('frame-input:1001600', windows), false);
  // Between the two announcements: the person's, though a later window ends after it (0.14.0).
  assert.equal(frameInputIsPerson('frame-input:1001000', windows), true);
  assert.equal(frameInputIsPerson('frame-input:999000', windows), true);
  assert.equal(frameInputIsPerson('frame-input:1002400', windows), true);
  assert.equal(frameInputIsPerson('frame-input:5', undefined), true);
  assert.equal(frameInputIsPerson('frame-input:x', windows), false);
  assert.equal(frameInputIsPerson('took-over', windows), false);
  assert.equal(agentWindow(1_000_000 - 3, windows), true, 'a few ms of rounding');
  const kept = addWindow([[1, 2], [5000, 9000]], 20000, 20800, 15000);
  assert.deepEqual(kept, [[5000, 9000], [20000, 20800]]);
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  // Every 'expect' is remembered, frame reports go through the check, and every real input is
  // announced again right before it is sent.
  // The window starts once the page has run the announcement (it may wait on a busy page).
  const expect = cdp.slice(cdp.indexOf("if (method === 'expect') {"));
  // The window starts once the page has run the announcement, not before the wait (0.14.0 review).
  before(expect, 'try { await inWorld(', 'finally { const from = Date.now(); announced.set(tabId, addWindow(announced.get(tabId), from, from + (args[0] ?? 800))); }');
  assert.doesNotMatch(expect, /const from = Date\.now\(\);\s*try/);
  assert.match(cdp, /frameInputIsPerson\(params\.payload, announced\.get\(source\.tabId\)\)\) userSignal\(source\.tabId, 'took-over'\)/);
  for (const input of ["'Input.dispatchMouseEvent', {type: 'mousePressed'",
    "'Input.dispatchTouchEvent', {type: 'touchStart'", "'Input.synthesizePinchGesture'", "'Input.insertText'",
    "'Input.dispatchKeyEvent', {type: text ? 'keyDown'", "{type: 'mouseWheel', x, y,", "{type: 'mouseWheel', x: width / 2"]) {
    const at = cdp.indexOf(input);
    assert.ok(at > 0, input);
    assert.match(cdp.slice(Math.max(0, at - 160), at), /await announce\(tabId\);/, input);
  }
});

test('a pinch checks for a take-over again after its path check, before any input', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const from = core.indexOf("if (action === 'pinch') {");
  const order = ['await refusePinchPath(', 'await still();', "await overlay('expect', 800);", 'await driver.pinch('];
  let at = from;
  for (const step of order) { const next = core.indexOf(step, at); assert.ok(next > at, step); at = next; }
  const check = core.slice(core.indexOf('async function refusePinchPath('), core.indexOf('async function pointAt('));
  // Every refusal clears the outline drawn for the pinch.
  assert.equal((check.match(/await refuse\(/g) || []).length, 3);
  assert.doesNotMatch(check, /\bthrow failure\(`/);
});

test('frames already loaded when a Chrome tab is attached get the take-over watch too', () => {
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  const attach = cdp.slice(cdp.indexOf('async function attach('), cdp.indexOf('async function watchLoadedFrames('));
  before(attach, "'Page.addScriptToEvaluateOnNewDocument'", 'await watchLoadedFrames(tabId);');
  const loaded = cdp.slice(cdp.indexOf('async function watchLoadedFrames('));
  assert.match(loaded, /childFrames/);
  assert.match(loaded, /'Page\.createIsolatedWorld', \{frameId, worldName: WORLD\}/);
  assert.match(loaded, /expression: gated\.get\(tabId\), contextId: executionContextId/);
});

test('blocked_sites closes a host and its subdomains, never a parent, and bad input means none', () => {
  const blocked = ['app.example', ...blockedSites(['Admin.Shop.test.', 'ads.shop.test', 7, 'not a host', 'x', ''])];
  assert.deepEqual(blocked.filter(b => b.startsWith(BLOCKED_MARK)), ['=admin.shop.test', '=ads.shop.test']);
  assert.deepEqual(blockedSites(['my_shop.test']), [BLOCKED_MARK + 'my_shop.test']);
  for (const value of [undefined, null, 'admin.shop.test', {}, 3]) assert.deepEqual(blockedSites(value), [], String(value));
  assert.equal(blockedSite('admin.shop.test', blocked), true);
  assert.equal(blockedSite('eu.admin.shop.test', blocked), true);
  assert.equal(blockedSite('shop.test', blocked), false);
  assert.equal(blockedSite('www.shop.test', blocked), false);
  assert.equal(blockedSite('badmin.shop.test', blocked), false);
  const sites = ['shop.test'];
  assert.equal(siteAllowed('https://www.shop.test/', sites, blocked), true);
  assert.equal(siteAllowed('https://admin.shop.test/x', sites, blocked), false);
  assert.equal(siteAllowed('https://eu.admin.shop.test/x', sites, blocked), false);
  // A marked entry never acts as one of the app's own hosts (those close parents too).
  assert.equal(forbiddenHost('shop.test', blocked), null);
  assert.equal(forbiddenHost('api.app.example', blocked), "this app's own address");
  // Missing or bad blocked_sites never weakens the site list or the app's own hosts.
  assert.equal(siteAllowed('https://other.test/', sites, ['app.example', ...blockedSites('junk')]), false);
  assert.equal(siteAllowed('https://app.example/', ['app.example'], ['app.example', ...blockedSites(null)]), false);
});

test('a blocked site is treated like one off the list: tabs, new tabs, dialogs and frames', () => {
  const rules = {sites: ['shop.test'], blocked: ['app.example', ...blockedSites(['admin.shop.test'])], group: 5};
  const tab = {id: 9, groupId: 5, url: 'https://admin.shop.test/orders?id=1', title: 'Orders'};
  assert.match(tabRefusal('read', tab, rules), /a site this agent is blocked from/);
  assert.match(tabRefusal('wait_for', tab, rules), /blocked from/);
  assert.match(tabRefusal('click', tab, rules), /blocked from/);
  // A redirect while leaving is judged by where it goes.
  assert.match(tabRefusal('read', {...tab, url: 'https://www.shop.test/', pendingUrl: 'https://admin.shop.test/'}, rules), /blocked from/);
  assert.equal(tabRefusal('navigate', tab, rules), null);
  assert.equal(tabRefusal('close', tab, rules), null);
  assert.deepEqual(describeTab(tab, rules), {tab: 9, host: 'admin.shop.test', not_allowed: true});
  assert.equal(newTabVerdict('https://admin.shop.test/login', rules), 'leave');
  assert.equal(newTabVerdict('https://www.shop.test/', rules), 'adopt');
  assert.deepEqual(shownDialogs([{type: 'alert', text: 'secret', answered: 'closed', host: 'admin.shop.test'}], rules),
    [{type: 'alert', answered: 'closed'}]);
  assert.match(frameRefusal('https://admin.shop.test/w', 'https://www.shop.test/', rules.sites, 'click', rules.blocked), /blocked from/);
  assert.equal(frameRefusal('https://cdn.shop.test/w', 'https://www.shop.test/', rules.sites, 'click', rules.blocked), null);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /\.\.\.blockedSites\(call\.blocked_sites\)\]/);
  assert.equal((core.match(/frameRefusal\([^;]*rules\.blocked\)/g) || []).length, 5, "click, hover/tap, wheel without a ref, pinch path, scroll");
  assert.equal((core.match(/driver\.read\([^)]*blocked: tabRules\.get/g) || []).length, 3);
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  before(cdp, 'if (blockedSite(host, blocked)) { lines.push(', 'await walkFrame(node.frameId, depth + 1);');
  const overlay = readFileSync(new URL('./overlay.js', import.meta.url), 'utf8');
  assert.match(overlay, /app\.startsWith\('='\) \? related\(name, app\.slice\(1\)\)/);
});

test('the person takes over from the bar or the popup; only the popup may send it', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /if \(message\.type === 'take-over' && fromPopup\) \{ await setPaused\(true\); return \{paused: true\}; \}/);
  const overlay = readFileSync(new URL('./overlay.js', import.meta.url), 'utf8');
  assert.match(overlay, /if \(event\.isTrusted && !userControl\) \{ setUser\(true\); notify\('took-over'\); \}/);
  // The bar lets clicks through except on its buttons.
  assert.match(overlay, /\.bar\{[^}]*pointer-events:none\}/);
  assert.match(overlay, /\.bar button\{pointer-events:auto\}/);
  assert.doesNotMatch(overlay, /\.bar\.user\{pointer-events:auto\}/);
  // Judged by when the input happened.
  assert.match(overlay, /const at = Date\.now\(\) - \(performance\.now\(\) - event\.timeStamp\);/);
  assert.match(overlay, /windows\.some\(\(\[from, until\]\) => at >= from - 5 && at <= until\)/);
  const popup = readFileSync(new URL('./popup.js', import.meta.url), 'utf8');
  assert.match(popup, /type: 'take-over'/);
  assert.match(popup, /'take-over': 'Take over: /);
});

test('blocked-site entries never stop the overlay or the take-over watch', () => {
  const gate = overlayGate(['app.example', BLOCKED_MARK + 'admin.shop.example']);
  assert.doesNotMatch(gate, /admin\.shop\.example/);
  assert.match(gate, /app\.example/);
  const run = host => { const win = {addEventListener() {}}; win.top = win;
    return new Function('location', 'window', `let shown = false; ${gate}{ shown = true; } return shown;`)({hostname: host, protocol: 'https:'}, win); };
  assert.equal(run('shop.example'), true);
  assert.equal(run('admin.shop.example'), true);
  assert.equal(run('app.example'), false);
});

test('the bar makes way before every hit test that decides where input lands, and never counts as the page', () => {
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  const body = name => cdp.slice(cdp.indexOf(`async function ${name}(`), cdp.indexOf('\n}\n', cdp.indexOf(`async function ${name}(`)));
  for (const name of ['frameAt', 'pointInFrame']) {
    const b = body(name);
    assert.ok(b.indexOf('await makeWay(tabId') >= 0 && b.indexOf('await makeWay(tabId') < b.indexOf("'DOM.getNodeForLocation'"), name);
    assert.ok(b.indexOf('await ownOverlay(tabId, hit.backendNodeId)') > b.indexOf("'DOM.getNodeForLocation'"), name);
  }
  assert.match(body('frameAt'), /if \(await ownOverlay\(tabId, hit\.backendNodeId\)\) throw failure\(/);
  assert.match(body('pointInFrame'), /if \(await ownOverlay\(tabId, hit\.backendNodeId\)\) return \{covered: OWN_BAR, rect\}/);
  // Right before the input the bar may only stay put; moving there refuses the input.
  for (const name of ['click', 'hover', 'touch', 'wheel', 'pinch', 'scroll']) {
    const b = body(name);
    assert.ok(b.includes('await barStays(tabId'), name);
    assert.ok(b.indexOf('await barStays(tabId') < b.indexOf("'Input."), name);
  }
  assert.match(cdp, /const barStays = async \(tabId, rect\) => \{\s*if \(await makeWay\(tabId, rect\)\) throw failure/);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /driver\.frameAt\(tab\.id, null, point, 'pinch', pinchWay\(at, scale\)\)/);
  assert.match(readFileSync(new URL('./probe.js', import.meta.url), 'utf8'), /window\.__webagentOverlay\?\.clear\?\.\(rect\);\s*chosen\.delete/);
  assert.deepEqual(pinchWay({x: 100, y: 300}, 2), {x: 80, y: 300 - pinchReach(2), width: 40, height: 2 * pinchReach(2)});
});

test('a take-over while an announcement waits stops the input it was for; never between press and release', () => {
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  assert.match(cdp, /const announce = async tabId => \{\s*await overlay\(tabId, 'expect', 800\)\.catch\(\(\) => \{\}\);\s*if \(await isPaused\?\.\(\)\) throw failure\('The user took over this browser window/);
  const click = cdp.slice(cdp.indexOf('async function click('), cdp.indexOf('\n}\n', cdp.indexOf('async function click(')));
  const pressed = click.indexOf("type: 'mousePressed'");
  assert.ok(click.lastIndexOf('await announce(tabId)') < pressed, 'announced before the press');
  assert.equal(click.slice(pressed).includes('announce('), false, 'nothing between press and release');
  const touch = cdp.slice(cdp.indexOf('async function touch('), cdp.indexOf('\n}\n', cdp.indexOf('async function touch(')));
  assert.equal(touch.slice(touch.indexOf("'touchStart'")).includes('announce('), false);
});

test('scroll is checked for a frame at the window middle, as a wheel without a ref', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  const scroll = core.slice(core.indexOf("if (action === 'scroll')"));
  assert.ok(scroll.indexOf("frameRefusal(await driver.frameAt(tab.id, null, at, 'wheel'), here.url, rules.sites, 'wheel', rules.blocked)") >= 0);
  assert.ok(scroll.indexOf('frameRefusal(') < scroll.indexOf('driver.scroll('));
});

test('started=false only when proven: nothing that can leave an effect was sent for this call (#810)', () => {
  const t = effectTracker();
  assert.equal(t.started('a'), true, 'no call under way: unknown, so started');
  t.begin('a');
  assert.equal(t.started('a'), false);
  assert.equal(t.started('b'), true, 'another call: unknown');
  t.mark();
  assert.equal(t.started('a'), true);
  t.end();
  assert.equal(t.started('a'), true);
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.match(core, /started: error\.started === true \|\| effects\.started\(call\.id\)/);
  before(core, 'effects.begin(call.id);', 'body = {id: call.id, output: await act(');
  // Opening and closing a tab are marked before they are asked for.
  const open = core.slice(core.indexOf('async function openTab('));
  before(open, 'effects.mark();\n  if (tabs.length', 'chrome.tabs.create({');
  before(core, 'effects.mark();\n    await chrome.tabs.remove(tab.id);', 'await chrome.tabs.remove(tab.id);');
});

test('every DevTools command the Chrome driver sends is either listed as leaving no effect or marks the call first', () => {
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  // Whatever names the tab (tabId, source.tabId for the dialog answer), 0.17.0.
  const sent = new Set([...cdp.matchAll(/cdp\([\w.]+, '([A-Za-z.]+)'/g)].map(m => m[1]));
  const effects = [...sent].filter(m => !NO_EFFECT_COMMANDS.has(m)).sort();
  assert.deepEqual(effects, ['DOM.focus', 'Emulation.clearDeviceMetricsOverride', 'Emulation.setDeviceMetricsOverride', 'Emulation.setEmulatedMedia', 'Emulation.setTouchEmulationEnabled', 'Input.dispatchKeyEvent', 'Input.dispatchMouseEvent', 'Input.dispatchTouchEvent',
    'Input.insertText', 'Input.synthesizePinchGesture', 'Page.handleJavaScriptDialog', 'Page.navigate']);
  // Every command the driver sends is one the scan saw: sendCommand appears only in the helper.
  assert.equal(cdp.match(/chrome\.debugger\.sendCommand/g).length, 1);
  assert.deepEqual([...sent].filter(m => !COMMANDS.has(m)), []);
  for (const m of NO_EFFECT_COMMANDS) assert.ok(COMMANDS.has(m), m);
  // The mark comes before the send, inside the one helper every command goes through.
  const helper = cdp.slice(cdp.indexOf('function sendInput('), cdp.indexOf('\n}\n', cdp.indexOf('function sendInput(')));
  assert.ok(helper.indexOf('effect();') >= 0 && helper.indexOf('effect();') < helper.indexOf('chrome.debugger.sendCommand'));
  // Every command passes the list check in cdp() first; sendInput is called only from there.
  assert.equal(cdp.match(/sendInput\(/g).length, 4);
  // Runtime calls that change a field mark themselves.
  const prepare = cdp.slice(cdp.indexOf('async function prepareType('));
  assert.ok(prepare.indexOf('effect();') < prepare.indexOf("'Runtime.callFunctionOn'"));
  const insert = cdp.slice(cdp.indexOf('async function insertText('));
  assert.ok(insert.indexOf('select.typed += text;\n  // It may change') > 0 && insert.indexOf('effect();') < insert.indexOf("'Runtime.callFunctionOn'"));
  const dom = readFileSync(new URL('./driver-dom.js', import.meta.url), 'utf8');
  assert.match(dom, /if \(!NO_EFFECT\.has\(method\)\) effect\(\);\s*for \(let attempt/);
  assert.match(dom, /const NO_EFFECT = new Set\(\[\.\.\.REPEATABLE, 'watch'\]\);/);
});

test('no refusal in core.js forces started=true: the tracker alone decides (#810 round 1)', () => {
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  assert.deepEqual(core.match(/failure\([^;]*,\s*true\)/g) || [], []);
  // The four driver calls pass on only a started flag the driver itself set.
  assert.equal(core.match(/throw passOn\(error\);/g).length, 4);
  assert.match(core, /const passOn = error => failure\([^;]*, error\.started === true\);/);
});

test('a bar with no room or a take-over at the announcement is refused before the first Input command (#810 round 1)', () => {
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  for (const name of ['click', 'hover', 'wheel', 'touch']) {
    const body = cdp.slice(cdp.indexOf(`async function ${name}(`));
    const input = body.indexOf("'Input.");
    assert.ok(body.indexOf('await barStays(') < input && body.indexOf('await announce(') < input, name);
  }
});

test('browser_test page settings: four Emulation commands, with their reason, sent only by emulate()', () => {
  const guard = readFileSync(new URL('./guard.js', import.meta.url), 'utf8');
  const cdp = readFileSync(new URL('./driver-cdp.js', import.meta.url), 'utf8');
  const emulate = cdp.slice(cdp.indexOf('async function emulate'), cdp.indexOf('export const driver'));
  for (const m of ['Emulation.setDeviceMetricsOverride', 'Emulation.clearDeviceMetricsOverride', 'Emulation.setTouchEmulationEnabled', 'Emulation.setEmulatedMedia']) {
    assert.ok(COMMANDS.has(m), m);
    assert.equal(NO_EFFECT_COMMANDS.has(m), false, m + ' counts as an effect');
    before(guard, 'Page settings for browser_test (0.18.0)', `'${m}'`);
    assert.equal(cdp.split(`'${m}'`).length - 1, emulate.split(`'${m}'`).length - 1, m + ' only in emulate()');
  }
  assert.match(emulate, /effect\(\);/);
  // Every way a setting ends is wired in core.js.
  const core = readFileSync(new URL('./core.js', import.meta.url), 'utf8');
  for (const why of ['the person took over', 'the browser was unlinked', "the tab left the agent\\'s sites", 'unused for 5 minutes', "no longer the agent\\'s", 'let go of the tab']) assert.ok(core.includes(why), why);
});

test('browser_test arguments are refused before anything happens, Firefox refuses the settings', () => {
  assert.equal(testRefusal('measure', {selector: 'button'}, 'Chrome'), null);
  assert.match(testRefusal('preview', {}, 'Chrome'), /not available in the person's own browser/);
  for (const a of ['screen_size', 'keyboard', 'display_preferences']) assert.match(testRefusal(a, {preset: 'phone', height: 1, color_scheme: 'dark'}, 'Firefox'), /Firefox gives extensions no way/);
  assert.equal(testRefusal('measure', {}, 'Firefox'), null);
  assert.match(testRefusal('screen_size', {preset: 'watch'}, 'Chrome'), /phone, phone_small, tablet, desktop, desktop_wide/);
  assert.match(testRefusal('keyboard', {height: 601}, 'Chrome'), /0 to 600/);
  assert.match(testRefusal('mutations', {duration_ms: 20000}, 'Chrome'), /100 to 10000/);
  assert.match(testRefusal('pixels', {}, 'Chrome'), /points or a selector/);
  assert.match(testRefusal('pixels', {points: Array(21).fill({x: 1, y: 1})}, 'Chrome'), /1 to 20/);
  assert.match(testRefusal('display_preferences', {color_scheme: 'blue'}, 'Chrome'), /light, dark or default/);
  assert.match(testRefusal('measure', {selector: 'x'.repeat(501)}, 'Chrome'), /500/);
  assert.deepEqual(SCREEN_PRESETS.phone.slice(0, 2), [390, 844]);
});

test('browser_test settings stack in one record and one undo restores the first state', () => {
  let s = nextEmulation(null, 'keyboard', {height: 300});
  assert.match(s.refused, /touch screen/);
  s = nextEmulation(null, 'screen_size', {preset: 'phone'});
  s = nextEmulation(s, 'display_preferences', {color_scheme: 'dark'});
  s = nextEmulation(s, 'keyboard', {height: 300});
  assert.deepEqual(emulationOf(s).metrics, {width: 390, height: 544, deviceScaleFactor: 2, mobile: true});
  assert.equal(emulationLabel(s), 'Phone size 390×844, keyboard open, Dark mode');
  s = nextEmulation(s, 'keyboard', {height: 0});
  assert.equal(emulationOf(s).metrics.height, 844);
  s = nextEmulation(s, 'screen_size', {preset: 'desktop'});
  assert.equal(emulationOf(s).touch, false);
  assert.equal(nextEmulation(nextEmulation(null, 'display_preferences', {color_scheme: 'dark'}), 'display_preferences', {color_scheme: 'default'}), null);
  assert.deepEqual(emulationOf(null), {metrics: null, touch: false, media: [{name: 'prefers-color-scheme', value: ''}, {name: 'prefers-reduced-motion', value: ''}]});
  assert.equal(emulationLabel(null), '');
});

test('pixels inside a cover box are said to be covered, never read', () => {
  const read = [];
  const out = samplePixels([{x: 5, y: 5}, {x: 50, y: 50}], 2, [{x: 0, y: 0, width: 10, height: 10}], (x, y) => { read.push([x, y]); return [255, 0, 16, 255]; }, '#8a8a8a');
  assert.deepEqual(out, [{x: 5, y: 5, masked: true, color: '#8a8a8a'}, {x: 50, y: 50, color: '#ff0010', rgb: [255, 0, 16]}]);
  assert.deepEqual(read, [[100, 100]]);
});

test('selectors may not compare what results leave out, escaped or not; presence and safe attributes are fine', () => {
  for (const sel of ['input[value^=SECRET]', '[v\\61lue^=x]', '[v\\61 lue^=x]', '[\\76 alue=x]', 'meta[content^=a]', '[VALUE=x]', ':is([value=a])', 'a:has([value$=z])',
    '[*|value=a]', 'a[href*=tok]', '[aria-label=x]', '[aria-valuetext=x]', '[aria-description=x]', 'input:placeholder-shown', 'input:invalid', 'input:Valid', ':in-range']) {
    assert.ok(selectorRefusal(sel), sel);
    assert.ok(testRefusal('measure', {selector: sel}, 'Chrome'), 'measure ' + sel);
    for (const a of ['pixels', 'mutations', 'animations']) assert.ok(testRefusal(a, {selector: sel}, 'Firefox'), a + ' ' + sel);
  }
  // Round 2: comments, escapes and a "[" inside a test are refused outright (each passed the scan before).
  for (const sel of ['input[/**/value^=a]', 'input[value/**/^=a]', 'input[/*]*/value^=a]', 'a:has(input[/**/value^=a])',
    '#\\[id\\=,input[value^=a]', '[data-testid="[x"],input[value^=a]', '#a\\:b']) assert.ok(selectorRefusal(sel), sel);
  assert.match(selectorRefusal('#a\\:b'), /\[class~="md:flex"\]/);
  for (const sel of ['[id^=i]', '[class~="md:flex"]']) assert.equal(selectorRefusal(sel), null, sel);
  for (const sel of ['[value]', 'input[type=text]', '#a.b', '[ data-testid = "x" ]', '[aria-expanded=true]', '[role=button i]', 'button:hover', '[name="q"]', '[disabled]']) assert.equal(selectorRefusal(sel), null, sel);
});

test('pixels outside the visible page get no colour', () => {
  const read = [];
  const out = samplePixels([{x: 1300, y: 5}, {x: 5, y: 720}, {x: 5, y: 5}], 1, [], (x, y) => { read.push([x, y]); return [1, 2, 3]; }, '#8a8a8a', {width: 1280, height: 720});
  assert.deepEqual(out, [{x: 1300, y: 5, outside: true}, {x: 5, y: 720, outside: true}, {x: 5, y: 5, color: '#010203', rgb: [1, 2, 3]}]);
  assert.deepEqual(read, [[5, 5]]);
});

test('the agent hears why a tab is gone, and every refusal of a tab has a cause in one word', () => {
  const gone = [[3, GONE.moved], [3, GONE.closed], [4, GONE.draft]];
  assert.match(goneText(3, gone, true), /^Tab 3 is gone: it was closed, by the person or .*Nothing was done/);
  assert.match(goneText(4, gone, false), /^Tab 4, where the agent last worked, is gone: the draft check/);
  assert.equal(goneText(9, gone, true), 'Tab 9 is not an agent tab; call tabs');
  assert.match(goneText(9, [], false), /is no longer one of the agent's tabs/);
  assert.equal(goneText(null, gone, false), 'No agent tab is open; use open first');
  const word = (action, at, more = {}) => refusalKind(tabRefusal(action, at, {...rules, ...more}));
  assert.equal(word('read', tab('https://example.com/', {groupId: 8})), 'no_tab');
  assert.equal(word('read', tab('')), 'not_started');
  assert.equal(word('read', tab('https://other.test/')), 'site');
  assert.equal(word('read', tab('https://example.com/'), {consent: []}), 'not_agreed');
});
