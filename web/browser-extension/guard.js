// The extension's own safety rules, kept free of Chrome APIs so node --test can check them.
// The server checks open and navigate addresses before queuing; these rules hold here anyway,
// at every action, against the tab's address at that moment (BROWSER-5).

// Every action this version knows (0.13.0): anything else is refused before the extension does
// anything in a tab, so a server that sends a newer action learns that at once.
export const ACTIONS = new Set(['tabs', 'open', 'navigate', 'close', 'read', 'screenshot', 'click', 'type', 'press',
  'wait_for', 'hover', 'wheel', 'scroll', 'touch', 'pinch', 'describe',
  // browser_test (0.18.0): read-only in both browsers, the page settings in Chrome only.
  'measure', 'pixels', 'performance', 'mutations', 'animations', 'screen_size', 'keyboard', 'display_preferences', 'preview']);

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
  // Page settings for browser_test (0.18.0), in the agent's own tab only: a phone, tablet or desktop size
  // with touch, the on-screen keyboard as a shorter screen, and dark mode or reduced motion. Each is
  // undone at a take-over, when the tab leaves the site, after 5 idle minutes, when the link goes, and
  // by Chrome itself when the debugger detaches (core.js undoEmulation).
  'Emulation.setDeviceMetricsOverride', 'Emulation.clearDeviceMetricsOverride', 'Emulation.setTouchEmulationEnabled',
  'Emulation.setEmulatedMedia',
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
  return `if (${allowed}) (${inputGuard.toString()})();\n`
    + `if (window !== window.top) { if (${allowed}) (${frameWatch.toString()})(); } else if (${allowed}) `;
}

// A bound input's refusals (B4, 0.17.0). The server reads the answer from the result's `answer`
// (core.js): `changed` describes and decides again; `not_armed` is never sent unguarded, so the
// person does it themselves. Both start with their answer, as page.js (Firefox) gives them.
export const INPUT_CHANGED = 'changed: the target is not the element described, or the page around it changed; nothing more was sent. Describe it again';
export const INPUT_PRESSED = 'changed: the press reached the control and the page changed under it, so the rest was not let through; read the page to see what it opened';
export const INPUT_GUARD_LOST = 'not_armed: the guard of this input ended partway through it, so the rest was not sent; part of it went, so read the page to see what it did';
export const INPUT_NOT_ARMED = 'not_armed: the input cannot be guarded here (a frame of another process, a closed part of the page, or a page without the extension\'s script); nothing was sent. Ask the person to do it themselves';
// The answer a failed input's message gives, if any.
export const inputAnswer = message => /^(changed|not_armed): /.exec(String(message || ''))?.[1] ?? null;

// describe's arguments (B4): a target ({ref}, {x, y} in window pixels, {focused: true} or
// {dialog: true}) and the server's nonce for the digests. Null when they are fine.
const NONCE = /^[A-Za-z0-9_-]{16,128}$/;
export const NO_DIALOG = 'No dialog is open: this extension answers page dialogs itself (an alert is closed, confirm and prompt are cancelled, "leave this page?" is declined), so there is none to describe';
export function describeRefusal({target, nonce} = {}) {
  if (typeof nonce !== 'string' || !NONCE.test(nonce)) return 'describe needs a nonce: 16 to 128 letters, digits, - or _';
  if (!target || typeof target !== 'object') return 'describe needs a target: {ref}, {x, y}, {focused: true} or {dialog: true}';
  if (target.dialog === true) return NO_DIALOG;
  if (target.ref != null) return Number.isSafeInteger(target.ref) ? null : 'describe target ref must be a ref from the latest read';
  if (target.focused === true) return null;
  if (Number.isFinite(target.x) && Number.isFinite(target.y)) return null;
  return 'describe needs a target: {ref}, {x, y}, {focused: true} or {dialog: true}';
}

// An input's `expect` (B4): the digest describe gave, its nonce, the tab and the input's kind
// (the action's own name). Null when there is none or it is fine; the tab is checked once known.
export const BOUND_ACTIONS = new Set(['click', 'touch', 'press', 'type']);
export function expectRefusal(expect, action) {
  if (expect == null) return null;
  if (!BOUND_ACTIONS.has(action)) return `expect is only taken by click, touch, press and type, not ${action}`;
  if (typeof expect !== 'object' || typeof expect.nonce !== 'string' || !NONCE.test(expect.nonce)
    || typeof expect.digest !== 'string' || !/^[0-9a-f]{64}$/.test(expect.digest) || !Number.isSafeInteger(expect.tab)) {
    return 'expect needs digest (64 hex digits), nonce and tab from describe';
  }
  if (expect.kind !== action) return `expect is for a ${String(expect.kind).slice(0, 20)} input, not ${action}`;
  if (expect.with_nearby != null && typeof expect.with_nearby !== 'boolean') return 'expect.with_nearby must be true or false';
  return null;
}

// The input guard (B4, 0.17.0), in the overlay world of every frame the overlay script reaches, from
// the start of each document loaded after the tab was attached. Its capture listeners on window come
// before the page's own scripts. Armed by the extension for one input bound to a described element
// (describe.js keeps it by nonce, with the element the input really activates), it judges every
// event of that input; one it refuses is cancelled before the page sees it (preventDefault,
// stopImmediatePropagation), with every later event of the input, which then ends as `changed`:
// - pointer, mouse, touch and click: for the element, inside it, one of its labels, or (a label) its
//   control. Clicks the browser makes itself are allowed: the form's default button during the
//   agent's Enter, and a radio of the same group during an arrow key;
// - a key: for the element or the focused element; its keyup and keypress wherever focus went;
// - beforeinput: where typed text lands, the element itself;
// - submit: the element's own form. change and input follow from the others (a field left behind
//   fires change on blur) and are not judged by their target;
// - the element's plain digest (describe.js, without nearby) is computed again at the first press,
//   the first key, every click, and a submit no earlier event of the input checked, so a link whose
//   address changes on hover is refused.
// Each event is judged by when it happened (event.timeStamp): the agent's input falls in the window
// the extension opens before each event it sends (`ms`). An event late from a busy page is still
// judged by the window it falls in, after that window closed too. Any other trusted event is the
// person's own: never cancelled, it ends the guard (they take over, as the bar's watch sees). Events
// the page makes itself (not trusted) are not input and pass. Unarmed after `ms` with nothing sent.
export function inputGuard(ms = 2000, types = ['pointerdown', 'mousedown', 'touchstart', 'pointerup', 'mouseup', 'touchend',
  'click', 'keydown', 'keypress', 'beforeinput', 'input', 'keyup', 'submit', 'change'], win = window) {
  if (win.__webagentArm) return;
  const PRESS = new Set(['pointerdown', 'mousedown', 'touchstart']);
  const POINTER = new Set([...PRESS, 'pointerup', 'mouseup', 'touchend', 'click']);
  // The newest input first; older ones are kept so late events of theirs are still judged by them.
  let inputs = [], timer = null;
  const ended = new Map();
  const current = () => inputs[0] && !inputs[0].ended ? inputs[0] : null;
  const end = (input, result) => {
    if (!input || input.ended) return;
    input.ended = result;
    ended.set(input.nonce, result);
    while (ended.size > 20) ended.delete(ended.keys().next().value);
    if (input === inputs[0]) clearTimeout(timer);
  };
  const schedule = () => {
    clearTimeout(timer);
    const input = current();
    if (!input) return;
    timer = setTimeout(() => { if (Date.now() >= input.until) end(input, input.blocked ? 'changed' : 'expired'); else schedule(); },
      Math.max(10, input.until - Date.now() + 5));
  };
  const within = (node, el) => { for (let n = node; n; n = n.parentNode || n.host) if (n === el) return true; return false; };
  const focused = doc => { let a = doc.activeElement; while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement; return a; };
  const unchanged = (input, addressOnly = false) => {
    const fresh = win.__webagentDescribe?.recheck(input.el.deref(), input.nonce, input.extra, false);
    if (!fresh?.same || fresh.address !== input.address) return false;
    if (addressOnly) return true;
    const ok = fresh.plain === input.digest;
    if (ok) input.checked = true;
    return ok;
  };
  const holds = (input, event) => {
    const el = input.el.deref();
    if (!el || !el.isConnected) return false;
    const type = event.type, target = event.composedPath?.()[0] || event.target;
    const form = el.form || el.closest?.('form') || null;
    if (type === 'change' || type === 'input') return true;
    // A page's click handler often renames its button ("Sending…") before the submit: its name and text
    // are checked again only when no earlier event of this input was; where it goes, always.
    if (type === 'submit') return !!form && target === form && unchanged(input, input.checked);
    if (POINTER.has(type)) {
      const ok = within(target, el) || [...(el.labels || [])].some(label => within(target, label))
        || (el.tagName === 'LABEL' && !!el.control && within(target, el.control))
        || (type === 'click' && input.enter && !!form && target === win.__webagentDescribe?.enterSubmit(el)?.button
          && win.__webagentDescribe.enterSubmit(el).submits)
        || (type === 'click' && input.arrow && el.type === 'radio' && target?.type === 'radio' && target.name === el.name && target.form === el.form);
      if (!ok) return false;
      if (type === 'click' || (PRESS.has(type) && !input.pressed)) {
        input.pressed = true;
        const ok = unchanged(input);
        if (ok && PRESS.has(type)) input.arrived = true;
        return ok;
      }
      return true;
    }
    if ((type === 'keyup' || type === 'keypress') && input.keys.has(event.code || event.key)) return true;
    const active = focused(el.ownerDocument);
    if (!within(target, el) && !(active && within(active, el))) return false;
    if (type === 'keydown') {
      if (!input.keyed && !unchanged(input)) return false;
      input.keyed = true;
      input.arrived = true;
      input.keys.add(event.code || event.key);
      if (event.key === 'Enter') input.enter = true;
      if (/^Arrow/.test(event.key || '')) input.arrow = true;
    }
    return true;
  };
  const judge = event => {
    if (!inputs.length || !event.isTrusted) return;
    const at = Date.now() - (performance.now() - event.timeStamp);
    const input = inputs.find(one => at >= one.from - 5 && at <= one.until + 5);
    if (!input) { const now = current(); end(now, 'person'); if (now) now.until = Math.min(now.until, Date.now()); return; }
    // An error while judging (a page that broke what the check reads) refuses the event, never lets it through.
    let held = false;
    if (!input.blocked) { try { held = holds(input, event); } catch { held = false; } }
    if (held) return;
    // Told at once as well: a click that leads to a new page takes this world with it.
    if (!input.blocked) { try { win.__webagentUser?.('guard-changed:' + input.nonce); } catch { /* no signal here */ } }
    input.blocked = true;
    event.preventDefault();
    event.stopImmediatePropagation();
  };
  for (const type of types) win.addEventListener(type, judge, true);
  Object.defineProperty(win, '__webagentArm', {value: Object.freeze({
    // Armed for the element described with `nonce`, whose plain digest is `digest` (`extra` as
    // describe had it); 'changed' when it is no longer on the page.
    arm(nonce, digest, extra, address) {
      const el = win.__webagentMarks?.get(nonce)?.deref();
      if (!el || !el.isConnected) return 'changed';
      // The input it replaces is over: its window closes now, so nothing later is judged by it.
      const old = current();
      end(old, 'replaced');
      if (old) old.until = Math.min(old.until, Date.now());
      const now = Date.now();
      inputs = [{nonce, el: new WeakRef(el), digest, extra, address, arrived: false, from: now, until: now + ms, blocked: false, ended: null,
        keys: new Set(), checked: false, pressed: false, keyed: false, enter: false, arrow: false}, ...inputs].slice(0, 3);
      schedule();
      return 'armed';
    },
    // Right before each event the extension sends: the window is pushed on. 'armed' or 'changed'
    // (an event was cancelled; the rest are cancelled too) means the guard is there; anything else
    // ('person', 'expired', 'not_armed') that it is not.
    push(nonce) {
      const input = inputs[0];
      if (!input || input.nonce !== nonce) return ended.get(nonce) || 'not_armed';
      // The person took over: the window opens again only for the release the driver still sends,
      // and done() closes it right after.
      if (input.ended === 'person') { input.until = Date.now() + ms; return 'person'; }
      if (input.ended) return input.ended;
      input.until = Math.max(input.until, Date.now() + ms);
      schedule();
      return input.blocked ? 'changed' : 'armed';
    },
    // After the input's last event: 'done', 'changed' or 'person', and disarmed. Its window closes
    // now: events stamped later are not this input's.
    done(nonce) {
      const input = inputs.find(one => one.nonce === nonce);
      if (!input) return ended.get(nonce) || 'not_armed';
      input.until = Math.min(input.until, Date.now());
      // 'pressed': refused after the press reached the element (a menu that opens on press).
      const result = input.blocked ? (input.arrived ? 'pressed' : 'changed') : input.ended === 'person' ? 'person' : 'done';
      end(input, result);
      return result;
    },
  })});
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

// Why a tab is no longer the agent's, and what the agent hears when it goes on in tab `id` (`named`:
// the call named it), or has no tab at all (`id` null). `gone` is [[tab, why]], the newest last.
export const GONE = {closed: 'it was closed, by the person or by the page itself',
  moved: 'the person took it out of the agent\'s tabs, so it is theirs now', draft: 'the draft check it was opened for is over'};
export function goneText(id, gone, named) {
  if (id == null) return 'No agent tab is open; use open first';
  const why = gone.findLast(([tab]) => tab === id)?.[1];
  if (named && !why) return `Tab ${id} is not an agent tab; call tabs`;
  return `Tab ${id}${named ? '' : ', where the agent last worked,'} is gone: ${why || 'it is no longer one of the agent\'s tabs'}. Nothing was done. Call tabs and name the tab to go on in, or open the address again`;
}

// The cause in a refusal of tabRefusal, as one word of failure() in core.js.
export const refusalKind = refusal => /^This tab is not one/.test(refusal) ? 'no_tab' : /^The user has not agreed/.test(refusal) ? 'not_agreed'
  : /has no address yet/.test(refusal) ? 'not_started' : 'site';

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

// ---- browser_test in the person's own browser (0.18.0) ----
export const TEST_READS = new Set(['measure', 'pixels', 'performance', 'mutations', 'animations']);
export const TEST_SETTINGS = new Set(['screen_size', 'keyboard', 'display_preferences']);
// The server browser's presets (crates/modules/worker/src/browser/mod.rs VIEWPORTS): width, height,
// scale, touch. The touch ones also use phone media queries.
export const SCREEN_PRESETS = {phone: [390, 844, 2, true], phone_small: [360, 640, 2, true], tablet: [768, 1024, 2, true],
  desktop: [1280, 900, 1, false], desktop_wide: [1440, 900, 1, false]};
const whole = (value, low, high) => Number.isSafeInteger(value) && value >= low && value <= high;
// Null when the arguments are fine; otherwise why not, before anything happens in a tab. The limits
// are the server tool's (browser_test.tool.json).
export function testRefusal(action, args, browser) {
  if (action === 'preview') return 'preview is not available in the person\'s own browser; open the page with browser_read instead';
  if (TEST_SETTINGS.has(action) && browser !== 'Chrome') {
    return `${browser} gives extensions no way to change the page size, touch or display preferences, so ${action} is not available here; ask the person to resize the window or switch dark mode themselves`;
  }
  if (args.selector != null && (typeof args.selector !== 'string' || !args.selector.trim() || args.selector.length > 500)) return 'selector must be a CSS selector of at most 500 characters';
  const unsafe = args.selector == null ? null : selectorRefusal(args.selector);
  if (unsafe) return unsafe;
  if (args.offset != null && !whole(args.offset, 0, 1000000)) return 'offset must be a whole number from 0 to 1000000';
  if (args.duration_ms != null && !whole(args.duration_ms, 100, 10000)) return 'duration_ms must be 100 to 10000';
  if (args.styles != null && typeof args.styles !== 'boolean') return 'styles must be true or false';
  if (action === 'pixels') {
    const points = args.points;
    if (points == null && args.selector == null) return 'pixels needs points or a selector';
    if (points != null && (!Array.isArray(points) || !points.length || points.length > 20
      || !points.every(p => p && whole(p.x, 0, 1599) && whole(p.y, 0, 1199)))) return 'points: 1 to 20 of {x: 0-1599, y: 0-1199}';
  }
  if (action === 'screen_size' && !Object.hasOwn(SCREEN_PRESETS, args.preset)) return `screen_size needs preset: ${Object.keys(SCREEN_PRESETS).join(', ')}`;
  if (action === 'keyboard' && !whole(args.height, 0, 600)) return 'keyboard needs height 0 to 600 (0 closes it)';
  if (action === 'display_preferences') {
    if (args.color_scheme == null && args.reduced_motion == null) return 'display_preferences needs color_scheme or reduced_motion';
    if (args.color_scheme != null && !['light', 'dark', 'default'].includes(args.color_scheme)) return 'color_scheme must be light, dark or default';
    if (args.reduced_motion != null && !['reduce', 'default'].includes(args.reduced_motion)) return 'reduced_motion must be reduce or default';
  }
  return null;
}
// Attributes a selector may compare: the rest may hold what results leave out (a field's value, a
// meta tag's content, an address), and matches or no matches would give it away letter by letter.
// Presence alone ([value]) says nothing of the text. Backslashes, comments and a "[" inside an attribute
// test are refused outright rather than parsed: each can hide a test from the scan below.
const SAFE_ATTRIBUTES = new Set(['id', 'class', 'name', 'type', 'role', 'data-testid', 'disabled', 'hidden', 'open']);
const SECRET_ARIA = new Set(['aria-label', 'aria-valuetext', 'aria-description']);
// States that say something of what a field holds (empty, valid against its pattern, in range, filled in).
const VALUE_STATES = /:(?:placeholder-shown|valid|invalid|user-valid|user-invalid|in-range|out-of-range|autofill|-webkit-autofill|blank)\b/i;
export function selectorRefusal(selector) {
  const text = String(selector);
  if (text.includes('\\') || text.includes('/*')) return 'the selector has a backslash or a comment, which this tool does not take; write a class that needs an escape as [class~="md:flex"]';
  if (VALUE_STATES.test(text)) return 'the selector tests what a field holds (:placeholder-shown, :valid and the like); select by tag, id, class or role instead';
  for (const [, inner] of text.matchAll(/\[([^\]]*)\]?/g)) {
    if (inner.includes('[')) return 'the selector has a "[" inside an attribute test; select by tag, id, class or role instead';
    const m = /^\s*(?:[\w*-]*\|)?([^\s~|^$*=\]]+)\s*([~|^$*]?=)?/.exec(inner);
    if (!m) return 'the selector has an attribute test this tool cannot check; select by tag, id, class or role instead';
    const name = m[1].toLowerCase();
    if (!m[2]) continue;
    if (SAFE_ATTRIBUTES.has(name) || (name.startsWith('aria-') && !SECRET_ARIA.has(name))) continue;
    return `the selector compares the ${name.slice(0, 40)} attribute, which may hold what results leave out; compare only id, class, name, type, role, data-testid, disabled, hidden, open or aria-* (not aria-label), or test presence only ([${name.slice(0, 40)}])`;
  }
  return null;
}
// The tab's page settings after one action; null state is the page as it was. Stacked settings share
// one record, so one undo restores the state before the first; closing the keyboard keeps the size.
export function nextEmulation(state, action, args) {
  const now = {size: state?.size ?? null, keyboard: state?.keyboard ?? 0, media: {...(state?.media || {})}};
  if (action === 'screen_size') { now.size = args.preset; now.keyboard = 0; }
  if (action === 'keyboard') {
    if (!now.size || !SCREEN_PRESETS[now.size][3]) return {refused: 'keyboard needs a touch screen: set screen_size phone or tablet first'};
    now.keyboard = args.height;
  }
  if (action === 'display_preferences') {
    for (const key of ['color_scheme', 'reduced_motion']) {
      if (args[key] === 'default') delete now.media[key];
      else if (args[key] != null) now.media[key] = args[key];
    }
  }
  return now.size || Object.keys(now.media).length ? now : null;
}
// The DevTools parameters for a state (driver-cdp.js emulate): null parts are cleared.
export function emulationOf(state) {
  const preset = state?.size ? SCREEN_PRESETS[state.size] : null;
  return {
    metrics: preset ? {width: preset[0], height: Math.max(100, preset[1] - (preset[3] ? state.keyboard : 0)), deviceScaleFactor: preset[2], mobile: preset[3]} : null,
    touch: !!preset?.[3],
    media: [{name: 'prefers-color-scheme', value: state?.media?.color_scheme || ''}, {name: 'prefers-reduced-motion', value: state?.media?.reduced_motion || ''}],
  };
}
// What the bar names while a setting is on, "" when none.
export function emulationLabel(state) {
  if (!state) return '';
  const parts = [];
  if (state.size) {
    const [w, h, , touch] = SCREEN_PRESETS[state.size];
    parts.push(`${touch ? (state.size === 'tablet' ? 'Tablet' : 'Phone') : 'Desktop'} size ${w}×${h}`);
    if (state.keyboard) parts.push('keyboard open');
  }
  if (state.media?.color_scheme) parts.push(state.media.color_scheme === 'dark' ? 'Dark mode' : 'Light mode');
  if (state.media?.reduced_motion) parts.push('Reduced motion');
  return parts.join(', ');
}
// Pixel colours from the masked picture: `rgba` gives [r, g, b] at device pixels; a point inside a
// mask box (CSS px) is said, never read as the page.
export function samplePixels(points, scale, masks, rgba, maskedColor, view) {
  return points.map(({x, y}) => {
    if (view && (x < 0 || y < 0 || x >= view.width || y >= view.height)) return {x, y, outside: true};
    if ((masks || []).some(b => x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height)) return {x, y, masked: true, color: maskedColor};
    const [r, g, b] = rgba(Math.floor(x * scale), Math.floor(y * scale));
    const hex = v => v.toString(16).padStart(2, '0');
    return {x, y, color: `#${hex(r)}${hex(g)}${hex(b)}`, rgb: [r, g, b]};
  });
}
