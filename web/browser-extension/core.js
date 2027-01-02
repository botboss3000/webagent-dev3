// WebAgent Browser Extension background, shared by every browser build. Each build's entry
// file (background.chrome.js, background.firefox.js) passes its page driver to start(); the
// driver is the only browser-specific part: how the agent's tab is read and acted on.
//
// Linking: the content script on WebAgent's pages passes a one-time code; it is traded for
// this device's secret. Linking to another account than the last one asks the user first.
// The extension sends its version with every request; the server refuses outdated ones. Work:
// long-poll the server for the linked account's actions, run each one with the driver in the
// agent's own tabs, and post the result. The agent never touches tabs outside its own tabs,
// never acts on a site outside the agent's list, and never on this app's own address or a
// private one (guard.js, checked at every action and again before each input).
import {ACTIONS, ANY_SITE, TEST_READS, TEST_SETTINGS, emulationLabel, emulationOf, nextEmulation, samplePixels, testRefusal, INPUT_CHANGED, INPUT_PRESSED, describeRefusal, expectRefusal, inputAnswer, consentRefusal, effectTracker, exclusive, pinchPath, pinchReach, pinchWay, reloadForUpdate, describeTab, forbiddenHost, frameRefusal, hostOf, newTabVerdict, pickTab, GONE, goneText, refusalKind, shownDialogs, siteAllowed,
  tabRefusal, blockedSites} from './guard.js';
import {DRAFT_ACTIONS, draftOf, draftRules, draftTabs, inDraft, LOOK_ONLY} from './draft.js';
import {overlayLook} from './look.js';
import {createSignInCards} from './sign-ins.js';
import {changeSummary, MODAL_LINE, pageWords, settleByChange} from './settle.js';

const API = '/api/v3/browser';
// This code's own version (0.13.0), kept equal to both manifests by guard.test.mjs. It is what the
// server is told: a copy whose files were replaced without a reload still runs its old code while
// the manifest already shows the new version, and the server picks the actions it sends by version.
const VERSION = '0.23.0';
// This install's own address, so the server can let its side panel, and no other page, frame the chat.
const HEADERS = {'content-type': 'application/json', 'x-webagent-extension': VERSION,
  'x-webagent-extension-origin': chrome.runtime.getURL('').replace(/\/$/, '')};
// How long a declined link to another account is not asked about again.
const DECLINE_MS = 10 * 60 * 1000;
const READ_LIMIT = 12000;
// Where the agent's tabs live: a "WebAgent" tab group where the browser has tab groups
// (Chrome, desktop Firefox 139+), otherwise the list of tabs it opened (Firefox for Android).
const GROUPS = typeof chrome.tabs.group === 'function' && !!chrome.tabGroups;
const OWN = 'webagent';
const OS = {android: 'Android', cros: 'ChromeOS', linux: 'Linux', mac: 'macOS', win: 'Windows'};

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const local = {
  get: async key => (await chrome.storage.local.get(key))[key],
  set: (key, value) => chrome.storage.local.set({[key]: value}),
};
const session = {
  get: async key => (await chrome.storage.session.get(key))[key],
  set: (key, value) => chrome.storage.session.set({[key]: value}),
};
// Every app site this build may link to: the agent acts on none of them, linked or not, except to look
// at its own draft in a tab opened for that (draft.js).
const APP_HOSTS = chrome.runtime.getManifest().content_scripts.flatMap(script => script.matches)
  .map(match => new URL(match.replace('*', '')).hostname);
const drafts = draftTabs(session, chrome.declarativeNetRequest);
// Whether the call under way may have changed something (#810, guard.js effectTracker).
const effects = effectTracker();
// `kind` names the cause in one word (TROUBLES in crates/modules/browser/src/own.rs); the text may quote a website.
const failure = (message, kind = 'refused', started = false) => Object.assign(new Error(message), {started, kind});
// A failure on its way through keeps what it says of its cause and effect.
const passOn = error => failure(String(error.message || error), error.kind || 'failed', error.started === true);

let driver;
// Whether this start reloads the extension instead of working (reloadForUpdate).
let updating = Promise.resolve(false);

export function start(pageDriver) {
  driver = pageDriver;
  // Files replaced on disk while the browser kept this code: reload once, before any work.
  updating = reloadForUpdate(VERSION, chrome.runtime.getManifest().version, local, () => chrome.runtime.reload(),
    async () => await session.get('paused') === true).catch(() => false);
  driver.init({showsOverlay, pageWorld, userSignal, paused: async () => await session.get('paused') === true,
    markEffect: () => effects.mark()});
  chrome.tabs.onCreated.addListener(noteNewTab);
  chrome.tabs.onUpdated.addListener((tabId, change) => {
    if (where.has(tabId) && change.url) where.set(tabId, {url: change.url, loaded: false});
    if ((change.url || change.status === 'complete') && tabRules.has(tabId)) watchSignIn(tabId).catch(() => {});
    if (change.url && tabRules.has(tabId) && !siteAllowed(change.url, tabRules.get(tabId).sites, tabRules.get(tabId).blocked)) {
      undoEmulation(tabId, 'the tab left the agent\'s sites').catch(() => {});
    }
    if (!change.url || !candidates.has(tabId) || candidates.get(tabId).action === acting?.id) return;
    decideNewTab(tabId).then(decided => {
      if (decided?.chat) lateNews = [...lateNews, decided].slice(-5);
    }).catch(() => {});
  });
  chrome.tabs.onRemoved.addListener(async tabId => {
    candidates.delete(tabId);
    await drafts.drop(tabId).catch(() => {});
    // A closed tab's settings are gone with it, and so is its quick retry.
    dropRetry(tabId);
    await changeRecord(tabId, () => null).catch(() => {});
    await forgetUndone(tabId).catch(() => {});
    tabRules.delete(tabId);
    where.delete(tabId);
    signIns.drop(tabId);
    const popups = await session.get('popups') || [];
    if (popups.some(p => p.tab === tabId)) await session.set('popups', popups.filter(p => p.tab !== tabId));
  });
  chrome.runtime.onMessage.addListener(onMessage);
  chrome.alarms.create('poll', {periodInMinutes: 0.5});
  chrome.alarms.onAlarm.addListener(() => { signIns.sweep(); if (!running) { sweepEmulation().catch(() => {}); endDrafts().catch(() => {}); } poll(); });
  chrome.runtime.onStartup.addListener(() => poll());
  chrome.runtime.onInstalled.addListener(() => poll());
  poll();
}

// ---- Linking ----------------------------------------------------------------------------

// A random id for this run of the browser. Session storage empties when the browser restarts,
// and tab numbers start again then: the server ties the tabs a chat opened to this run.
async function bootId() {
  let id = await session.get('boot');
  if (!id) {
    id = crypto.randomUUID();
    await session.set('boot', id);
  }
  return id;
}

async function api(link, path, body, signal) {
  return fetch(link.origin + API + path, {
    method: 'POST', signal,
    headers: {...HEADERS, authorization: 'Bearer ' + link.secret, 'x-webagent-extension-boot': await bootId()},
    body: JSON.stringify(body || {}),
  });
}

async function deviceName() {
  const os = await chrome.runtime.getPlatformInfo().then(info => OS[info.os], () => null);
  return `${driver.name} on ${os || 'this device'}`;
}

async function linkWith(code, origin) {
  // Look at the code first: which account would this browser be linked to?
  const look = await fetch(origin + API + '/link', {method: 'POST', headers: HEADERS,
    body: JSON.stringify({code, preview: true})});
  if (!look.ok) throw new Error('Link failed: ' + look.status);
  const target = await look.json();
  const previous = await local.get('link');
  // The account linked last stays remembered after an unlink, so a later link to another
  // account is still noticed. Installs from before 0.3.0 only kept `link`.
  const last = await local.get('last_account') || (previous && {user_id: previous.user_id, origin: previous.origin});
  if (last && (last.user_id !== target.user_id || last.origin !== origin)) {
    const key = origin + ' ' + target.user_id;
    const declined = await session.get('declined') || {};
    if (declined[key] > Date.now()) return {linked: false};
    const yes = await confirmLink({account: target.username || target.user_id, host: hostOf(origin),
      previous: last.username || 'another account', previous_host: hostOf(last.origin)});
    if (!yes) {
      await session.set('declined', {...declined, [key]: Date.now() + DECLINE_MS});
      return {linked: false};
    }
  }
  if (previous) await api(previous, '/unlink').catch(() => {});
  const response = await fetch(origin + API + '/link', {
    method: 'POST', headers: HEADERS, body: JSON.stringify({code, name: await deviceName()}),
  });
  if (!response.ok) throw new Error('Link failed: ' + response.status);
  const linked = await response.json();
  // What was typed for the account linked before is not this one's.
  signIns.clear();
  await local.set('link', {origin, secret: linked.secret, user_id: linked.user_id, username: target.username,
    device_id: linked.device_id});
  await local.set('last_account', {user_id: linked.user_id, username: target.username, origin});
  poll();
  return {linked: true};
}

// Ask in a small extension window (a tab where the browser has no windows, as on Android)
// whether to link to `details.account`. Closing it, or no answer before the link code runs
// out, means no.
let asking = null;
function confirmLink(details) {
  if (asking) return Promise.resolve(false);
  const id = crypto.randomUUID();
  const windows = typeof chrome.windows?.create === 'function';
  return new Promise(resolve => {
    let shownId = null;
    // Keep the background running while the user decides.
    const keepAlive = setInterval(() => chrome.runtime.getPlatformInfo(), 20000);
    const closed = removed => { if (removed === shownId) done(false); };
    const removedEvent = windows ? chrome.windows.onRemoved : chrome.tabs.onRemoved;
    const timer = setTimeout(() => done(false), 100000);
    function done(answer) {
      if (asking?.id !== id) return;
      asking = null;
      clearTimeout(timer);
      clearInterval(keepAlive);
      removedEvent.removeListener(closed);
      session.set('confirm', null);
      if (shownId != null) (windows ? chrome.windows : chrome.tabs).remove(shownId).catch(() => {});
      resolve(answer);
    }
    asking = {id, done};
    removedEvent.addListener(closed);
    const url = chrome.runtime.getURL('confirm.html');
    session.set('confirm', {id, ...details})
      .then(() => windows
        ? chrome.windows.create({url, type: 'popup', width: 440, height: 300, focused: true})
        : chrome.tabs.create({url, active: true}))
      .then(shown => { shownId = shown.id; }, () => done(false));
  });
}

async function unlink() {
  signIns.clear();
  await undoAll('the browser was unlinked');
  const link = await local.get('link');
  if (link) await api(link, '/unlink').catch(() => {});
  await chrome.storage.local.remove('link');
  signIns.clear();
  await session.set('chat', null);
}

// The sender's origin: Chrome names it, Firefox only gives the address.
const originOf = sender => {
  try { return sender.origin || new URL(sender.url).origin; } catch { return null; }
};
// WebAgent's own pages: where the link content script runs. A pattern without a port covers
// every port of its host, as the browsers match it.
function allowedOrigin(origin) {
  let url;
  try { url = new URL(origin); } catch { return false; }
  return chrome.runtime.getManifest().content_scripts.some(script => script.matches.some(match => {
    const [, scheme, host] = match.match(/^([a-z]+):\/\/([^/]+)\//) || [];
    return scheme + ':' === url.protocol && (host === url.host || host === url.hostname);
  }));
}

function onMessage(message, sender, respond) {
  (async () => {
    if (sender.id !== chrome.runtime.id) return null;
    // Extension pages are told apart by address: Firefox for Android shows the popup in a tab.
    const page = String(sender.url || '').split('#')[0];
    const fromPage = !!sender.tab && !page.startsWith(chrome.runtime.getURL(''));
    const fromPopup = page === chrome.runtime.getURL('popup.html');
    const fromConfirm = page === chrome.runtime.getURL('confirm.html');
    if (message.type === 'link-state') {
      const link = await local.get('link');
      return {user_id: link?.user_id || null, username: link?.username || null, origin: link?.origin || null,
        online: poll.running(), paused: await session.get('paused') || false, outdated: await local.get('outdated') || null,
        chat: await session.get('chat') || null};
    }
    const origin = originOf(sender);
    if (message.type === 'link' && fromPage && allowedOrigin(origin) && origin === message.origin) {
      return linkWith(message.code, message.origin);
    }
    if (message.type === 'overlay-user' && fromPage) {
      // The overlay's take-over signal from a content-script driver.
      await userSignal(sender.tab.id, message.payload);
      return null;
    }
    if (message.type === 'confirm-state' && fromConfirm) return session.get('confirm');
    if (message.type === 'confirm-answer' && fromConfirm && asking?.id === message.id) {
      asking.done(message.link === true);
      return {answered: true};
    }
    if (message.type === 'unlink' && fromPopup) { await unlink(); return {unlinked: true}; }
    if (message.type === 'hand-back' && fromPopup) { await setPaused(false); return {paused: false}; }
    // The popup's Take over (0.14.0): accepted only from the popup, as hand-back is. It holds with no
    // agent tab open too: the next action is refused until hand-back.
    if (message.type === 'take-over' && fromPopup) { await setPaused(true); return {paused: true}; }
    return null;
  })().then(respond, error => respond({error: String(error.message || error)}));
  return true;
}

// ---- Polling ----------------------------------------------------------------------------

// One polling loop at a time (exclusive), and none while this start reloads the extension.
const poll = exclusive(async () => {
  if (await updating) return;
  // Settings an earlier background left are put back first (waited for at most 5 s).
  await afterRestart();
  // An idle background is stopped after 30 s; an extension call every 20 s keeps it running
  // while it waits on the server, and the alarm restarts it if it was stopped anyway.
  const keepAlive = setInterval(() => chrome.runtime.getPlatformInfo(), 20000);
  try {
    for (;;) {
      const link = await local.get('link');
      if (!link) return;
      let call = null;
      try {
        const response = await api(link, '/next');
        if (response.status === 401) { signIns.clear(); await chrome.storage.local.remove('link'); return; }
        if (response.status === 426) {
          // Too old for this server: say so in the popup and ask again now and then.
          const {error} = await response.json().catch(() => ({}));
          await local.set('outdated', error || 'This extension is out of date; download it again from WebAgent.');
          await sleep(60000);
          continue;
        }
        if (!response.ok) throw new Error('poll ' + response.status);
        if (await local.get('outdated')) await chrome.storage.local.remove('outdated');
        ({call} = await response.json());
      } catch {
        await sleep(5000);
        continue;
      }
      if (call) await run(link, call);
    }
  } finally {
    clearInterval(keepAlive);
  }
});

async function run(link, call) {
  const ack = await told(link, '/ack', {id: call.id}, ACK_WAITS);
  // No answer at all: the app may have noted that this browser has the action, so it hears that
  // nothing was done as soon as it can be reached.
  if (!ack) {
    await told(link, '/result', {id: call.id, error: UNREACHED, kind: 'extension_failed', started: false}, RESULT_WAITS);
    return;
  }
  if (!ack.ok) return;
  const look = overlayLook(call.look);
  // The conversation the side panel opens on.
  if (call.session) await session.set('chat', {session: call.session, name: look.name});
  let body, started = true;
  effects.begin(call.id);
  try {
    // The app's own hosts: those the server names, plus the one this browser is linked to.
    const blocked = [...new Set([...(call.blocked_hosts || []), ...APP_HOSTS, hostOf(link.origin)].filter(Boolean)),
      ...blockedSites(call.blocked_sites)];
    body = {id: call.id, output: await act(call.args, {sites: call.sites || [], blocked, consent: call.consent ?? null,
      look, confined: call.confined === true, chat: call.session || null, call: call.id, draft: draftOf(call, link.origin)})};
  } catch (error) {
    // started=false only when proven (#810): nothing that can leave an effect was sent for this call.
    body = {id: call.id, error: String(error.message || error), kind: 'extension_' + (error.kind || 'failed'),
      started: error.started === true || effects.started(call.id)};
    // A bound input's answer (B4): changed or not_armed.
    const answer = inputAnswer(body.error);
    if (answer) Object.assign(body, {answer, kind: 'extension_changed'});
    // The press arrived before the page changed under it (a menu that opens on press).
    if (String(body.error || '') === INPUT_PRESSED) body.pressed = true;
  } finally {
    started = effects.started(call.id);
    effects.end();
  }
  const taken = await told(link, '/result', body, RESULT_WAITS);
  if (taken?.status === 413) {
    await told(link, '/result', {id: call.id, error: TOO_LARGE, kind: 'extension_too_large', started}, RESULT_WAITS);
  }
}

// Sends the app what it must know, again while it cannot be reached or fails: a lost connection or a
// short lock of its database is no answer. Asking twice changes nothing there (the action stays this
// browser's, a result counts once), and no action is ever done again for it. Null when no answer came.
const ACK_WAITS = [500, 1000, 1500, 2000], RESULT_WAITS = [500, 1000, 2000, 5000, 10000, 20000];
const ANSWER_MS = 15000;
const UNREACHED = 'The app could not be reached for a moment, so this was not done. Try it again';
const TOO_LARGE = 'What the page gave back is too large to send (over 200 KB); ask for less of it';
async function told(link, path, body, waits) {
  for (const wait of [...waits, null]) {
    const answer = await api(link, path, body, AbortSignal.timeout(ANSWER_MS)).catch(() => null);
    if (answer && answer.status < 500 && answer.status !== 429) return answer;
    if (wait != null) await sleep(wait);
  }
  return null;
}

// ---- The agent's tabs -------------------------------------------------------------------

// A tab as the guard sees it: without tab groups, the agent's own tabs count as its group.
async function ownTab(tabId) {
  const tab = await chrome.tabs.get(tabId);
  // A tab the agent's page opened in another window (a popup) counts as in the group while it
  // stays in that window outside any group (adoptTab); moved or grouped by the person, it is theirs.
  const popups = await session.get('popups') || [];
  const popup = popups.find(p => p.tab === tab.id);
  if (popup && popup.window === tab.windowId && !(tab.groupId > -1)) return {...tab, groupId: await session.get('group')};
  if (popup) {
    await session.set('popups', popups.filter(p => p !== popup));
    if (GROUPS) return tab;
    return {...tab, groupId: -1};
  }
  if (GROUPS) return tab;
  return {...tab, groupId: (await session.get('tabs') || []).includes(tab.id) ? OWN : -1};
}

async function isAgentTab(tabId) {
  return (await agentTabs()).some(tab => tab.id === tabId);
}

// Whether a page that just loaded in `tabId` gets the overlay before the agent's next action
// (drivers without a new-document hook): only an agent tab on a web page that is not this
// app's own host or a private one.
async function showsOverlay(tabId) {
  const link = await local.get('link');
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  if (!tab || !/^https?:/.test(tab.url || '') || !await isAgentTab(tabId)) return false;
  return forbiddenHost(hostOf(tab.url), await overlayBlocked(tabId, link)) === null;
}

// The hosts the overlay never shows on: this app's own and the linked address's, except in a draft
// check's tab.
async function overlayBlocked(tabId, link) {
  if (await drafts.has(tabId)) return [];
  link ??= await local.get('link');
  return [...APP_HOSTS, hostOf(link?.origin)].filter(Boolean);
}

// The rules of the last call that acted in each tab, for pageWorld.
const tabRules = new Map();

function rememberRules(tabId, rules) {
  tabRules.set(tabId, {sites: rules.sites, blocked: rules.blocked, consent: rules.consent, call: rules.call, look: rules.look});
}

// Whether the extension may change the page's own script world of `tabId` (Firefox's dialogs.js
// replaces the page's alert, confirm and prompt): only where the overlay may be and on a site the
// last call in that tab may use and was agreed to.
async function pageWorld(tabId) {
  const rules = tabRules.get(tabId);
  if (!rules || !await showsOverlay(tabId)) return false;
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  return !!tab && siteAllowed(tab.url, rules.sites, rules.blocked) && !consentRefusal(tab.url, rules.sites, rules.consent);
}

// The agent's tabs: those it opened that are still in its tab group. A tab the user drags out
// of the group is theirs from then on.
async function agentTabs() {
  const ids = await session.get('tabs') || [];
  const group = await session.get('group');
  const tabs = [], gone = [];
  for (const id of ids) {
    try {
      const tab = await ownTab(id);
      if (group != null && tab.groupId === group) tabs.push(tab);
      else gone.push([id, GONE.moved]);
    } catch { gone.push([id, GONE.closed]); }
  }
  await noteGone(gone);
  await session.set('tabs', tabs.map(tab => tab.id));
  return tabs;
}

// Tabs opened for another owner's agent in this browser run, kept from the moment the tab
// exists (also when its open then fails). The person's own agents never reach them.
async function avoided(rules) {
  return rules.confined ? [] : await session.get('confinedTabs') || [];
}

// A confined call (another owner's agent) names its tab and never moves the shared current tab;
// the person's own agents never reach a tab in `avoid` (pickTab in guard.js).
async function currentTab(wanted, rules = {}) {
  const tabs = await agentTabs(), avoid = await avoided(rules), current = await session.get('current');
  // The tab the agent works in went away: another one of its tabs is another page, so it chooses.
  const lost = wanted ?? (current != null && !tabs.some(tab => tab.id === current) ? current : null);
  const tab = wanted == null && lost != null ? null : pickTab(tabs, wanted ?? null, current, avoid);
  if (!tab) throw failure(goneText(lost, avoid.includes(lost) ? [] : await session.get('gone') || [], wanted != null), 'no_tab');
  if (!rules.confined) await session.set('current', tab.id);
  return tab;
}

// A tab this extension closes itself: no tab of the agent's any more. With `why`, the agent hears that
// when it goes on there.
async function letGo(tabId, why) {
  await session.set('tabs', (await session.get('tabs') || []).filter(id => id !== tabId));
  if (why) await noteGone([[tabId, why]]);
  else if (await session.get('current') === tabId) await session.set('current', null);
}

// Why the newest 30 tabs are no longer the agent's: [tab, why].
async function noteGone(tabs) {
  if (tabs.length) await session.set('gone', [...await session.get('gone') || [], ...tabs].slice(-30));
}

async function context(rules) {
  return {...rules, group: await session.get('group')};
}

// The tab as it is now, refused when it has left the site list or reached a forbidden host
// since the last check. On a forbidden host the driver lets go of the tab.
async function guard(tabId, action, rules) {
  let tab;
  try { tab = await ownTab(tabId); } catch { throw failure('The agent tab was closed', 'no_tab'); }
  const refusal = tabRefusal(action, tab, await context(rules));
  if (refusal) {
    await undoEmulation(tabId, 'the tab left the agent\'s sites');
    if (refusal.includes('never acts there')) await driver.detach(tabId);
    throw failure(refusal, refusalKind(refusal));
  }
  return tab;
}

// ---- Tabs a page opens from the agent's tab (A2) ----------------------------------------

// The agent tab a click, typing or key is acting in, from just before the input until its
// result (cleared whatever happens: act()'s finally), with the calling chat and its rules. A tab
// opened from it meanwhile is the result of the agent's action; any other tab, the person's own
// included, never becomes the agent's this way.
let acting = null;
// Tabs opened that way, not decided yet: id -> {action, chat, rules, at}.
const candidates = new Map();
// Decided after the action's result was sent (a popup that found its address late): reported
// with the next result for the same chat only, at most a few; without a chat id, not at all.
let lateNews = [];
const NEW_TAB_WAIT_MS = 60000;

function noteNewTab(tab) {
  if (!acting || tab.openerTabId !== acting.tab) return;
  // Recorded at once, so the action's own result cannot miss it; dropped when the person has
  // taken over.
  candidates.set(tab.id, {action: acting.id, chat: acting.chat, rules: acting.rules, at: Date.now()});
  session.get('paused').then(paused => { if (paused) candidates.delete(tab.id); });
}

// The person's take-over ends every pending adoption: what opens now is theirs.
function dropCandidates() {
  candidates.clear();
  acting = null;
}

// Adopt the candidate when its address is known and allowed; otherwise leave it as the
// person's, open, and report only its host. Null while it still has no address, or when the
// person has taken over meanwhile (then it is simply theirs).
async function decideNewTab(tabId) {
  const candidate = candidates.get(tabId);
  if (!candidate) return null;
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  if (!tab) { candidates.delete(tabId); return null; }
  const url = tab.pendingUrl || tab.url || '';
  const verdict = newTabVerdict(url, candidate.rules);
  if (verdict === 'wait') {
    if (Date.now() - candidate.at > NEW_TAB_WAIT_MS) candidates.delete(tabId);
    return null;
  }
  candidates.delete(tabId);
  if (await session.get('paused')) return null;
  const {chat, rules} = candidate;
  if (verdict === 'adopt' && await adoptTab(tab, rules.confined)) {
    rememberRules(tab.id, rules);
    const news = {...describeTab(await ownTab(tabId), await context(rules)), adopted: true,
      ...(rules.confined ? {} : {current: true})};
    return {news, chat};
  }
  // The browser may have put it in the agent's purple group by itself; the group would tell the
  // person it is the agent's.
  const group = await session.get('group');
  if (GROUPS && group != null && tab.groupId === group) await chrome.tabs.ungroup(tabId).catch(() => {});
  const news = {tab: tabId, host: hostOf(url) || null, adopted: false,
    note: verdict === 'adopt'
      ? "A page the agent acted on opened this tab, but it could not join the agent's tabs; it stays open as the person's"
      : "A page the agent acted on opened this tab on a site the agent may not use; it stays open as the person's"};
  return {news, chat};
}

// Into the agent's tab group when it opened in the group's window. A tab in another window (a
// popup window) is not grouped: grouping would move it into the group's window, away from where
// the page expects it, and input sent to a tab just moved between windows can arrive late enough
// to look like the person's. It stays there, recorded with its window: it stops being the
// agent's when the person moves it to another window or into a group (ownTab).
async function adoptTab(tab, confined) {
  const group = await session.get('group');
  if (group == null) return false;
  const groupWindow = GROUPS ? (await chrome.tabGroups.get(group).catch(() => null))?.windowId : null;
  if (GROUPS && groupWindow === tab.windowId) {
    try { await chrome.tabs.group({tabIds: [tab.id], groupId: group}); } catch { return false; }
  } else if (GROUPS) {
    await session.set('popups', [...await session.get('popups') || [], {tab: tab.id, window: tab.windowId}]);
  }
  if (confined) await session.set('confinedTabs', [...await session.get('confinedTabs') || [], tab.id]);
  await session.set('tabs', [...(await agentTabs()).map(t => t.id), tab.id]);
  if (!confined) await session.set('current', tab.id);
  return true;
}

// The new tabs this action's page opened, waiting a little for a popup to get its address, plus
// those decided late since this chat's last result. Other actions' candidates are not touched.
async function newTabs(rules) {
  const found = [];
  const mine = () => [...candidates].filter(([, c]) => c.action === acting?.id).map(([id]) => id);
  const until = Date.now() + 2000;
  for (;;) {
    for (const id of mine()) {
      const decided = await decideNewTab(id);
      if (decided) found.push(decided.news);
    }
    if (!mine().length || Date.now() > until) break;
    await sleep(200);
  }
  // Firefox: popup windows the page opened that no new tab above accounts for; asked only where
  // the extension's scripts may be (never injected just to ask).
  const popups = acting && await showsOverlay(acting.tab) ? await driver.takePopups(acting.tab) - found.length : 0;
  for (let i = 0; i < popups; i += 1) {
    found.push({adopted: false, note: "The page opened a popup window; Firefox does not say which tab opened it, so the agent does not use it, and it stays open as the person's"});
  }
  const late = rules.chat ? lateNews.filter(n => n.chat === rules.chat).map(n => n.news) : [];
  lateNews = lateNews.filter(n => n.chat !== rules.chat);
  return [...late, ...found];
}

async function openTab(url, agent, confined = false) {
  // New tabs go beside the agent's tabs in a normal window, not into a popup it adopted.
  const popups = (await session.get('popups') || []).map(p => p.tab);
  const all = await agentTabs();
  const tabs = all.filter(t => !popups.includes(t.id));
  let tab;
  // Opening a tab is an effect (#810), marked before it is asked for.
  effects.mark();
  if (tabs.length || typeof chrome.windows?.create !== 'function') {
    tab = await chrome.tabs.create({...(tabs[0] && chrome.windows ? {windowId: tabs[0].windowId} : {}), url, active: true});
  } else {
    // The first agent tab gets its own window beside the user's, so they can watch it work.
    const beside = await chrome.windows.getLastFocused().catch(() => null);
    const placement = beside?.width >= 1200 && beside.state === 'normal'
      ? {left: beside.left + Math.round(beside.width / 2), top: beside.top,
        width: Math.round(beside.width / 2), height: beside.height}
      : {};
    // Browsers refuse bounds that are mostly off-screen (a second monitor, a narrow screen);
    // the window still opens at the browser's own position then.
    const window = await chrome.windows.create({url, focused: true, ...placement})
      .catch(() => chrome.windows.create({url, focused: true}));
    tab = window.tabs[0];
  }
  if (GROUPS) {
    const groupId = await chrome.tabs.group({tabIds: [tab.id], ...(tabs[0]?.groupId > -1
      ? {groupId: tabs[0].groupId} : {createProperties: {windowId: tab.windowId}})});
    await chrome.tabGroups.update(groupId, {title: agent === 'WebAgent' ? agent : `WebAgent · ${agent}`, color: 'purple'});
    await session.set('group', groupId);
  } else {
    await session.set('group', OWN);
  }
  if (confined) await session.set('confinedTabs', [...await session.get('confinedTabs') || [], tab.id]);
  await session.set('tabs', [...all.map(t => t.id), tab.id]);
  // A tab another owner's agent opened never becomes the current tab of the person's own agents.
  if (!confined) await session.set('current', tab.id);
  return tab;
}

// ---- A sign-in the person makes in an agent tab (sign-ins.js) -----------------------------

// The address and state of each agent tab, as the browser has them, for what its page tells.
const where = new Map();
const signIns = createSignInCards({
  async ask(call, body) {
    const link = await local.get('link');
    if (!link) throw new Error('not linked');
    const response = await api(link, '/sign-in', {...body, call});
    return {status: response.status, body: await response.json().catch(() => null)};
  },
  show: (tabId, card) => { driver.overlay(tabId, 'signInCard', card).catch(() => {}); },
  stop: tabId => { driver.overlay(tabId, 'signInWatch', false).catch(() => {}); },
  say: (tabId, text) => { driver.overlay(tabId, 'said', text).catch(() => {}); },
  consent: mayStore,
});

// In Firefox nothing tells whether a page covers or imitates the card, so each Save is asked again in a window of
// the extension, which no page can touch. From there Firefox also asks, once, whether the extension may send a
// login. Versions that cannot ask never offer to save one.
const LOGIN = {data_collection: ['authenticationInfo']};
const canStore = async () => driver.name !== 'Firefox' || 'data_collection' in await chrome.permissions.getAll();
async function mayStore(login) {
  if (driver.name !== 'Firefox') return true;
  if (!await canStore()) return false;
  return confirmLink({store: true, ...login});
}

const WEB = /^https?:/;
// As pageWorld, for the address just read: a second look could meet the tab between two pages.
const siteFits = (tabId, tab) => {
  const rules = tabRules.get(tabId);
  return !!rules && siteAllowed(tab.url, rules.sites, rules.blocked) && !consentRefusal(tab.url, rules.sites, rules.consent);
};

// While the person has control: whether the page of `tabId` is watched for a sign-in. Never in a private
// window, in a draft check, or where the last action's agent may not be; the server decides the rest.
async function watchSignIn(tabId) {
  const rules = tabRules.get(tabId);
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  // Between two pages a tab has no web address for a moment: that is not leaving the website.
  if (tab && !WEB.test(tab.url || '') && tab.status !== 'complete') return;
  const may = tab && WEB.test(tab.url || '') && !tab.incognito && rules?.call && await session.get('paused') && await isAgentTab(tabId) && !await drafts.has(tabId)
    && siteFits(tabId, tab) && await canStore().catch(() => false);
  if (!may) { signIns.drop(tabId); return; }
  where.set(tabId, {url: tab.url, loaded: tab.status === 'complete'});
  if (!await signIns.arm(tabId, tab.url, rules.call) || !await session.get('paused')) return;
  // A new page starts without knowing whose it is and that the person has control.
  for (const [method, value] of [['agent', rules.look], ['user', true], ['signInWatch', true]]) {
    await driver.overlay(tabId, method, value).catch(() => {});
    // Handed back meanwhile, which a busy page may hear of first.
    if (!await session.get('paused')) { await driver.overlay(tabId, 'user', false).catch(() => {}); return; }
  }
}

async function signInSignal(tabId, message) {
  if (!await session.get('paused') || !await isAgentTab(tabId)) return;
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  if (tab && !WEB.test(tab.url || '') && tab.status !== 'complete') return;
  if (!tab || !siteFits(tabId, tab)) { signIns.drop(tabId); return; }
  where.set(tabId, {url: tab.url, loaded: tab.status === 'complete'});
  await signIns.hear(tabId, message, () => where.get(tabId)?.url || '', tab.status === 'complete');
}

// The overlay's signal from an agent tab: the user took over, or handed control back.
async function userSignal(tabId, payload) {
  if (String(payload).startsWith('sign-in:')) {
    let message = null;
    try { message = JSON.parse(payload.slice('sign-in:'.length)); } catch { return; }
    await signInSignal(tabId, message);
    return;
  }
  if (!['took-over', 'resume'].includes(payload) || !await isAgentTab(tabId)) return;
  await setPaused(payload === 'took-over');
}

async function setPaused(paused) {
  if (paused) dropCandidates();
  else signIns.clear();
  // Paused first, so no further input goes out; then the page settings are put back.
  await session.set('paused', paused);
  // Marked before anything waits, so an action finishing meanwhile cannot keep its setting.
  if (paused) await markAll('the person took over');
  // The page settings are put back at once, each tab on its own and never waited for here, so neither
  // a command nor a page too busy to answer holds up the take-over or the other tabs (0.18.1).
  if (paused) undoAll('the person took over').catch(() => {});
  // All tabs at once: one stuck on a dialog (Firefox) or a long script must not hold back the others,
  // and the person's answer waits at most REPAINT_WAIT_MS for the bars.
  await Promise.race([sleep(REPAINT_WAIT_MS), Promise.all((await agentTabs()).filter(tab => driver.attached(tab.id))
    .map(tab => driver.overlay(tab.id, 'user', paused).catch(() => {})))]);
  if (paused) for (const tab of await agentTabs()) watchSignIn(tab.id).catch(() => {});
}


// Draws the overlay as the working agent. A new page starts with the plain overlay, so this
// runs before and after each action, and never on a page the overlay does not belong on.
async function dress(tabId, look) {
  if (!driver.attached(tabId) || !await showsOverlay(tabId)) return;
  await driver.overlay(tabId, 'agent', look).catch(() => {});
  const on = (await session.get('emulation') || {})[tabId];
  settingLabel(tabId, emulationLabel(on?.state));
}

// ---- browser_test's page settings (0.18.0, Chrome only) ----------------------------------
// One record per agent tab in session storage: the settings now on and when the agent last used
// the tab. One undo puts the tab back as it was before the first setting. Undone at a take-over,
// when the tab leaves the agent's sites or tabs, after EMULATION_IDLE_MS without an action, when
// the link goes, and by Chrome itself when the debugger detaches. The next result says why.
const EMULATION_IDLE_MS = 5 * 60 * 1000;
const REPAINT_WAIT_MS = 1000;

// The bar's setting label, never waited for by an undo or a setting (0.18.1): calls queue per tab, so a
// late "Putting the page back" cannot land after the empty label; each waits at most REPAINT_WAIT_MS
// before the next is sent (the page runs them in the order sent, also when busy).
const barLabels = new Map();
function settingLabel(tabId, text) {
  const next = (barLabels.get(tabId) || Promise.resolve())
    .then(() => Promise.race([driver.overlay(tabId, 'setting', text).catch(() => {}), sleep(REPAINT_WAIT_MS)]));
  barLabels.set(tabId, next);
  next.then(() => { if (barLabels.get(tabId) === next) barLabels.delete(tabId); });
}
// A record marked `undo` (with why) stays until the page is put back: a failed undo is tried again at
// the next sweep and the next action. A tab that is closed or no longer attached counts as put back
// (Chrome drops the settings at detach). Each step reads the records afresh, so two undos at once, or
// an undo during a setting, never write over each other.
const emulationRecords = async () => await session.get('emulation') || {};
// One change at a time: each read and its write run in turn, so no change writes over another.
let recordQueue = Promise.resolve();
function changeRecord(tabId, change) {
  const turn = recordQueue.then(async () => {
    const all = await emulationRecords();
    const next = change(all[tabId] ? {...all[tabId]} : null);
    if (next) all[tabId] = next; else delete all[tabId];
    await session.set('emulation', all);
    return next;
  });
  recordQueue = turn.catch(() => {});
  return turn;
}
// One clear per tab at a time: a second undo meanwhile joins the one under way (0.18.1).
const clearing = new Map();
// At most one quick retry per tab, dropped once the record is put back or the tab closes.
const retryTimers = new Map();
function dropRetry(tabId) {
  clearTimeout(retryTimers.get(tabId));
  retryTimers.delete(tabId);
}
function undoEmulation(tabId, why, retry = false) {
  if (clearing.has(tabId)) return clearing.get(tabId);
  const run = undoOnce(tabId, why, retry).finally(() => clearing.delete(tabId));
  clearing.set(tabId, run);
  return run;
}
async function undoOnce(tabId, why, retry) {
  // The quick retry acts only on a record still marked for undo, never on a newer setting.
  const marked = await changeRecord(tabId, rec => rec && (retry && !rec.undo ? rec : {...rec, undo: rec.undo || why}));
  if (!marked) return true;
  if (retry && !marked.undo) return true;
  // Until the page is back the bar says so, never that it is back.
  settingLabel(tabId, 'Putting the page back');
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  let failed = null;
  // Not asked whether the tab is attached: after a restart the extension's list is empty while Chrome
  // may still hold the debugger and the settings. Only Chrome's own "not attached" counts as put back.
  if (tab && driver.emulate) {
    await driver.emulate(tabId, null).catch(error => {
      if (error?.detached) return;
      failed = String(error.message || error).slice(0, 200);
      // A page too busy to take the clear (a long script) usually frees up soon: one retry after the
      // limit, before the 30 s sweep; the sweep and the next action keep retrying after that. A retry
      // never starts another timer.
      if (error?.timedOut && !retry && !retryTimers.has(tabId)) {
        retryTimers.set(tabId, setTimeout(() => {
          retryTimers.delete(tabId);
          undoEmulation(tabId, why, true).catch(() => {});
        }, RETRY_AFTER_MS));
      }
    });
  }
  if (failed) {
    await changeRecord(tabId, rec => rec && {...rec, failed});
    return false;
  }
  await changeRecord(tabId, () => null);
  dropRetry(tabId);
  if (tab) {
    settingLabel(tabId, '');
    await session.set('undone', {...await session.get('undone') || {}, [tabId]: marked.undo});
  }
  return true;
}
async function markAll(why) {
  for (const tabId of Object.keys(await emulationRecords())) await changeRecord(Number(tabId), rec => rec && {...rec, undo: rec.undo || why});
}
// Every tab at once: one whose commands do not answer does not hold up the others.
async function undoAll(why) {
  await Promise.all(Object.keys(await emulationRecords()).map(tabId => undoEmulation(Number(tabId), why)));
}
// Once per new background (0.18.1), before its first action: settings left by an earlier background
// are put back, in the agent's tabs and any other (there only our own settings are cleared).
let restarted = null;
function sweepAfterRestart() {
  restarted ??= (async () => {
    const left = Object.keys(await emulationRecords());
    await Promise.all(left.map(tabId => undoEmulation(Number(tabId), 'the extension restarted')));
  })().catch(() => {});
  return restarted;
}
const RESTART_WAIT_MS = 5000;
const SWEEP_WAIT_MS = 5000;
const RETRY_AFTER_MS = 5000;
const afterRestart = () => Promise.race([sweepAfterRestart(), sleep(RESTART_WAIT_MS)]);
async function sweepEmulation() {
  // The restart sweep goes first, so what an earlier background left is undone under its own reason.
  await sweepAfterRestart();
  const own = (await agentTabs()).map(t => t.id);
  for (const [id, rec] of Object.entries(await emulationRecords())) {
    const tabId = Number(id);
    if (rec.undo) await undoEmulation(tabId, rec.undo);
    else if (!own.includes(tabId)) await undoEmulation(tabId, 'the tab is no longer the agent\'s');
    else if (!driver.attached(tabId)) await undoEmulation(tabId, 'the browser let go of the tab');
    // A setting still marked as being made after a minute was cut off (the background stopped).
    else if (rec.pending && Date.now() - rec.at > 60000) await undoEmulation(tabId, 'a setting did not finish');
    else if (!rec.pending && Date.now() - rec.at > EMULATION_IDLE_MS) await undoEmulation(tabId, 'the agent left it unused for 5 minutes');
  }
}
// What the next result of the tab says about its page settings: why they were put back, or that
// putting them back keeps failing. `forget` drops the reason once a result carrying it went out.
async function settingsNote(tabId) {
  const why = (await session.get('undone') || {})[tabId];
  const rec = (await emulationRecords())[tabId];
  const note = {};
  if (why) note.settings_undone = why;
  if (rec?.undo && rec.failed) note.settings_not_undone = `${rec.undo}, but putting the page back failed (${rec.failed}); it is tried again, or reload or close the tab`;
  return note;
}
async function forgetUndone(tabId) {
  const undone = await session.get('undone') || {};
  if (tabId in undone) { delete undone[tabId]; await session.set('undone', undone); }
}

// Dialogs the extension answered in this tab since the last result, the page's text only from a
// site this call may use (shownDialogs). Firefox's are asked for only where its scripts may be.
async function answeredDialogs(tabId, rules) {
  if (driver.name === 'Firefox' && !await showsOverlay(tabId)) return [];
  return shownDialogs(await driver.takeDialogs(tabId), rules);
}

// The tab after an action; one that has left the list shows only its host.
async function page(tabId, rules) {
  await dress(tabId, rules.look);
  const shown = describeTab(await ownTab(tabId), await context(rules));
  const dialogs = await answeredDialogs(tabId, rules);
  if (dialogs.length) shown.dialogs = dialogs;
  return shown;
}

// A click that would not reach the control is refused before any input. The names come from
// probe.js as a role or tag only, no page text.
// What the refusal says the agent did not do, per action.
const NOT_DONE = {click: 'click it', hover: 'point at it', wheel: 'turn the wheel there', touch: 'tap it', pinch: 'pinch there'};
async function refuseUnreachable(tabId, target, action = 'click') {
  // probe.js and driver-cdp.js give this for a control in a frame drawn scaled or turned.
  const scaled = target.covered === 'a frame drawn at another size';
  const why = target.hidden ? 'The control has no visible size'
    : target.inner ? `The ${action === 'touch' ? 'tap' : 'click'} would press ${target.inner} inside the control instead`
      : scaled ? 'The control is inside a frame the page draws at another size or turned, where its points cannot be aimed at'
        : target.covered ? `The control is covered by ${target.covered} at every visible point` : null;
  if (!why) return;
  await sleep(400);
  await driver.overlay(tabId, 'box', null).catch(() => {});
  throw failure(`${why}, so the agent did not ${NOT_DONE[action] || NOT_DONE.click}; `
    + (target.inner ? 'read the page and choose that control or another one'
      : scaled ? 'use another control, or open the frame\'s own address if it is on the list' : 'close or scroll away what covers it, then read the page again'));
}

async function refusePinchPath(tab, target, scale, rules) {
  const refuse = async message => { await driver.overlay(tab.id, 'box', null).catch(() => {}); throw failure(message); };
  const at = target || await driver.middle(tab.id);
  const reach = pinchReach(scale);
  const {x: midX, y: midY} = await driver.middle(tab.id);
  if (at.y - reach < 0 || at.y + reach > midY * 2 || at.x < 0 || at.x > midX * 2) {
    await refuse(`A pinch at scale ${scale} moves the fingers ${reach} px up and down, past the edge of the window; use a scale nearer 1, or scroll so there is room`);
  }
  const r = target?.rect;
  if (r && (at.y - reach < r.y || at.y + reach > r.y + r.height)) {
    await refuse(`A pinch at scale ${scale} moves the fingers ${reach} px up and down, outside the control (${Math.round(r.height)} px high); use a scale nearer 1, or pinch the page without a ref`);
  }
  const here = await ownTab(tab.id);
  for (const point of pinchPath(at, scale)) {
    // The bar makes way for the whole path once, so every point is checked against the same layout.
    const intoFrame = frameRefusal(await driver.frameAt(tab.id, null, point, 'pinch', pinchWay(at, scale)), here.url, rules.sites, 'pinch', rules.blocked);
    if (intoFrame) await refuse(intoFrame);
  }
}

async function pointAt(tabId, ref, caption, clicking = false) {
  // `clicking`: true for a click, or the action's name for another input aimed as one.
  const target = await driver.point(tabId, ref);
  await driver.overlay(tabId, 'box', target.rect);
  // Only a click goes where it is aimed; typing and keys go to the focused control.
  if (clicking) await refuseUnreachable(tabId, target, clicking === true ? 'click' : clicking);
  await driver.overlay(tabId, 'caption', caption);
  // A target without a point (covered, hidden) still gets the pointer at its box's centre.
  const r = target.rect || {x: 0, y: 0, width: 0, height: 0};
  await driver.overlay(tabId, 'move', target.x ?? r.x + r.width / 2, target.y ?? r.y + r.height / 2);
  await sleep(400);
  return target;
}

async function key(tabId, name) {
  await driver.overlay(tabId, 'expect', 600);
  await driver.key(tabId, name);
}

// ---- Waiting for the page after an action -----------------------------------------------

// probe.js runs only where the overlay may (an agent tab on an http(s) page off the app's and
// private hosts): a redirect to such a page is not injected into or watched.
async function settleAfter(tabId) {
  return settleByChange({
    changes: async () => await showsOverlay(tabId) ? driver.changes(tabId) : null,
    watch: () => driver.watch(tabId),
    allowed: () => showsOverlay(tabId),
    loaded: async () => (await chrome.tabs.get(tabId)).status === 'complete',
  });
}

// The tab's controls as the agent last saw them, for changeSummary (null: never read).
const seen = tabId => labels.has(tabId) ? [...labels.get(tabId)] : null;
const lastQuiet = new Map();

async function afterAction(tabId, rules, before, what, typing = false) {
  const settled = await settleAfter(tabId);
  let result = await page(tabId, rules);
  let after = {controls: null, url: result.url, title: result.title};
  // Only a tab the agent may still act on is read again, and the read counts only if the tab is
  // still on that same allowed address afterwards (as the read action checks). Otherwise the
  // result shows the tab as page() does, host only when it left the list.
  if (!result.not_allowed) {
    try {
      const {names} = await driver.read(tabId, {blocked: tabRules.get(tabId)?.blocked || []});
      const again = await page(tabId, rules);
      // Each page() call takes the dialogs answered since the last; none is dropped.
      const dialogs = [...result.dialogs || [], ...again.dialogs || []];
      if (!again.not_allowed && again.url === result.url) {
        labels.set(tabId, names);
        after = {...after, controls: [...names]};
        if (dialogs.length) result = {...result, dialogs};
      } else {
        result = dialogs.length ? {...again, dialogs} : again;
        after = {controls: null, url: again.url, title: again.title};
      }
    } catch { /* the page is between documents: the summary keeps the address and title */ }
  }
  if (result.not_allowed) after = {controls: null, url: null, title: null, host: result.host};
  const changes = changeSummary(before, after, settled);
  const opened = await newTabs(rules);
  acting = null;
  // Typed text changes a value, not the DOM: typed_into already says it arrived. A new tab is a
  // change too.
  if (typing || opened.length) delete changes.no_visible_change;
  if (changes.no_visible_change) {
    if (lastQuiet.get(tabId) === what) changes.repeated = 'This is the same action as the last one, which also showed no visible change';
    lastQuiet.set(tabId, what);
  } else {
    lastQuiet.delete(tabId);
  }
  return {...result, changes, ...(opened.length ? {new_tabs: opened} : {})};
}

// ---- Screenshot (0.12.0) ---------------------------------------------------------------

// What a picture may show: frames on the sites this call may use and was agreed to; everything
// else, and every secret field, is covered first (overlay.js mask).
function shotRules(rules) {
  const {sites: all, consent} = rules;
  // Where any site is allowed the person agreed to websites by name: those are what may show.
  const sites = !Array.isArray(consent) ? all : all.includes(ANY_SITE) ? consent : all.filter(site => consent.includes(site));
  return {sites, blocked: rules.blocked};
}

// The server refuses a result over 200 KB of JSON, so the image's base64 stays under 180,000
// bytes: first made at most 1280 px wide, then JPEG, then smaller. Never stored here.
const SHOT_MAX = 180000;
const SHOT_STEPS = [[1280, 'image/png'], [1280, 'image/jpeg', 0.8], [1280, 'image/jpeg', 0.6], [960, 'image/jpeg', 0.6], [640, 'image/jpeg', 0.6]];

async function toBase64(blob) {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let binary = '';
  for (let at = 0; at < bytes.length; at += 0x8000) binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(binary);
}

async function fitImage(data) {
  const bitmap = await createImageBitmap(new Blob([Uint8Array.from(atob(data), c => c.charCodeAt(0))], {type: 'image/png'}));
  try {
    const {width, height} = bitmap;
    if (data.length <= SHOT_MAX && width <= SHOT_STEPS[0][0]) return {image: data, mime: 'image/png', width, height};
    for (const [most, type, quality] of SHOT_STEPS) {
      const scale = Math.min(1, most / width), w = Math.max(1, Math.round(width * scale)), h = Math.max(1, Math.round(height * scale));
      const canvas = new OffscreenCanvas(w, h), paint = canvas.getContext('2d');
      if (type === 'image/jpeg') { paint.fillStyle = '#fff'; paint.fillRect(0, 0, w, h); }
      paint.drawImage(bitmap, 0, 0, w, h);
      const image = await toBase64(await canvas.convertToBlob({type, quality}));
      if (image.length <= SHOT_MAX) return {image, mime: type, width: w, height: h};
    }
  } finally {
    bitmap.close();
  }
  throw failure('The picture of the page is too large to send even when made smaller; read the page instead', 'no_picture');
}

// Chrome names a window's shown tab, not the tab whose page called window.open, as a new tab's
// opener (tested), so a tab the page opens is tied to this action only if the tab acted on is
// shown. Done before any aim: showing a tab can resize it and fire visibilitychange, and the aim
// must stay the last thing before the input. Chrome only: Firefox names the right opener, and on
// Android, where every tab shares one window, this would pull the agent's tab over the person's.
async function showTab(tab) {
  if (driver.name !== 'Chrome' || tab.active) return;
  await chrome.tabs.update(tab.id, {active: true}).catch(() => {});
  await driver.settle(tab.id);
}

async function startWatch(tabId, rules) {
  acting = {id: crypto.randomUUID(), tab: tabId, chat: rules.chat || null,
    rules: {sites: rules.sites, blocked: rules.blocked, consent: rules.consent, confined: rules.confined === true}};
  const tab = await chrome.tabs.get(tabId);
  if (await showsOverlay(tabId)) await driver.watch(tabId).catch(() => {});
  return {controls: seen(tabId), url: tab.url, title: tab.title};
}

// ---- Reading ----------------------------------------------------------------------------

const NOT_STARTED = 'The new page has not started to show yet; read it again in a moment';
// Whether `to` is `from` with only another #part: the browser keeps the document then.
function sameDocument(from, to) {
  try {
    const a = new URL(from), b = new URL(to);
    return a.hash !== b.hash && a.origin + a.pathname + a.search === b.origin + b.pathname + b.search;
  } catch { return false; }
}
const STILL_LOADING = 'The page is still loading and shows nothing yet; read it again in a moment';
// A result from a page that had not finished loading says so (settle.js settleLoad stopped early
// or gave up): what it shows may still change.
const loading = (result, loaded) => loaded === true ? result
  : {...result, still_loading: 'The tab is still loading; this is what the page showed so far, and it may still change or be replaced'};

const labels = new Map();

async function read(tabId, offset = 0) {
  const {lines, names} = await driver.read(tabId, {blocked: tabRules.get(tabId)?.blocked || []});
  labels.set(tabId, names);
  const text = lines.join('\n');
  const part = text.slice(offset, offset + READ_LIMIT);
  const next = offset + READ_LIMIT < text.length ? offset + READ_LIMIT : null;
  const tab = await chrome.tabs.get(tabId);
  return {tab: tabId, url: tab.url, title: tab.title, text: part, next_offset: next};
}

// ---- wait_for -----------------------------------------------------------------------------

// Waits until a text shows (or is gone) in what a read would return, or a ref of the latest read
// does (or is gone). A read leaves out frames whose site is not allowed, so their text never
// satisfies the wait or reaches the result. The latest read's refs are kept as they are: the
// agent reads again to act on what appeared. A navigation, a dialog or a take-over ends the wait
// with that fact; running out of time is a refusal that says what was waited for.
export const WAIT_DEFAULT_MS = 5000, WAIT_MAX_MS = 15000, WAIT_EVERY_MS = 300;
const squash = text => String(text).replace(/\s+/g, ' ').trim().toLowerCase();
async function waitFor(tab, args, rules, overlay) {
  const byText = typeof args.text === 'string' && args.text.trim() !== '';
  if (byText === (args.ref != null)) throw failure('wait_for needs exactly one of text or ref', 'arguments');
  const limit = Math.min(WAIT_MAX_MS, Math.max(0, Number.isFinite(args.timeout_ms) ? args.timeout_ms : WAIT_DEFAULT_MS));
  const gone = args.gone === true;
  const what = byText ? `the text "${args.text}"` : `ref ${args.ref} (${labels.get(tab.id)?.get(args.ref)})`;
  await overlay('caption', `Waiting for ${what}${gone ? ' to go' : ''}`);
  const from = await driver.documentId(tab.id).catch(() => undefined);
  const needle = byText ? squash(args.text) : null;
  const start = Date.now();
  // Whether a dialog was open when the wait began: one that opens later shows only itself, so
  // what is behind it would look gone.
  let dialogAtStart;
  for (;;) {
    await refuseIfTaken();
    await guard(tab.id, 'wait_for', rules);
    const doc = await driver.documentId(tab.id).catch(() => undefined);
    if (from !== undefined && doc !== undefined && doc !== from) {
      // Where it went is in the page fields (an address off the list shows only its host); the
      // tab's address read before the change may still be the page left.
      return {...await page(tab.id, rules), met: false, navigated: true, waited_ms: Date.now() - start,
        note: 'The tab moved to another page while waiting; read it to see where it is'};
    }
    const dialogs = await answeredDialogs(tab.id, rules);
    if (dialogs.length) {
      return {...await page(tab.id, rules), met: false, dialogs, waited_ms: Date.now() - start,
        note: 'The page showed a dialog while waiting'};
    }
    const shown = await driver.read(tab.id, {peek: true, blocked: tabRules.get(tab.id)?.blocked || []}).catch(() => null);
    if (shown) {
      const present = byText ? pageWords(shown.lines).includes(needle) : shown.names.has(args.ref);
      const dialog = shown.lines.some(line => line.startsWith(MODAL_LINE));
      dialogAtStart ??= dialog;
      if (present && !gone) return {...await page(tab.id, rules), met: true, waited_ms: Date.now() - start};
      if (!present && gone && dialog && !dialogAtStart) {
        return {...await page(tab.id, rules), met: false, dialog_opened: true, waited_ms: Date.now() - start,
          note: 'A dialog opened over the page while waiting; what was waited for may still be behind it. Read the page'};
      }
      if (!present && gone) return {...await page(tab.id, rules), met: true, waited_ms: Date.now() - start};
    }
    if (Date.now() - start >= limit) {
      throw failure(`Waited ${Math.round(limit / 100) / 10} s; ${what} ${gone ? 'is still on the page' : 'did not appear'}. Read the page to see what it shows`, 'not_appeared');
    }
    await new Promise(resolve => setTimeout(resolve, WAIT_EVERY_MS));
  }
}

// ---- Actions ----------------------------------------------------------------------------

// browser_test in the person's own browser (0.18.0). Reads answer as the server browser's do
// (crates/modules/worker/src/browser/scripts.rs); settings change only this agent tab.
async function testAction(tab, action, args, rules, still, overlay) {
  const before = await still();
  const note = result => {
    if (result?.refused) throw failure(result.refused);
    return result;
  };
  if (action === 'pixels') {
    await overlay('caption', 'Checking colours on the page');
    let points = args.points;
    if (!points) {
      const at = await driver.test(tab.id, 'center', [args.selector]);
      if (at.refused) throw failure(at.refused);
      if (at.missing) throw failure('No rendered element matches the selector', 'arguments');
      points = [at];
    }
    await showTab(tab);
    const taken = await driver.shot(tab.id, shotRules(rules));
    if (taken.refused) throw failure(`No colours were read: ${taken.refused}; try again`, 'no_picture');
    const after = await still();
    if (after.url !== before.url) throw failure('The page changed while the colours were read; try again', 'changed');
    const view = await driver.test(tab.id, 'viewport', []);
    const bitmap = await createImageBitmap(new Blob([Uint8Array.from(atob(taken.data), c => c.charCodeAt(0))], {type: 'image/png'}));
    try {
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height), paint = canvas.getContext('2d');
      paint.drawImage(bitmap, 0, 0);
      const rgba = (x, y) => [...paint.getImageData(Math.min(x, bitmap.width - 1), Math.min(y, bitmap.height - 1), 1, 1).data];
      return note({pixels: samplePixels(points, view.scale || 1, taken.masks, rgba, '#8a8a8a', view), masked_color: '#8a8a8a'});
    } finally { bitmap.close(); }
  }
  if (TEST_READS.has(action)) {
    await overlay('caption', {measure: 'Measuring the page', performance: 'Reading load times', mutations: 'Watching the page change', animations: 'Listing animations'}[action]);
    const call = {measure: [args.selector || 'button,a,input,select,textarea,[role=button]', 20, args.offset || 0, args.styles === true],
      performance: [], mutations: [args.selector || '', args.duration_ms || 1000, 20], animations: [args.selector || '', 20]}[action];
    const result = await driver.test(tab.id, action, call);
    // Nothing of a page that left the site meanwhile is returned.
    const after = await still();
    if (after.url !== before.url) throw failure('The page changed meanwhile; try again', 'changed');
    return note(result);
  }
  // Settings: Chrome only (testRefusal), never while the person has control (refuseIfTaken). The record
  // is written before the first command, so a take-over or an undo meanwhile always finds it; after
  // the commands the tab is checked again, and anything amiss puts the page back before answering.
  const current = (await emulationRecords())[tab.id];
  if (current?.undo) throw failure(`The page settings of this tab are still being put back (${current.undo}); try again in a moment`, 'setting');
  const next = nextEmulation(current?.state, action, args);
  if (next?.refused) throw failure(next.refused, 'arguments');
  await overlay('caption', {screen_size: 'Changing the page size', keyboard: args.height ? 'Opening the on-screen keyboard' : 'Closing the on-screen keyboard', display_preferences: 'Changing display preferences'}[action]);
  await changeRecord(tab.id, () => ({state: next, at: Date.now(), pending: true}));
  let problem = null;
  try {
    await driver.emulate(tab.id, next ? emulationOf(next) : null);
  } catch (error) {
    problem = error?.timedOut ? 'a page setting command did not answer in 5 s' : `the setting failed partway (${String(error.message || error).slice(0, 160)})`;
  }
  if (!problem && await session.get('paused')) problem = 'the person took over';
  if (!problem) {
    const rec = (await emulationRecords())[tab.id];
    if (!rec || rec.undo) problem = rec?.undo || (await session.get('undone') || {})[tab.id] || 'the page settings were put back meanwhile';
  }
  if (!problem) {
    try { await still(); } catch (error) { problem = String(error.message || error).slice(0, 200); }
  }
  // The last write keeps only a record still there and not marked to be undone; otherwise an undo
  // landed during the checks above, and the setting is not kept either.
  if (!problem) {
    let gone = null;
    const kept = await changeRecord(tab.id, rec => {
      if (!rec || rec.undo) { gone = rec?.undo || true; return rec; }
      return next ? {...rec, pending: false, at: Date.now()} : null;
    });
    if (gone) problem = gone !== true ? gone : (await session.get('undone') || {})[tab.id] || 'the page settings were put back meanwhile';
    else if (next && !kept) problem = (await session.get('undone') || {})[tab.id] || 'the page settings were put back meanwhile';
  }
  if (problem) {
    // Written again in case an undo meanwhile already removed it, then undone (the commands may have
    // landed after that undo).
    await changeRecord(tab.id, rec => ({...(rec || {state: next, at: Date.now()}), undo: rec?.undo || problem}));
    const back = await undoEmulation(tab.id, problem);
    await forgetUndone(tab.id);
    throw failure(`The setting was not kept: ${problem}; ${back ? 'the page is back as it was' : 'putting the page back failed and is tried again'}`, 'setting', true);
  }
  await driver.overlay(tab.id, 'setting', emulationLabel(next)).catch(() => {});
  const shown = await driver.test(tab.id, 'viewport', []);
  const result = {viewport: shown, undo: 'undone when the person takes over, the tab leaves the agent\'s sites, after 5 minutes unused, or when the link goes'};
  if (action === 'screen_size') Object.assign(result, {screen_size: args.preset, navigate_required: true});
  if (action === 'keyboard') Object.assign(result, {keyboard_height: next.keyboard});
  if (action === 'display_preferences') Object.assign(result, {color_scheme: next?.media?.color_scheme || 'default', reduced_motion: next?.media?.reduced_motion || 'default'});
  return result;
}

// Draft checks that are over or idle: their tabs are closed (they were opened for the check only). One
// the person uses or moved out of the agent's tabs stays, with its request rules.
async function endDrafts() {
  if (await session.get('paused')) return;
  for (const tabId of await drafts.over()) {
    if (!await isAgentTab(tabId)) continue;
    await driver.detach(tabId).catch(() => {});
    await chrome.tabs.remove(tabId).catch(() => {});
    await letGo(tabId, GONE.draft);
    await drafts.drop(tabId);
  }
}

// Where a call runs while its agent checks a draft: `rules` for the draft's tab when it is about that
// tab, and that tab (`tab`, none yet when one must be opened). Null for any other call.
async function draftCall(args, rules) {
  const {action} = args;
  if (!rules.draft || action === 'tabs') return null;
  const leads = ['open', 'navigate'].includes(action);
  const to = leads && inDraft(args.url, rules.draft);
  const at = action === 'open' ? null : await currentTab(args.tab, rules).catch(error => {
    if (to && args.tab == null) return null;
    throw error;
  });
  const known = at && (await drafts.all())[at.id];
  if (!to && !known) return null;
  if (!DRAFT_ACTIONS.has(action)) throw failure(LOOK_ONLY, 'draft');
  if (leads && !to) throw failure('This tab is for the draft check only; use open for another website', 'draft');
  // What an earlier check, or another agent's, left on the page is not this one's.
  if (!leads && action !== 'close' && known.cookie !== rules.draft.cookie) throw failure('This tab still shows an earlier draft check; navigate to the page again', 'draft');
  return {tab: known ? at : null, rules: draftRules(rules)};
}

// `acting` is cleared however an action ends, a failed input or refusal included, so no later tab
// the person opens counts as the agent's.
async function act(args, rules) {
  running += 1;
  noteTab = null;
  try {
    const output = await actIn(args, rules);
    // Every result of a tab says when its page settings were put back (browser_test), whatever the
    // action; the reason is forgotten only once a result carrying it goes out.
    if (noteTab != null && output && typeof output === 'object' && !Array.isArray(output)) {
      const note = await settingsNote(noteTab);
      if (Object.keys(note).length) {
        if (note.settings_undone) await forgetUndone(noteTab);
        return {...output, ...note};
      }
    }
    return output;
  } finally {
    acting = null;
    running -= 1;
  }
}
// Actions under way: the idle undo waits for them (sweepEmulation). noteTab: the tab the action
// acted in, for the page-settings note on its result.
let running = 0, noteTab = null;

// A page that did not load (the browser shows its own error page) is said to be so, not read
// as the site or reported as still loading. The driver gives the reason. Only for a tab whose
// page a result may show (describeTab's own test: on the list, agreed to, not leaving for
// another address): any other is refused by guard() as before, showing only its host (a title
// or address there may hold a sign-in code).
async function refuseIfFailed(tabId, rules) {
  const tab = await ownTab(tabId).catch(() => null);
  if (!tab || tabRefusal('read', tab, await context(rules)) !== null) return;
  const reason = await driver.loadError(tabId).catch(() => null);
  if (reason) throw failure(`The page in tab ${tabId} cannot be used: ${reason}. Check the address, or navigate there again in a moment`, 'not_loaded');
}

// The person may take over while an action waits for a page; nothing from it is returned then.
async function refuseIfTaken() {
  if (await session.get('paused')) {
    throw failure('The user took over this browser window. Wait until they hand control back, then read the page again.', 'taken_over');
  }
}

async function actIn(args, rules) {
  const {action} = args;
  // Refused before anything happens in a tab: an action this version does not know (a newer
  // server's), and what this browser or these arguments cannot do.
  if (!ACTIONS.has(action)) throw failure(`Unknown action ${action}: this extension (version ${VERSION}) does not know it; it needs updating`, 'arguments');
  await afterRestart();
  const badTest = TEST_READS.has(action) || TEST_SETTINGS.has(action) || action === 'preview' ? testRefusal(action, args, driver.name) : null;
  if (badTest) throw failure(badTest, 'arguments');
  // Settings idle too long are undone before the next action looks at the tab.
  // Bounded: an undo stuck in another tab ends within the commands' 5 s limits anyway.
  await Promise.race([sweepEmulation().catch(() => {}), sleep(SWEEP_WAIT_MS)]);
  // describe's target and nonce, and an input's `expect` (B4), before anything happens in a tab.
  const badArgs = action === 'describe' ? describeRefusal(args) : expectRefusal(args.expect, action);
  if (badArgs) throw failure(badArgs, 'arguments');
  if (action === 'pinch' && !driver.pinch) throw failure(`${driver.name} gives extensions no two-finger gestures, so pinch is not available here`, 'arguments');
  if (action === 'touch' && args.ref == null) throw failure('touch needs a ref from the latest read', 'arguments');
  if (action === 'pinch' && !(Number(args.scale) >= 0.25 && Number(args.scale) <= 4)) {
    throw failure('pinch needs scale between 0.25 (fingers together, zoom out) and 4 (apart, zoom in)', 'arguments');
  }
  await refuseIfTaken();
  const check = await draftCall(args, rules);
  if (check) {
    rules = check.rules;
    // Always a tab of its own, and its request rules before the app is asked for anything.
    const tab = check.tab || await openTab('about:blank', rules.look.name);
    await drafts.put(tab.id, rules.draft);
    args = {...args, tab: tab.id, ...(action === 'open' ? {action: 'navigate'} : {})};
    return actInTab(args, rules);
  }
  if (action === 'tabs') {
    const current = await session.get('current');
    const ctx = await context(rules);
    const avoid = await avoided(rules);
    const own = (await agentTabs()).filter(t => !avoid.includes(t.id));
    return {tabs: own.map(t => ({...describeTab(t, ctx), current: t.id === current}))};
  }
  if ((action === 'open' || action === 'navigate') && !siteAllowed(args.url, rules.sites, rules.blocked)) {
    throw failure(`${args.url} is not on this agent's site list, or is an address the agent never opens`, 'site');
  }
  const unagreed = (action === 'open' || action === 'navigate') && consentRefusal(args.url, rules.sites, rules.consent);
  if (unagreed) throw failure(unagreed, 'not_agreed');
  if (action === 'open') {
    const tab = await openTab(args.url, rules.look.name, rules.confined);
    rememberRules(tab.id, rules);
    await driver.attach(tab.id, await overlayBlocked(tab.id));
    const loaded = await driver.settle(tab.id);
    await refuseIfTaken();
    if (loaded === 'old') throw failure(NOT_STARTED, 'not_started');
    await refuseIfFailed(tab.id, rules);
    // A redirect to a forbidden host lets go of the tab and says so.
    await guard(tab.id, 'navigate', rules);
    return loading(await page(tab.id, rules), loaded);
  }
  return actInTab(args, rules);
}

async function actInTab(args, rules) {
  const {action} = args;
  // Checked at every action against where the tab is now; navigate's target was checked
  // above, so it may also lead off a page that left the list.
  const current = await currentTab(args.tab, rules);
  // Every action but navigate and close needs a page that loaded (the error page answers nothing).
  if (action !== 'navigate' && action !== 'close') await refuseIfFailed(current.id, rules);
  const tab = await guard(current.id, action, rules);
  if (args.expect && args.expect.tab !== tab.id) throw failure(`expect is for tab ${args.expect.tab}, not tab ${tab.id}; describe in this tab first`, 'arguments');
  if (action === 'close') {
    await driver.detach(tab.id);
    effects.mark();
    await chrome.tabs.remove(tab.id);
    await letGo(tab.id);
    return {closed: tab.id};
  }
  rememberRules(tab.id, rules);
  // Any action keeps the tab's page settings in use (sweepEmulation).
  await changeRecord(tab.id, rec => rec && {...rec, at: Date.now()});
  noteTab = tab.id;
  // Before each input: the page may have moved since the check above, and the person may have
  // taken over (during the pointer animation, between typed chunks): nothing more is sent then.
  const still = async () => { await refuseIfTaken(); return guard(tab.id, action, rules); };
  const overlay = (...call) => driver.overlay(tab.id, ...call);
  await driver.attach(tab.id, await overlayBlocked(tab.id));
  await dress(tab.id, rules.look);
  // Real input to a tab in the background may hang or do nothing in Chrome.
  if (['click', 'type', 'press', 'hover', 'wheel', 'scroll', 'screenshot', 'touch', 'pinch'].includes(action)) await showTab(tab);
  // A take-over while the tab came to the front: the person's bar stays.
  await refuseIfTaken();
  // Navigate also leads away from a page the extension's scripts do not run on (about:blank),
  // where the overlay cannot be shown.
  const shown = action === 'navigate' ? promise => promise.catch(() => {}) : promise => promise;
  await shown(overlay('user', false));
  if (action === 'navigate') {
    await shown(overlay('caption', 'Opening ' + args.url));
    const here = await still();
    // The page being left is never reported as the new one (settle.js settleLoad): its id is
    // taken first, except for an address on the same page (#part), which keeps its document.
    const samePage = sameDocument(here.url, args.url);
    const from = samePage ? undefined : await driver.documentId(tab.id).catch(() => undefined);
    await driver.navigate(tab.id, args.url);
    const loaded = await driver.settle(tab.id, from);
    await refuseIfTaken();
    if (loaded === 'old') throw failure(NOT_STARTED, 'not_started');
    await refuseIfFailed(tab.id, rules);
    return loading(await page(tab.id, rules), loaded);
  }
  if (action === 'read') {
    await overlay('caption', 'Reading the page');
    // A page still loading is waited for (settle.js settleLoad), never read as an empty page.
    const loaded = await driver.settle(tab.id);
    await refuseIfTaken();
    // The page may have failed while it was waited for.
    if (loaded !== 'old') await refuseIfFailed(tab.id, rules);
    const before = await still();
    // Still the page being left (a click led to a slow server): nothing of it is returned.
    const text = loaded === 'old' ? {text: ''} : await read(tab.id, args.offset || 0);
    if (loaded !== true && !text.text.trim()) {
      // Firefox cannot close a dialog the page showed before dialogs.js ran; the page is then held.
      throw failure(STILL_LOADING + (driver.name === 'Firefox'
        ? '; in Firefox it may instead show a dialog the extension cannot close: if it still shows nothing, ask the person to close any dialog in that tab' : ''), 'not_started');
    }
    // A page that moved during the read is not returned: it may be somewhere else now.
    const after = await still();
    if (after.url !== before.url) throw failure('The page changed while it was read; read again', 'changed');
    const dialogs = await answeredDialogs(tab.id, rules);
    return loading(dialogs.length ? {...text, dialogs} : text, loaded);
  }
  if (action === 'screenshot') {
    await overlay('caption', 'Taking a picture of the page');
    const loaded = await driver.settle(tab.id);
    if (loaded !== 'old') await refuseIfFailed(tab.id, rules);
    const before = await still();
    const taken = await driver.shot(tab.id, shotRules(rules));
    if (taken.refused) throw failure(`No picture was taken: ${taken.refused}; read the page instead, or try again`, 'no_picture');
    // The picture is dropped when the person took over or the page left the site meanwhile.
    const after = await still();
    if (after.url !== before.url) throw failure('The page changed while the picture was taken; try again', 'changed');
    return {...await fitImage(taken.data), covered: taken.covered, url: after.url.slice(0, 2048), title: (after.title || '').slice(0, 300), tab: tab.id};
  }
  if (TEST_READS.has(action) || TEST_SETTINGS.has(action)) return testAction(tab, action, args, rules, still, overlay);
  // A ref names a control of the agent's latest read of this tab, and nothing else: an older
  // read's ref may name another element now (Chrome reuses node ids across pages).
  const fromRead = ref => {
    if (ref != null && !labels.get(tab.id)?.has(ref)) throw failure(`ref ${ref} is not on the page as last read; read again`, 'changed');
  };
  if (action === 'describe') {
    const {target} = args;
    fromRead(target.ref);
    // Covered as the input would find it: probe.js aims at the control as a click does.
    let covered = false;
    if (target.ref != null) {
      const aimed = await driver.point(tab.id, target.ref);
      covered = !!(aimed.covered || aimed.hidden);
    }
    const here = await still();
    const found = await driver.describe(tab.id, target, args.nonce, {tab: tab.id, top: here.url, covered});
    return {...found, tab: tab.id};
  }
  // A bound input (B4, `expect` from describe): checked last before the input, then guarded
  // through all its events (driver bind/unbind); without `expect` the input goes as before.
  const bindTo = async target => {
    if (!args.expect) return;
    const here = await still();
    await driver.bind(tab.id, target, args.expect, {tab: tab.id, top: here.url});
  };
  const unbound = async () => {
    if (!args.expect) return {};
    const ended = await driver.unbind(tab.id);
    if (ended === 'person') throw failure('The user took over this browser window. Wait until they hand control back, then read the page again.', 'taken_over');
    if (ended === 'pressed') throw failure(INPUT_PRESSED, 'changed');
    if (ended !== 'done') throw failure(INPUT_CHANGED, 'changed');
    return {answer: 'done'};
  };
  if (args.ref != null && !labels.get(tab.id)?.has(args.ref)) {
    throw failure(`ref ${args.ref} is not on the page as last read; read again`, 'changed');
  }
  const label = labels.get(tab.id)?.get(args.ref) || 'the page';
  if (action === 'click') {
    await pointAt(tab.id, args.ref, 'Clicking ' + label, true);
    await overlay('expect', 800);
    // Aimed again right before the input: the page may have moved during the pointer animation.
    const target = await driver.point(tab.id, args.ref);
    await refuseUnreachable(tab.id, target);
    const here = await still();
    // Checked before any input reaches the page (D6).
    const intoFrame = frameRefusal(await driver.frameAt(tab.id, args.ref, target), here.url, rules.sites, 'click', rules.blocked);
    if (intoFrame) { await overlay('box', null).catch(() => {}); throw failure(intoFrame); }
    const before = await startWatch(tab.id, rules);
    let answer;
    try {
      await bindTo({ref: args.ref});
      await driver.click(tab.id, args.ref, target);
      answer = await unbound();
    } catch (error) {
      throw passOn(error);
    } finally {
      if (args.expect) await driver.unbind(tab.id).catch(() => {});
    }
    await overlay('ripple', target.x, target.y).catch(() => {});
    return {...await afterAction(tab.id, rules, before, `click ${args.ref}`), clicked: label, ...answer};
  }
  if (action === 'type') {
    await pointAt(tab.id, args.ref, 'Typing into ' + label);
    // A bound input is checked before the focus too, so a target that changed is refused untouched;
    // the binding is let go of on every way out.
    let secret, before;
    try {
      await bindTo({ref: args.ref});
      // The driver focuses the control, selects what is there to replace it, and says whether
      // it is a password field (checked out of the page scripts' reach).
      secret = await driver.prepareType(tab.id, args.ref, args.clear !== false);
      before = await startWatch(tab.id, rules);
    } catch (error) {
      if (args.expect) await driver.unbind(tab.id).catch(() => {});
      throw error;
    }
    let typed = '', answer;
    try {
      await bindTo({ref: args.ref});
      // A few characters at a time, so the user can follow the typing.
      for (const chunk of args.text.match(/[\s\S]{1,4}/g) || []) {
        await overlay('expect', 400);
        await still();
        await driver.insertText(tab.id, chunk);
        typed += chunk;
        await overlay('caption', `Typing into ${label}: ` + (secret ? '•'.repeat(typed.length) : typed).slice(-60));
        await sleep(25);
      }
      if (args.submit) { await still(); await key(tab.id, 'Enter'); }
      answer = await unbound();
    } catch (error) {
      throw passOn(error);
    } finally {
      if (args.expect) await driver.unbind(tab.id).catch(() => {});
    }
    await overlay('box', null);
    return {...await afterAction(tab.id, rules, before, `type ${args.ref} ${args.submit === true}`, true),
      typed_into: label, submitted: args.submit === true, ...answer};
  }
  if (action === 'press') {
    let before;
    try {
      if (args.ref != null) {
        await pointAt(tab.id, args.ref, `Pressing ${args.key} on ${label}`);
        await bindTo({ref: args.ref});
        await driver.focus(tab.id, args.ref);
      } else {
        await overlay('caption', 'Pressing ' + args.key);
      }
      await still();
      before = await startWatch(tab.id, rules);
    } catch (error) {
      if (args.expect) await driver.unbind(tab.id).catch(() => {});
      throw error;
    }
    let answer;
    try {
      await bindTo(args.ref != null ? {ref: args.ref} : {focused: true});
      await key(tab.id, args.key);
      answer = await unbound();
    } catch (error) {
      throw passOn(error);
    } finally {
      if (args.expect) await driver.unbind(tab.id).catch(() => {});
    }
    return {...await afterAction(tab.id, rules, before, `press ${args.ref} ${args.key}`), pressed: args.key, ...answer};
  }
  if (action === 'wait_for') return waitFor(tab, args, rules, overlay);
  if (['hover', 'wheel', 'touch', 'pinch'].includes(action)) {
    const dx = Number(args.dx) || 0, dy = Number(args.dy) || 0;
    if (action === 'hover' && args.ref == null) throw failure('hover needs a ref from the latest read', 'arguments');
    if (action === 'wheel' && !dx && !dy) throw failure('wheel needs dx or dy (pixels)', 'arguments');
    let target = null;
    if (args.ref != null) {
      await pointAt(tab.id, args.ref, {hover: 'Pointing at ', wheel: 'Scrolling ', touch: 'Tapping ', pinch: 'Pinching '}[action] + label, action);
      // Aimed again right before the input, and checked as a click is (D6).
      target = await driver.point(tab.id, args.ref);
      await refuseUnreachable(tab.id, target, action);
      const here = await still();
      const intoFrame = frameRefusal(await driver.frameAt(tab.id, args.ref, target, action), here.url, rules.sites, action, rules.blocked);
      if (intoFrame) { await overlay('box', null).catch(() => {}); throw failure(intoFrame); }
    } else {
      await overlay('caption', action === 'pinch' ? 'Pinching' : 'Scrolling');
      const here = await still();
      // A real wheel at the middle of the window (Chrome) may land in another site's frame there.
      const at = await driver.middle(tab.id);
      const intoFrame = at && frameRefusal(await driver.frameAt(tab.id, null, at, action), here.url, rules.sites, action, rules.blocked);
      if (intoFrame) throw failure(intoFrame);
    }
    // A pinch's fingers move up and down from where it is aimed (pinchPath): the whole path stays in
    // the window, inside the control when there is one, and in no other site's frame.
    if (action === 'pinch') {
      await refusePinchPath(tab, target, Number(args.scale), rules);
      // The path check takes many calls: a take-over or a page that moved meanwhile stops the pinch.
      await still();
    }
    await overlay('expect', 800);
    const before = await startWatch(tab.id, rules);
    let done, answer;
    try {
      if (action === 'touch') await bindTo({ref: args.ref});
      done = action === 'hover' ? await driver.hover(tab.id, args.ref, target)
        : action === 'touch' ? await driver.touch(tab.id, args.ref, target)
          : action === 'pinch' ? await driver.pinch(tab.id, args.ref, target, Number(args.scale))
            : await driver.wheel(tab.id, args.ref, target, dx, dy);
      if (action === 'touch') answer = await unbound();
    } catch (error) {
      throw passOn(error);
    } finally {
      if (args.expect) await driver.unbind(tab.id).catch(() => {});
    }
    const result = {...await afterAction(tab.id, rules, before, `${action} ${args.ref}`), ...answer};
    if (action === 'touch') {
      result.tapped = label;
      if (done.handled) result.note = 'Firefox: the tap was page events, and the page handled the touch itself (it cancelled it), so no click followed';
      else if (done.synthetic) result.note = 'Firefox: the tap was page events (touch pointer events, then a click); pages that need real touch input may not respond';
    } else if (action === 'pinch') {
      result.pinched = args.ref == null ? 'the page' : label;
      result.scale = Number(args.scale);
    } else if (action === 'hover') {
      result.hovered = label;
      if (done.synthetic) result.note = 'Firefox: the pointer was moved with page events; menus that open on mouse events open, but CSS :hover styles do not show';
    } else {
      result.scroll_y = await driver.scrollY(tab.id).catch(() => undefined);
      if (done.cancelled) result.note = 'The page handled the wheel itself and stopped it; nothing was scrolled by the extension';
      else if (done.synthetic) result.note = 'Firefox: the wheel was a page event, which does not scroll by itself, so the extension scrolled the element under it';
    }
    return result;
  }
  if (action === 'scroll') {
    await overlay('caption', 'Scrolling');
    const here = await still();
    // A real wheel at the middle of the window (Chrome) may land in another site's frame there, as
    // wheel without a ref (0.14.0).
    const at = await driver.middle(tab.id);
    const intoFrame = at && frameRefusal(await driver.frameAt(tab.id, null, at, 'wheel'), here.url, rules.sites, 'wheel', rules.blocked);
    if (intoFrame) throw failure(intoFrame);
    await overlay('expect', 600);
    await still();
    const scrollY = await driver.scroll(tab.id, args.dy || 600);
    return {...await page(tab.id, rules), scroll_y: scrollY};
  }
  throw failure('Unknown action ' + action, 'arguments');
}
