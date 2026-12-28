// The extension's own safety rules, kept free of Chrome APIs so node --test can check them.
// The server checks open and navigate addresses before queuing; these rules hold here anyway,
// at every action, against the tab's address at that moment (BROWSER-5).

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
  if (blocked.some(app => app && (related(host, app) || related(app, host)))) return "this app's own address";
  const last = host.split('.').at(-1);
  // The URL parser has already turned 0x7f.1 or 2130706433 into a dotted address.
  if (host.includes(':') || host.includes('[') || /^(\d|0x)/.test(last)) return 'an IP address';
  if (PRIVATE_SUFFIXES.some(suffix => related(host, suffix))) return 'a private-network address';
  return null;
}

// The start of the Chrome overlay script for a tab: it stops before showing anything on a page
// that is not http(s) or is on a forbidden host (forbiddenHost with the same `blocked`), as the
// overlay script runs again in every new document of the tab, wherever a page leads it.
export function overlayGate(blocked) {
  return `if (!(${forbiddenHostIn.toString()})(location, ${JSON.stringify(blocked)}, ${JSON.stringify(PRIVATE_SUFFIXES)})) `;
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

// Whether the agent may load `url`: http(s), on the list, and not forbidden.
export function siteAllowed(url, sites, blocked) {
  let parsed;
  try { parsed = new URL(url); } catch { return false; }
  if (!['http:', 'https:'].includes(parsed.protocol)) return false;
  const host = hostOf(url);
  if (forbiddenHost(host, blocked)) return false;
  return sites.some(site => related(host, site));
}

// D3: everyone but the agent's owner, operators included, agrees to each listed site first. The
// server then sends `consent`, the entries they agreed to; null means the person owns the agent.
export function consentRefusal(url, sites, consent) {
  if (!Array.isArray(consent)) return null;
  const host = hostOf(url);
  const entry = sites.find(site => related(host, site));
  if (entry && consent.includes(entry)) return null;
  return `The user has not agreed to let this agent use ${entry || host} in their browser; they allow it under Manage account → Linked browsers`;
}

// D6: a click lands where it is aimed, so one aimed into a frame from another site than the tab's
// own would act on that site. Same site: the same host, or both under one entry of the site
// list. A frame without a web address (about:blank, srcdoc, data:) belongs to its page; a blob:
// address is judged by the origin inside it.
// How each aimed action names itself in these refusals.
const VERBS = {click: ['click', 'click'], hover: ['pointer', 'point'], wheel: ['wheel', 'scroll']};
export function frameRefusal(frameUrl, tabUrl, sites, action = 'click') {
  const [noun, verb] = VERBS[action] || VERBS.click;
  const url = String(frameUrl || '').replace(/^blob:/i, '');
  if (!/^https?:/i.test(url)) return null;
  const frame = hostOf(url), tab = hostOf(tabUrl);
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
