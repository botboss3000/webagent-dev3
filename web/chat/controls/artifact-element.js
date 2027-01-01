// A UI element in an Artifacts card: the agent's saved page running in a sandboxed frame
// (its own route serves it as an opaque origin with no network), and the bridge it talks
// to. Every request is checked here before the app acts on it:
// - preview: opens one of this chat's UI previews, or a sub-agent's named in the card's params
//   (the server checks it), after a click in the element and then the user's press of the Open
//   button the app draws below the frame; it runs in a new tab at the separate preview address
//   (docs/page-previews.md), never in this page;
// - prompt: sent as the user's own message after a countdown the user can cancel, after
//   a click;
// - open: allow-listed app routes (or this chat) in the same tab, after a click;
// - resize: the card's height, bounded.
// "A click in the element" is focus moving into this frame shortly before the request, and
// it covers one request. The page's own user activation is not used: it is set by a click
// anywhere in the app, so it cannot tell a click in this element from any other.
import {requestTouchVibration} from '../../components/vibrate/vibrate.js';

const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
/** How long after a click in the element its requests count as the user's. */
export const CLICK_WINDOW_MS = 5000;
const MIN_HEIGHT = 80, MAX_HEIGHT = 560;

async function csrf() {
  const me = await (await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'})).json();
  return me.csrf_token || '';
}

/** Whether `route` is an app page an element may open from chat `sid`. */
export function routeAllowed(route, routes, sid) {
  if (typeof route !== 'string' || !route.startsWith('/') || route.startsWith('//') || /[\s\\]/.test(route)) return false;
  if (route === '/app?session_id=' + encodeURIComponent(sid)) return true;
  return (Array.isArray(routes) ? routes : []).some(prefix => route === prefix || route.startsWith(prefix.endsWith('/') ? prefix : prefix + '&'));
}

/**
 * The click check for one frame: `focusIn()` records focus moving into the frame, and
 * `take()` answers whether that happened within CLICK_WINDOW_MS, using it up either way.
 */
export function clickGate(now = Date.now) {
  let at = 0;
  return {
    focusIn() { at = now(); },
    take() { const recent = at > 0 && now() - at < CLICK_WINDOW_MS; at = 0; return recent; },
  };
}

/** A link that opens `variant` of `source`'s workspace once, at the preview address. */
async function previewLink(sid, variant, source) {
  const response = await fetch('/api/v3/sessions/' + encodeURIComponent(sid) + '/page-preview', {
    method: 'POST', credentials: 'same-origin',
    headers: {'Content-Type': 'application/json', 'x-csrf-token': await csrf()},
    body: JSON.stringify({variant, source_session: source})});
  if (!response.ok) {
    let why = await response.text();
    try { why = JSON.parse(why).error || why; } catch { /* plain text */ }
    throw new Error(String(why).slice(0, 200) || 'The preview could not be opened.');
  }
  // The new tab still has this page's rights until it leaves for another address.
  const link = await response.json();
  const url = new URL(link.url);
  if (!/^https?:$/.test(url.protocol) || url.origin === location.origin) throw new Error('The preview has a wrong address.');
  // Ends a little early, so that Open never opens a link that is over.
  return {url: url.href, expires: Math.max(1, link.expires_in - 10) * 1000};
}

/**
 * Builds the element part of card `row` in chat `sid`: the frame, and the countdown strip
 * for prompts. `send(text)` sends the user's message.
 */
export function elementFrame(row, sid, send) {
  const box = el('div', 'artifact-element');
  // Focus moves here after a request uses a click, so the next click into the frame
  // registers as a new focus move.
  box.tabIndex = -1;
  const status = el('p', 'artifact-element-status', 'Loading…'); status.setAttribute('role', 'status');
  const say = text => { status.textContent = text; status.hidden = false; };
  const strip = el('div', 'artifact-element-countdown'); strip.hidden = true;
  box.append(status, strip);
  const scope = row.element?.scope === 'shared' ? 'shared' : 'mine';
  const name = String(row.element?.name || '');
  if (!/^[a-z0-9_-]{1,40}$/.test(name) || !sid) { status.textContent = 'This element is unavailable.'; return box; }
  const base = '/api/v3/sessions/' + encodeURIComponent(sid) + '/ui-elements/' + scope + '/' + encodeURIComponent(name);
  const frame = el('iframe', 'artifact-element-frame');
  frame.setAttribute('sandbox', 'allow-scripts');
  frame.setAttribute('referrerpolicy', 'no-referrer');
  frame.title = row.title || 'UI element';
  frame.style.height = '160px';
  let bridge = {prompt_countdown_seconds: 3, routes: []};
  // The session whose workspace holds the card's variant: this chat, or a sub-agent of it
  // named in the card's params (the server checks it belongs to this conversation).
  const named = row.params?.preview_session;
  const previewSession = typeof named === 'string' && /^[0-9a-f-]{36}$/.test(named) ? named : sid;
  const gate = clickGate();
  // A click into the frame moves focus to it and blurs this window; that is the only click
  // the page can see. Some browsers update activeElement only after the blur event.
  const focusedHere = () => document.activeElement === frame;
  const noteClick = () => { if (focusedHere()) gate.focusIn(); else setTimeout(() => { if (focusedHere()) gate.focusIn(); }, 0); };
  window.addEventListener('blur', noteClick);
  const clicked = () => {
    const recent = gate.take();
    if (focusedHere()) box.focus({preventScroll: true});
    return recent;
  };
  const reply = (id, ok, value, error) => frame.contentWindow?.postMessage({webagent: 1, id, ok, value, error}, '*');
  let pending = null;
  // Counts prompt and preview requests: a link that arrives after a newer one is dropped.
  let latest = 0;
  function countdown(text) {
    pending?.cancel();
    let left = Math.max(1, Number(bridge.prompt_countdown_seconds) || 3);
    const label = el('span', 'artifact-element-countdown-text');
    const cancel = el('button', 'artifact-element-cancel', 'Cancel'); cancel.type = 'button';
    strip.replaceChildren(label, cancel); strip.hidden = false;
    const paint = () => { label.textContent = 'Sending “' + (text.length > 60 ? text.slice(0, 60) + '…' : text) + '” in ' + left + ' s'; };
    paint();
    return new Promise(resolve => {
      const timer = setInterval(() => { left -= 1; if (left > 0) return paint(); done(true); }, 1000);
      const done = sent => { clearInterval(timer); strip.hidden = true; strip.replaceChildren(); pending = null; resolve(sent); };
      pending = {cancel: () => done(false)};
      cancel.onclick = e => { requestTouchVibration(e); done(false); };
    });
  }
  /**
   * Asks the user, below the frame, to open a preview at `link`. Resolves true, null when the
   * browser blocked the new tab, or false on Cancel and once the link has ended. The tab gets
   * no way back to this page.
   */
  function confirmPreview(variant, {url, expires}) {
    pending?.cancel();
    const label = el('span', 'artifact-element-countdown-text',
      'This element wants to open the UI preview “' + variant + '” in a new tab. It shows sample data, not your chats. Never type a password there.');
    const confirm = el('button', 'artifact-element-confirm', 'Open'); confirm.type = 'button';
    const cancel = el('button', 'artifact-element-cancel', 'Cancel'); cancel.type = 'button';
    strip.replaceChildren(label, confirm, cancel); strip.hidden = false;
    return new Promise(resolve => {
      const done = opened => { clearTimeout(ended); strip.hidden = true; strip.replaceChildren(); pending = null; resolve(opened); };
      const over = () => { say('The link has ended. Press the switch again.'); done(false); };
      const until = Date.now() + expires, ended = setTimeout(over, expires);
      pending = {cancel: () => done(false)};
      confirm.onclick = e => {
        if (!e.isTrusted) return;
        requestTouchVibration(e);
        // A sleeping phone holds the timer back.
        if (Date.now() >= until) return over();
        const tab = window.open('', '_blank');
        if (!tab) return done(null);
        tab.opener = null;
        tab.location.replace(url);
        done(true);
      };
      cancel.onclick = e => { requestTouchVibration(e); done(false); };
    });
  }
  async function handle(data) {
    const {id, type} = data;
    try {
      if (type === 'resize') {
        const height = Math.round(Number(data.height));
        // Two pixels for the frame's own border, so content of that height needs no scrollbar.
        if (Number.isFinite(height)) frame.style.height = Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT, height + 2)) + 'px';
        return reply(id, true, null);
      }
      // A preview runs in its own tab at its own address, so none is ever on in this page.
      if (type === 'preview.status') return reply(id, true, {variant: null});
      if (!clicked()) return reply(id, false, null, 'Only after a click in the element');
      if (type === 'preview.set') {
        if (data.variant == null) { say('Close the preview’s tab to end it.'); return reply(id, true, {variant: null}); }
        const variant = String(data.variant);
        if (!/^[a-z0-9_-]{1,32}$/.test(variant)) return reply(id, false, null, 'Invalid variant');
        // The link comes first, so that a refusal is told without opening a tab. The element shows
        // the reason itself, at the switch the user pressed.
        const turn = ++latest;
        pending?.cancel();
        say('Preparing the preview…');
        let link, refusal;
        try { link = await previewLink(sid, variant, previewSession); }
        catch (error) { refusal = error.message; }
        if (turn !== latest || !box.isConnected) return reply(id, false, null, 'Cancelled');
        status.hidden = true;
        if (refusal) return reply(id, false, null, refusal);
        const opened = await confirmPreview(variant, link);
        if (opened === false) return reply(id, false, null, 'Cancelled');
        if (opened === null) { say('The browser blocked the new tab. Allow pop-ups for this site, then try again.'); return reply(id, false, null, 'Blocked by the browser'); }
        say('The preview opened in a new tab.');
        return reply(id, true, {variant: null, opened: variant});
      }
      if (type === 'prompt') {
        const text = String(data.text || '').trim();
        if (!text || text.length > 2000) return reply(id, false, null, 'Prompt must be 1-2000 characters');
        latest += 1; status.hidden = true;
        if (!(await countdown(text))) return reply(id, false, null, 'Cancelled');
        await send(text);
        return reply(id, true, null);
      }
      if (type === 'open') {
        if (!routeAllowed(data.route, bridge.routes, sid)) return reply(id, false, null, 'Route not allowed');
        reply(id, true, null);
        location.assign(data.route);
        return;
      }
      reply(id, false, null, 'Unknown request');
    } catch (error) { reply(id, false, null, String(error?.message || error)); }
  }
  const onMessage = event => {
    if (event.source !== frame.contentWindow || event.data?.webagent !== 1 || !Number.isInteger(event.data.id)) return;
    void handle(event.data);
  };
  window.addEventListener('message', onMessage);
  // The card is removed from the page when it closes; stop listening then.
  new MutationObserver((_, observer) => { if (!box.isConnected) { window.removeEventListener('message', onMessage); window.removeEventListener('blur', noteClick); pending?.cancel(); observer.disconnect(); } })
    .observe(document.body, {childList: true});
  fetch(base, {credentials: 'same-origin', cache: 'no-store'})
    .then(response => response.ok ? response.json() : Promise.reject(new Error('This element is no longer saved.')))
    .then(loaded => {
      bridge = loaded.bridge || bridge;
      frame.src = base + '/frame?card=' + encodeURIComponent(row.id);
      status.hidden = true;
      box.prepend(frame);
    })
    .catch(error => { status.textContent = error.message || 'This element is unavailable.'; });
  return box;
}
