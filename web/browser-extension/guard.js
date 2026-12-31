// The extension's own safety rules, kept free of Chrome APIs so node --test can check them.
// The server checks open and navigate addresses before queuing; these rules hold here anyway,
// at every action, against the tab's address at that moment (BROWSER-5).

// Every action this version knows (0.13.0): anything else is refused before the extension does
// anything in a tab, so a server that sends a newer action learns that at once.
export const ACTIONS = new Set(['tabs', 'open', 'navigate', 'close', 'read', 'screenshot', 'click', 'type', 'press',
  'wait_for', 'hover', 'wheel', 'scroll', 'touch', 'pinch']);

// The only DevTools Protocol commands the extension sends. Nothing here reads cookies or
// storage, attaches to other targets, or reaches browser-wide state.
export const COMMANDS = new Set([
  'Page.enable', 'Page.addScriptToEvaluateOnNewDocument', 'Page.navigate', 'Page.getFrameTree',
  'Page.createIsolatedWorld',
  'Runtime.enable', 'Runtime.addBinding', 'Runtime.evaluate', 'Runtime.callFunctionOn',
  'Accessibility.enable', 'Accessibility.getFullAXTree',
  'DOM.getDocument', 'DOM.scrollIntoViewIfNeeded', 'DOM.getBoxModel', 'DOM.focus', 'DOM.resolveNode',
  'DOM.getNodeForLocation', 'DOM.describeNode',
  'Input.dispatchMouseEvent', 'Input.dispatchKeyEvent', 'Input.insertText',
  // Touch and pinch (0.13.0): a tap and a two-finger pinch at a point aimed and checked as a click
  // is, in the agent's own tab. No touch emulation is switched on, so nothing stays changed after.
  'Input.dispatchTouchEvent', 'Input.synthesizePinchGesture',
  // Aiming inside a child frame (0.13.0): where the frame element shows its document.
  'DOM.getFrameOwner',
  // Screenshot (0.12.0): the visible part of the agent's own tab only, taken after the overlay
  // covered other sites' frames and secret fields and the cover was confirmed (driver-cdp.js shot).
  'Page.captureScreenshot',
  // Answers a dialog the page opened (driver-cdp.js does so only in an agent tab, never during
  // a take-over).
  'Page.handleJavaScriptDialog',
]);

// Name suffixes that only resolve inside a private network (as the server's list).
const PRIVATE_SUFFIXES = ['localhost', 'local', 'localdomain', 'internal', 'intranet', 'lan',
  'home.arpa', 'ts.net', 'tailscale.net'];

const related = (a, b) => a === b || a.endsWith('.' + b);

export function hostOf(url) {
  try { return new URL(url).hostname.toLowerCase().replace(/\.$/, ''); } catch { return ''; }
}

// Why the agent may never act on `host`, or null when only the site list decides. `blocked`
// holds the app's own hosts: from the queued call and from the address this extension is
// linked to.
export function forbiddenHost(host, blocked) {
  host = String(host || '').toLowerCase().replace(/\.$/, '');
  if (blocked.some(app => app && !app.startsWith(BLOCKED_MARK) && (related(host, app) || related(app, host)))) return "this app's own address";
  const last = host.split('.').at(-1);
  // The URL parser has already turned 0x7f.1 or 2130706433 into a dotted address.
  if (host.includes(':') || host.includes('[') || /^(\d|0x)/.test(last)) return 'an IP address';
  if (PRIVATE_SUFFIXES.some(suffix => related(host, suffix))) return 'a private-network address';
  return null;
}

// The start of the Chrome overlay script for a tab: it stops before showing anything on a page
// that is not http(s) or is on a forbidden host (forbiddenHost with the same `blocked`), as the
// overlay script runs again in every new document of the tab, wherever a page leads it. It also
// stops in child frames (Chrome runs a new-document script in every frame, 0.13.0): a frame's own
// overlay would take the agent's real click into that frame for the person's and take over.
export function overlayGate(blocked) {
  // Blocked-site entries never stop the overlay or the take-over watch (0.14.0).
  blocked = (blocked || []).filter(entry => !String(entry).startsWith(BLOCKED_MARK));
  const allowed = `!(${forbiddenHostIn.toString()})(location, ${JSON.stringify(blocked)}, ${JSON.stringify(PRIVATE_SUFFIXES)})`;
  return `if (window !== window.top) { if (${allowed}) (${frameWatch.toString()})(); } else if (${allowed}) `;
}

// The take-over watch of a child frame (Chrome, 0.13.0): no bar, only the person's trusted pointer,
// key and wheel input, reported with its time through the overlay world's own signal. The background
// (driver-cdp.js) drops a report whose time falls inside input the agent announced; any other one takes
// over as the bar's own watch does. FRAME_INPUT is the report's prefix.
export const FRAME_INPUT = 'frame-input:';
function frameWatch() {
  if (window.__webagentFrameWatch) return;
  window.__webagentFrameWatch = true;
  // When the input happened, not when the page got round to it (0.14.0): a busy page handles the
  // agent's input late. The event's stamp is on the page's monotonic clock, so it is turned into
  // wall time by how long ago it was, which a clock that drifted (after sleep) does not change.
  const report = event => {
    if (event.isTrusted) {
      try { window.__webagentUser?.('frame-input:' + Math.round(Date.now() - (performance.now() - event.timeStamp))); } catch {}
    }
  };
  for (const type of ['pointerdown', 'keydown', 'wheel']) window.addEventListener(type, report, true);
}

// Whether a child frame's input report is the person's: its time inside none of the windows the
// agent announced, each [from, until] (from: when the announcement was made; 0.14.0). A window's
// start matters: the person's input from before a later announcement is still the person's.
export function frameInputIsPerson(payload, windows) {
  if (typeof payload !== 'string' || !payload.startsWith(FRAME_INPUT)) return false;
  const at = Number(payload.slice(FRAME_INPUT.length));
  return Number.isFinite(at) && !agentWindow(at, windows);
}
// Whether `at` falls in one of the agent's announced windows (a few ms of rounding allowed).
export function agentWindow(at, windows) {
  return (windows || []).some(([from, until]) => at >= from - 5 && at <= until);
}
// Keeps the windows of the last 10 seconds, the newest added.
export function addWindow(windows, from, until, now = Date.now()) {
  return [...(windows || []).filter(([, end]) => end > now - 10000), [from, until]].slice(-20);
}
function forbiddenHostIn(where, blocked, suffixes) {
  if (!/^https?:$/.test(where.protocol)) return true;
  const host = String(where.hostname || '').toLowerCase().replace(/\.$/, '');
  const related = (a, b) => a === b || a.endsWith('.' + b);
  if (blocked.some(app => app && (related(host, app) || related(app, host)))) return true;
  const last = host.split('.').at(-1);
  if (host.includes(':') || host.includes('[') || /^(\d|0x)/.test(last)) return true;
  return suffixes.some(suffix => related(host, suffix));
}

// The agent's blocked sites (0.14.0, `blocked_sites` of each call): ride in `blocked` marked with
// BLOCKED_MARK, so every check that reads `blocked` sees them, but unlike the app's own hosts they
// close only the host itself and its subdomains, never a parent. Anything but an array of plain
// host names counts as none: it never changes `sites` or the app's own hosts.
export const BLOCKED_MARK = '=';
export function blockedSites(value) {
  if (!Array.isArray(value)) return [];
  return [...new Set(value.filter(entry => typeof entry === 'string')
    .map(entry => entry.trim().toLowerCase().replace(/\.$/, ''))
    .filter(entry => /^[a-z0-9_-]+(\.[a-z0-9_-]+)+$/.test(entry)))].map(entry => BLOCKED_MARK + entry);
}
export function blockedSite(host, blocked) {
  host = String(host || '').toLowerCase().replace(/\.$/, '');
  return !!host && blocked.some(entry => entry?.startsWith(BLOCKED_MARK) && related(host, entry.slice(BLOCKED_MARK.length)));
}

// The entry of `sites` that stands for every public website (0.16.0): the server sends it for an
// agent whose owner turned Unrestricted on. Consent is still given to each website by its name.
export const ANY_SITE = '*';

// Whether the agent may load `url`: http(s), on the list, not forbidden and not a blocked site.
export function siteAllowed(url, sites, blocked) {
  let parsed;
  try { parsed = new URL(url); } catch { return false; }
  if (!['http:', 'https:'].includes(parsed.protocol)) return false;
  const host = hostOf(url);
  if (forbiddenHost(host, blocked) || blockedSite(host, blocked)) return false;
  return sites.some(site => site === ANY_SITE || related(host, site));
}

// D3: everyone but the agent's owner, operators included, agrees to each listed site first. The
// server then sends `consent`, the entries they agreed to; null means the person owns the agent.
export function consentRefusal(url, sites, consent) {
  if (!Array.isArray(consent)) return null;
  const host = hostOf(url);
  const entry = sites.find(site => related(host, site));
  if (entry && consent.includes(entry)) return null;
  if (sites.includes(ANY_SITE) && host && consent.some(site => related(host, site))) return null;
  return `The user has not agreed to let this agent use ${entry || host} in their browser; they allow it under Manage account → Linked browsers`;
}

// D6: a click lands where it is aimed, so one aimed into a frame from another site than the tab's
// own would act on that site. Same site: the same host, or both under one entry of the site
// list. A frame without a web address (about:blank, srcdoc, data:) belongs to its page; a blob:
// address is judged by the origin inside it.
// How each aimed action names itself in these refusals.
const VERBS = {click: ['click', 'click'], hover: ['pointer', 'point'], wheel: ['wheel', 'scroll'], touch: ['tap', 'tap'],
  pinch: ['pinch', 'pinch']};
export function frameRefusal(frameUrl, tabUrl, sites, action = 'click', blocked = []) {
  const [noun, verb] = VERBS[action] || VERBS.click;
  const url = String(frameUrl || '').replace(/^blob:/i, '');
  if (!/^https?:/i.test(url)) return null;
  const frame = hostOf(url), tab = hostOf(tabUrl);
  if (blockedSite(frame, blocked)) {
    return `The ${noun} would land in a frame from ${frame}, a site this agent is blocked from; the agent does not ${verb} there`;
  }
  if (frame === tab) return null;
  const entry = host => sites.find(site => related(host, site));
  if (entry(tab) && entry(frame) === entry(tab)) return null;
  return `The ${noun} would land in a frame from ${frame}, another site than this tab's ${tab}; the agent does not ${verb} inside other sites' frames`;
}

// The refusal for `action` on `tab` as it is now, or null. A tab on a forbidden host may only
// be closed; a tab off the list may also be navigated (to a checked address); a tab outside
// the agent's own group is not the agent's; a site the user has not agreed to (D3) is refused like
// one off the list. `pendingUrl` counts too: a page that is leaving is judged by where it goes.
export function tabRefusal(action, tab, {sites, blocked, group, consent = null}) {
  if (group == null || tab.groupId !== group) {
    return 'This tab is not one of the WebAgent tabs, so the agent does not act on it; open a new tab';
  }
  if (action === 'close') return null;
  const urls = [tab.url, tab.pendingUrl].filter(Boolean);
  if (!urls.length) return 'The agent tab has no address yet; read it again in a moment';
  for (const url of urls) {
    const host = hostOf(url);
    const reason = /^https?:/.test(url) ? forbiddenHost(host, blocked) : null;
    if (reason) return `The agent tab is on ${host}, ${reason}; the agent never acts there and may only close the tab`;
    // Like a site off the list: the tab may still be taken to another address.
    if (action !== 'navigate' && /^https?:/.test(url) && blockedSite(host, blocked)) {
      return `The agent tab is on ${host}, a site this agent is blocked from; it may only be closed or taken to another address`;
    }
    if (action !== 'navigate' && !siteAllowed(url, sites, blocked)) {
      return `The agent tab is on ${host || url}, which is not on this agent's site list`;
    }
    const unagreed = action !== 'navigate' && consentRefusal(url, sites, consent);
    if (unagreed) return unagreed;
  }
  return null;
}

// What `tabs` and action results show of a tab: a tab the agent may not act on shows only its
// host, not its title or full address.
export function describeTab(tab, context) {
  const shown = tabRefusal('read', tab, context) === null;
  return shown ? {tab: tab.id, url: tab.url, title: tab.title}
    : {tab: tab.id, host: hostOf(tab.url), not_allowed: true};
}

// Which agent tab an action works in. `wanted` is the tab the call names (or null), `current`
// the extension's current tab, `avoid` the tabs another owner's agents opened in this browser
// run (the extension's own record, applied to the person's own agents only), so the two sets stay apart:
// such a tab is never picked by number or by default. Null when there is none to use.
export function pickTab(tabs, wanted, current, avoid = []) {
  const usable = tabs.filter(tab => !avoid.includes(tab.id));
  if (wanted != null) return usable.find(tab => tab.id === wanted) || null;
  return usable.find(tab => tab.id === current) || usable.at(-1) || null;
}

// What a page that a click, typing or key in an agent tab opened in a new tab becomes (A2):
// 'wait' while it has no web address yet (a popup starts at about:blank), 'adopt' when the agent
// may act there (on the list, not forbidden, agreed to), otherwise 'leave': the tab stays open as
// the person's (it may be their sign-in or payment window) and only its host is reported.
export function newTabVerdict(url, {sites, blocked, consent = null}) {
  if (!/^https?:/i.test(String(url || ''))) return /^(about:blank)?$/.test(String(url || '')) ? 'wait' : 'leave';
  if (!siteAllowed(url, sites, blocked)) return 'leave';
  return consentRefusal(url, sites, consent) ? 'leave' : 'adopt';
}

// How the extension answers a page dialog in an agent tab outside a take-over: an alert is
// closed; a confirm or prompt is cancelled (accepting one waits for the risky-click check); a
// "leave this page?" question is answered by staying. The text is the page's, kept short.
export const DIALOG_TEXT_LIMIT = 300;
export function dialogAnswer(type, message, url = '') {
  const answer = type === 'alert' ? {accept: true, answered: 'closed'}
    : type === 'beforeunload' ? {accept: false, answered: 'stayed on the page',
      note: 'The page asked whether to leave it; the agent never agrees, so it stayed. To go elsewhere, open the address in a new tab, or ask the person'}
      : {accept: false, answered: 'cancelled'};
  return {accept: answer.accept,
    record: {type, text: String(message || '').slice(0, DIALOG_TEXT_LIMIT), answered: answer.answered,
      ...(answer.note ? {note: answer.note} : {}), host: hostOf(url)}};
}

// The dialogs a result shows: the page's text only for a dialog from a site this call may use (a
// tab may have passed through another site since), otherwise the kind and answer only. The host
// is the extension's own bookkeeping and is not shown.
export function shownDialogs(records, {sites, blocked, consent = null}) {
  return records.map(({host, ...record}) => {
    const url = 'https://' + (host || 'invalid.invalid') + '/';
    const readable = host && siteAllowed(url, sites, blocked) && !consentRefusal(url, sites, consent);
    return readable ? record : {type: record.type, answered: record.answered, ...(record.note ? {note: record.note} : {})};
  });
}

// At the background's start (0.13.0): when this code's own version differs from the manifest on
// disk, the files were replaced while the browser kept running the old code (Chrome keeps an
// unpacked extension's scripts until it is reloaded). Reload once, remembered per manifest
// version in `store`, so it can never loop; if they still differ the built-in version is what the
// server sees, and it says the extension is out of date. Never while the person has taken over
// (`paused()`): a reload empties session storage and would hand control back to the agent, so it
// waits for a later start. True when it reloads.
export async function reloadForUpdate(built, onDisk, store, reload, paused = async () => false) {
  if (built === onDisk) return false;
  if (await store.get('reloaded_for') === onDisk) return false;
  if (await paused()) return false;
  await store.set('reloaded_for', onDisk);
  reload();
  return true;
}

// `fn` wrapped so that only one run is ever under way: a call while one runs returns at once. The
// flag is set before anything is awaited, so calls in the same moment cannot both start (two
// polling loops would each take a call and act in the agent's tabs at the same time).
// `.running()` tells whether a run is under way.
export function exclusive(fn) {
  let running = false;
  const wrapped = async (...args) => {
    if (running) return undefined;
    running = true;
    try {
      return await fn(...args);
    } finally {
      running = false;
    }
  };
  wrapped.running = () => running;
  return wrapped;
}

// The area a pinch's fingers cover (pinchPath), for the bar to make way for as a whole (0.14.0).
export function pinchWay({x, y}, scale) {
  const reach = pinchReach(scale);
  return {x: x - 20, y: y - reach, width: 40, height: 2 * reach};
}
// How far each finger of a Chrome pinch moves from its anchor, straight up and down
// (Input.synthesizePinchGesture with touch fingers, 0.13.0). Measured in Chrome 159 at 1280x800
// and 390x844: 265 px at scale 0.25, 140 at 0.5, 155 at 2, 310 at 4; this is a little more.
export function pinchReach(scale) {
  return Math.ceil(80 * Math.max(scale, 1 / scale)) + 10;
}

// The points a pinch's fingers pass through, every 40 px of its path, the anchor included.
export function pinchPath({x, y}, scale) {
  const reach = pinchReach(scale);
  const points = [];
  for (let dy = -reach; dy < reach; dy += 40) points.push({x, y: y + dy});
  points.push({x, y: y + reach});
  return points;
}

// Whether an action may have changed something (#810, 0.15.0). started=false only when proven: the
// call is the one under way and nothing that can leave an effect was sent for it yet. The mark is
// set BEFORE the command goes out, so a timeout, detach or crash during the send counts as started.
// Anything unknown (another call, no call) counts as started.
export function effectTracker() {
  let current = null, marked = true;
  return {
    begin(id) { current = id; marked = false; },
    mark() { marked = true; },
    started(id) { return id !== current || marked; },
    end() { current = null; marked = true; },
  };
}
// DevTools commands that leave no effect on the page or the tab (reads, the agent's own bar and
// overlay world, aiming). Any other command counts as an effect (#810). Runtime calls that change a
// field (prepareType's select, a drop-down's value) mark themselves before they are sent.
export const NO_EFFECT_COMMANDS = new Set(['Accessibility.enable', 'Accessibility.getFullAXTree',
  'DOM.describeNode', 'DOM.getBoxModel', 'DOM.getDocument', 'DOM.getFrameOwner', 'DOM.getNodeForLocation',
  'DOM.resolveNode', 'DOM.scrollIntoViewIfNeeded', 'Page.addScriptToEvaluateOnNewDocument', 'Page.captureScreenshot',
  'Page.createIsolatedWorld', 'Page.enable', 'Page.getFrameTree', 'Runtime.addBinding', 'Runtime.callFunctionOn',
  'Runtime.enable', 'Runtime.evaluate']);
