// The embeddable widget on the new chat, moved from web/embed/embed-app.js. The page is
// web/embed/embed.html, served by /embed/{agent} inside a website's iframe. No cookie reaches
// it: requests carry a short-lived bearer credential (a guest's, or one a sign-in popup
// granted), and the parent website drives the chat through versioned postMessage commands.

import { brand } from '../shared-assets/brand/brand.js';
import { mountChat } from '../chat/chat.js';
import { installSelectLists } from '../components/select-list/select-list.js';
import { installHighlightRelease } from '../components/highlight-release/highlight-release.js';
import { installHoverTips } from '../components/tooltip/tooltip.js';
import { mountWelcome, sendStarter, starterList } from '../chat/messages/welcome.js';
import { isLightTheme, seedChatConfig, themed } from '../components/chat-config/chat-config.js';
import { connectListener, watchAuthorization } from './auth-handoff.js';
import { openWidgetSignIn, signInCommand } from '../chat/core/sign-in-panel.js';
import { guestNoticeText, widgetShowsGuestNotice } from '../chat/core/guest-notice.js';
import { createFetchStream } from '../chat/core/fetch-stream.js';
import { createWikiReader } from './wiki-reader.js';
import { withPanelClose } from '../chat/widget/window.js';
import { announceLook } from '../components/appearance/appearance.js';
import { vibrationConfigReady, getVibrationConfig } from '../components/vibrate/vibrate.js';
import { createSuggestionStore } from './triggers.js';
import { createWidgetBrowser } from './browser.js';
import { createClosedChat } from './closed-chat.js';
import { createWebsitePass, NOT_CONFIRMED, SIGN_IN_THERE } from './website-pass.js';
import { clearConversations } from '../chat/core/conversation-cache.js';
import { forgetDrafts } from '../chat/core/composer-draft.js';
import { isLiveRunStatus } from '../chat/core/run-status.js';
import { enterContinuesList, toDisplayBullets } from '../chat/core/composer-lists.js';
import { carouselHost, makeCarousel } from '../components/carousel/carousel.js';

installHighlightRelease();
installSelectLists();
installHoverTips();

const params = new URL(location.href).searchParams;
const hostOrigin = params.get('origin');
const agentId = decodeURIComponent(location.pathname.split('/').pop());
const root = document.getElementById('chat-panel');
root.dataset.embedVisible = 'false';
const namespace = 'webagent.widget', version = 1, channel = crypto.randomUUID();

// Versioned events go only to the origin the embed URL names.
// The loader ignores events before the ready handshake, so ones sent earlier (the card's look) wait for it.
let readySent = false;
const early = [];
const post = (type, data) => {
  const message = { namespace, version, type, channel, ...data };
  if (readySent) parent.postMessage(message, hostOrigin);
  else early.push(message);
};
const emit = (event, data = {}) => post('event', { event, data });
/** The bubble beside the chat button, about chat `id`; none while it is unsure who would read it (`hide` below). */
function announce(id, flag, text) {
  if ('personUnsure' in document.documentElement.dataset) return;
  noted = id;
  emit('attention', { session_id: id, flag, note: text });
}
// The chat sits in the website's corner window: the header's window buttons show (header.css) and
// their chat:window events go to the website's loader, which moves, minimizes or closes it.
document.documentElement.dataset.chatWindow = 'yes';
root.addEventListener('chat:window', (event) => emit('window', event.detail || {}));
// The grip buttons' places, for the website's window to lay its own drag areas over
// (chat/widget/window.js): dragging there runs on the website's page. None while the frame is
// grown for a panel, when the chat no longer fills the frame, nor while the browser covers the chat's
// header: its own buttons stand there (chat/browser/stage.js).
let zoneKey = '';
// Set once the frame-panel watch below exists.
let framePanelsOpen = () => false;
const sendZones = () => {
  const rects = framePanelsOpen() || document.querySelector('.chat-browser-stage') ? [] : [...document.querySelectorAll('.chat-window-grip')]
    .map((node) => node.getBoundingClientRect())
    .filter((box) => box.width > 0 && box.height > 0)
    .map((box) => ({ x: Math.round(box.left), y: Math.round(box.top), w: Math.round(box.width), h: Math.round(box.height) }));
  const key = JSON.stringify(rects);
  if (key === zoneKey) return;
  zoneKey = key;
  emit('window', { action: 'zones', rects });
};
new ResizeObserver(sendZones).observe(document.documentElement);
new MutationObserver(() => requestAnimationFrame(sendZones)).observe(document.body, { childList: true, subtree: true });
const note = (text) => { document.getElementById('notice').textContent = text || ''; };
// A refused send has already said why above the message box (`shown`, chat/session/session.js).
const noteError = (error) => { if (!error.shown) note(error.message); };
const guard = (fn) => async (event) => { event?.preventDefault?.(); try { await fn(event); } catch (error) { noteError(error); } };

let credential = null, identity = {}, expires = 0, authBusy = false, popup = null, authWatch = null;
// The renewal in flight (see refresh); declared before the startup reconnect uses it.
let refreshing = null;
let runs = [], mainChatId = null;
const assetUrls = new Map();

// Attachments need the bearer too: each is fetched once and shown from an object URL.
async function resolveAsset(url) {
  if (assetUrls.has(url)) return assetUrls.get(url);
  if (!credential) throw Error('Reconnect to view attachments');
  const response = await fetch(url, { credentials: 'omit', headers: { Authorization: 'Bearer ' + credential } });
  if (!response.ok) throw Error('Attachment access denied');
  const objectUrl = URL.createObjectURL(await response.blob());
  assetUrls.set(url, objectUrl);
  return objectUrl;
}
function clearAssets() { for (const url of assetUrls.values()) URL.revokeObjectURL(url); assetUrls.clear(); }

// The public embed endpoints: no cookie, no credential.
async function publicRequest(path, body) {
  const response = await fetch('/api/v3' + path, {
    method: body === undefined ? 'GET' : 'POST', credentials: 'omit', headers: { 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const value = await response.json().catch(() => ({}));
  if (!response.ok) throw Object.assign(Error(value.error || value.message || 'Embedded chat unavailable'), { status: response.status });
  return value;
}

// Once the visitor types or submits, any request admits a guest when allowed; page views alone
// never create guest accounts.
let engaged = false;
for (const type of ['input', 'submit']) document.addEventListener(type, () => { engaged = true; }, { capture: true, once: true });

// A returning visitor's resume token, kept in this widget's own storage (the browser keeps it
// per website): reloads and other pages of the site reconnect the same guest or sign-in and its
// chats instead of starting over. A guest's token is also kept for the whole website (SITE_GUEST_KEY
// below), so the other agents' widgets on it reconnect the same guest (one guest per website and group
// of accounts); a sign-in stays with the agent it connected. Storage can be unavailable; the widget then works per page.
const RESUME_KEY = 'webagent.widget.resume:' + agentId;
const readKey = (key) => { try { return localStorage.getItem(key) || ''; } catch { return ''; } };
const writeKey = (key, token) => { try { if (token) localStorage.setItem(key, token); else localStorage.removeItem(key); } catch { /* storage blocked */ } };
const keepResume = (token, guest) => { writeKey(RESUME_KEY, token); if (guest) writeKey(SITE_GUEST_KEY, token); };
// A random id for this browser on this website, so the server can cap new guests per browser a
// day; it describes nothing about the device. Without storage no id is sent.
function browserId() {
  try {
    let id = localStorage.getItem('webagent.widget.browser');
    if (!id) { id = crypto.randomUUID(); localStorage.setItem('webagent.widget.browser', id); }
    return id;
  } catch { return undefined; }
}

/** Reconnects from this agent's resume token, else the website's guest token; false (refused
 * tokens dropped) when neither is valid. Before a chat is open it opens one as `connected` does;
 * later it only swaps the credential, so the conversation on screen stays. */
async function resume() {
  for (const token of new Set(RESUME_KEYS.map(readKey).filter(Boolean))) {
    try {
      const value = await publicRequest('/embed/' + encodeURIComponent(agentId) + '/resume', { origin: hostOrigin, resume_token: token });
      if (root.chatControl) adopt(value);
      else await connected(value);
      return true;
    } catch (error) {
      // Only a refused token is dropped; a network or rate-limit failure keeps it for next time.
      if (!/authentication required/i.test(error.message)) return false;
      for (const key of RESUME_KEYS) if (readKey(key) === token) writeKey(key, '');
    }
  }
  if (!RESUME_KEYS.some(readKey)) browser.nobody();
  return false;
}

/** The sign-in this browser can have without the person: the website's pass first, else a token kept here. */
async function reconnect() {
  if (website.on) {
    const result = await website.attempt();
    if (result === 'in') return true;
    if (website.known()) return false;
    if (credential && Date.now() / 1000 < expires) return true;
  }
  return resume();
}

/** Bearer requests in the shape the chat client expects; a 401 drops the credential. */
async function request(path, method = 'GET', body) {
  if (credential && Date.now() / 1000 >= expires && !authBusy) await refresh();
  // A request the sign-in makes itself never waits for that sign-in.
  if ((engaged || method !== 'GET') && !authBusy && !admitting && !refreshing) await ensureAuthenticated();
  if (!credential || Date.now() / 1000 >= expires) throw Error('Type /login to sign in, or send a message to chat as a guest');
  const used = credential;
  const who = identity.user_id;
  const response = await fetch('/api/v3' + path, {
    method, credentials: 'omit', headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + used },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const value = await response.json().catch(() => ({}));
  if (!response.ok) {
    if (response.status === 401) {
      // The browser in this chat renews the sign-in too. With a chat open that asks nothing here, so waiting is safe.
      if (refreshing && root.chatControl) await refreshing;
      const newer = credential && credential !== used;
      // Never in the name of somebody else who took over meanwhile.
      if (newer && identity.user_id === who) return request(path, method, body);
      if (newer) throw Object.assign(Error('Somebody else signed in to this chat meanwhile'), { status: 401 });
      credential = null;
      clearAssets();
      // Another tab's page loads can retire this credential: reconnect from the resume token.
      if (!authBusy && await refresh()) return request(path, method, body);
      root.disconnectChat?.();
      browser.end();
      emit('authentication', { connected: false });
    }
    const error = Error(value.error || value.message || `Request failed (${response.status})`);
    error.status = response.status;
    // A refusal the page answers in its own words names itself.
    error.code = value.code;
    // The whole answer, such as the secret guard's `secret_guard` (its Send anyway).
    error.data = value;
    throw error;
  }
  return value;
}

const descriptor = await publicRequest('/embed/' + encodeURIComponent(agentId) + '/descriptor?origin=' + encodeURIComponent(hostOrigin));
// The server names the website's guests: agents with the same accounts share them, others never meet.
const SITE_GUEST_KEY = 'webagent.widget.guest:' + descriptor.guest_scope;
const RESUME_KEYS = [RESUME_KEY, SITE_GUEST_KEY];
// People signed in on the website itself come in with a pass of its server (docs/website-sign-in.md).
const PERSON_KEY = 'webagent.widget.person:' + agentId + ':' + hostOrigin;
const website = createWebsitePass({
  on: descriptor.sign_in?.website === true,
  key: PERSON_KEY,
  post,
  enter: (pass) => publicRequest('/embed/' + encodeURIComponent(agentId) + '/identify', { origin: hostOrigin, pass, guest_token: readKey(SITE_GUEST_KEY) || undefined }),
  shown: () => (root.dataset.session && identity.user_id) || '',
  async arrived(value, same) {
    // A guest who signed in goes on as that person: the guest's tokens have nobody any more.
    for (const key of RESUME_KEYS) writeKey(key, '');
    if (same && root.chatControl) { adopt(value); return; }
    // No chat is open while the new sign-in asks for things: a refused request would wait for the sign-in it belongs to.
    const typed = root.querySelector('.composer-input')?.value || '';
    root.disconnectChat?.();
    root.disconnectChat = null;
    if (typed) setDraft(typed);
    await connected(value);
  },
  clear: forgetHere,
  restart: startAgain,
  hide(hidden) {
    document.documentElement.toggleAttribute('data-person-unsure', hidden);
    document.getElementById('chat-panel').inert = hidden;
    if (hidden) emit('attention-clear');
    note(hidden ? 'Checking who is signed in on this website…' : '');
    document.getElementById('unsure-close')?.remove();
    // The chat's own Close is hidden with it; a chat inside the page's own box has none.
    if (!hidden || params.get('layout') === 'inline') return;
    const close = Object.assign(document.createElement('button'), { id: 'unsure-close', type: 'button', className: 'btn', textContent: 'Close' });
    close.addEventListener('click', () => emit('close'));
    document.getElementById('notice').after(close);
  },
  renew: () => refresh(),
});
const access = await publicRequest('/auth/access-mode').catch(() => ({ guest_access: false }));

// A website that shows the chat as a side panel (its own data-layout, else the agent owner's choice): the header
// always has a Close button, and the loader's `layout` command says whether the chat is drawn as one now, since a
// phone gets the floating window (embed.css [data-embed-panel]).
const sidePanel = (params.get('layout') || descriptor.widget?.layout) === 'panel';
function setPanel(side) {
  if (side) document.documentElement.dataset.embedPanel = side;
  else delete document.documentElement.dataset.embedPanel;
}
// A chat inside a box of the website's page (the loader's data-target) stands still and stays open: no window buttons.
if (params.get('layout') === 'inline') document.documentElement.dataset.embedInline = '';
if (sidePanel) setPanel(params.get('side') || descriptor.widget?.panel?.side || 'right');
/** The widget's chat files as this website draws them: a side panel's header gains Close when it has none. */
function chatFiles(files) {
  const drawn = sidePanel ? withPanelClose(files) : files;
  if (drawn !== files) document.documentElement.dataset.panelClose = 'added';
  return drawn;
}

// The descriptor carries chat-widget.json and the chat's files already resolved for this agent and
// the widget profile (the cookie-less iframe cannot ask the signed-in route): the chat reads them
// from memory. window.theme (light/dark) overrides the visitor's stored theme; window.background
// recolours the panel from its base token. A null is unset; a { light, dark } pair or a tone name
// follows the theme.
seedChatConfig({ agent: agentId, profile: 'widget', docs: chatFiles(descriptor.web_chat) });
const windowStyle = descriptor.widget?.window || {};
// The host website drives light or dark: the loader's data-theme (light, dark or auto) arrives as
// ?theme= and later as the setTheme command. auto, or nothing from the site, follows the agent's
// window.theme, then the visitor's system setting. color-scheme matches so a transparent frame
// never shows a white box behind it.
const TONES = { page: '--bg-0', elev: '--bg-elev', tint: '--bg-tint', tint_2: '--bg-tint-2', tint_strong: '--bg-tint-strong', accent: '--accent', accent_soft: '--accent-soft', danger: '--danger' };
const systemLight = matchMedia('(prefers-color-scheme: light)');
let hostTheme = ['light', 'dark', 'auto'].includes(params.get('theme')) ? params.get('theme') : 'auto';
let theme = 'dark';
function applyTheme() {
  const fixed = ['light', 'dark'].includes(windowStyle.theme) ? windowStyle.theme : null;
  theme = hostTheme !== 'auto' ? hostTheme : fixed || (systemLight.matches ? 'light' : 'dark');
  document.documentElement.dataset.theme = theme;
  document.documentElement.style.colorScheme = theme;
  document.body.classList.toggle('light-mode', theme === 'light');
  const chosen = themed(windowStyle.background, isLightTheme());
  const background = typeof chosen === 'string' ? chosen.trim() : '';
  if (TONES[background]) document.body.style.setProperty('--bg-0', `var(${TONES[background]})`);
  else if (background && CSS.supports('color', background)) document.body.style.setProperty('--bg-0', background);
  else document.body.style.removeProperty('--bg-0');
}
applyTheme();
systemLight.addEventListener('change', () => { if (hostTheme === 'auto') { applyTheme(); emit('theme', { theme }); } });

const transport = {
  connect: false,
  // The website ends the sign-in of its people, so nothing of their chats stays in this browser.
  get keepCopy() { return !website.here; },
  request,
  // Share, Request help and People work here as in the app. The website's page gets no command and no event for them.
  sharing: true,
  afterLeave: () => openOwnChat().catch(noteError),
  createStream: (url) => createFetchStream(url, { headers: () => ({ Authorization: 'Bearer ' + credential }) }),
  resolveAsset,
  onLogin: (command) => login(command),
  onRuns: (items) => { noteFinishedRuns(items); runs = items; browser.runs(items); },
  get me() { return identity; },
  // The owner's welcome (public, only while the widget is enabled); its starters join the
  // suggestion row above the message box instead of a second row.
  welcome: descriptor.welcome || null,
  starterRow: true,
};
// The browser in this chat, for a person whose level has it (docs/browser-page.md).
const browser = createWidgetBrowser({
  root, agentId, request, transport, meta: descriptor.agent,
  signIn: () => (credential && Date.now() / 1000 < expires ? { token: credential, userId: identity.user_id } : null),
  renew: async () => { if (!authBusy || refreshing) await refresh(); },
  lost: () => !authBusy && !RESUME_KEYS.some(readKey),
  openChat: (id) => openSession(id),
  visible: () => windowOpen(),
  // Behind the closed window the website's page may say that something is asked, never what or where.
  asks: (id) => { if (!windowOpen()) announce(id, 'needs_input', 'The agent asks you something'); },
});
await mountChat(root, 'widget', agentId, transport, null, descriptor.agent);
// The chat could not load: its box with Try again reloads this page, so the start-up ends here.
if (!root.querySelector('#chat-messages')) await new Promise(() => {});
// The chat's sample messages are for the app's preview; the widget starts empty.
root.querySelector('#chat-messages')?.showTranscript?.([]);
// A new visitor has no session yet, which is what draws the welcome in an open chat (#606).
if (!root.dataset.session) mountWelcome(root.querySelector('#chat-messages'), descriptor.welcome, root, { chips: false });
// Visitors who would chat as guests are told how long the chats are kept, and about the archive.
const guestNotice = guestNoticeText(descriptor.guest_notice, descriptor.agent.name || 'this agent');
if (guestNotice && widgetShowsGuestNotice({ credential, expires, identity, now: Date.now() / 1000 })) {
  root.querySelector('#chat-messages')?.showNotice?.(guestNotice);
}
document.title = descriptor.agent.name || brand.name;
const label = root.querySelector('.chat-session-title-label');
if (label) label.textContent = descriptor.agent.name || brand.name;

window.lucide?.createIcons();

// Page triggers (docs/widget-triggers.md): the website's events become suggestions by the agent
// owner's rules. They wait here (and as bubbles by the closed launcher) until the visitor taps
// one, which sends its text as their message; nothing reaches the server before that.
const triggerRules = Array.isArray(descriptor.triggers?.rules) ? descriptor.triggers.rules : [];
// What happens behind the closed window shows on the launcher (the host draws a coloured ring and a
// bubble; docs/widget-triggers.md, "The closed launcher"). `noted` is the chat the newest note is
// about: the launcher opens it without naming it.
let noted = '';
const ENDED = ['completed', 'failed', 'cancelled', 'stopped'];
const closedChat = createClosedChat({
  key: 'webagent.widget.closed:' + agentId + ':' + hostOrigin,
  read: (id) => request('/sessions/' + encodeURIComponent(id) + '?view=news'),
  tell: (id, { flag, note: text }) => announce(id, flag, text),
});
const windowOpen = () => root.dataset.embedVisible === 'true';
/** The chat on screen as its window closes, or as the visitor leaves the page with it open. */
const asItCloses = () => [root.dataset.session, { live: runs.some((run) => isLiveRunStatus(run.status)), sharing: root.chatPeople?.data || null }];
function noteFinishedRuns(items) {
  if (windowOpen() || !root.dataset.session) return;
  const finished = items.some((run) => ENDED.includes(run.status)
    && runs.some((before) => before.id === run.id && isLiveRunStatus(before.status)));
  if (finished) closedChat.ran(root.dataset.session);
}
const suggestions = createSuggestionStore(agentId);
const strip = document.createElement('div');
strip.className = 'wa-suggestions';
strip.setAttribute('aria-label', 'Suggestions');
// First in the composer's footer (a column pinned to the bottom), so the chips sit just above
// the message box.
const composer = root.querySelector('#composer');
composer?.prepend(strip);
if (composer) makeCarousel(strip);
// What the visitor picked on the website goes with their messages as page context. The website's own
// code can set it too, so it always stands above the message box, whole, until the visitor removes it.
const picked = document.createElement('div');
picked.className = 'wa-page-context';
picked.hidden = true;
const pickedText = document.createElement('span');
pickedText.className = 'wa-page-context-text';
pickedText.tabIndex = 0;
const unpick = document.createElement('button');
unpick.type = 'button';
unpick.className = 'wa-suggestion-dismiss';
unpick.setAttribute('aria-label', 'Do not send this page text');
unpick.textContent = '×';
unpick.addEventListener('click', () => setPageContext(''));
picked.append(pickedText, unpick);
composer?.prepend(picked);
/** Takes page context as the launcher sends it: JSON with the element's `tag`, `id` and `text`; '' clears it.
 * Only what is shown is kept, so nothing goes along unseen. */
function setPageContext(value) {
  let item = null;
  if (value) {
    try { item = JSON.parse(value); } catch { /* refused below */ }
    if (!item || typeof item.text !== 'string') throw Error('Invalid page context');
  }
  const [tag, id] = [item?.tag, item?.id].map((part) => typeof part === 'string' ? part.slice(0, 100) : '');
  const shown = item && (item.text.trim() || id) ? { tag, id, text: item.text.trim() } : null;
  root.elementContext = shown ? JSON.stringify(shown) : '';
  pickedText.textContent = shown ? `From the page (${tag}${id ? '#' + id : ''}): ${shown.text}` : '';
  picked.hidden = !shown;
}
const starters = starterList(descriptor.welcome);
// Starters show only while the chat is empty, first in the row; page suggestions with the same
// text are not repeated, and a phone shows at most four chips.
const chatEmpty = () => !root.querySelector('#chat-messages [data-public-id]');
function renderSuggestions() {
  const shownStarters = chatEmpty() ? starters : [];
  const limit = matchMedia('(max-width: 600px)').matches ? 4 : 8;
  const items = suggestions.list().filter((item) => !shownStarters.includes(item.text)).slice(0, Math.max(0, limit - shownStarters.length));
  const starterChips = shownStarters.map((text) => {
    const chip = document.createElement('span');
    chip.className = 'wa-suggestion wa-starter';
    const use = document.createElement('button');
    use.type = 'button';
    use.className = 'wa-suggestion-text';
    use.textContent = text;
    use.addEventListener('click', () => sendStarter(root, text));
    chip.append(use);
    return chip;
  });
  strip.replaceChildren(...starterChips, ...items.map((item) => {
    const chip = document.createElement('span');
    chip.className = 'wa-suggestion';
    const use = document.createElement('button');
    use.type = 'button';
    use.className = 'wa-suggestion-text';
    use.textContent = item.text;
    use.addEventListener('click', guard(() => useSuggestion(item.id)));
    const dismiss = document.createElement('button');
    dismiss.type = 'button';
    dismiss.className = 'wa-suggestion-dismiss';
    dismiss.setAttribute('aria-label', 'Dismiss suggestion');
    dismiss.textContent = '×';
    dismiss.addEventListener('click', () => { suggestions.take(item.id); renderSuggestions(); });
    chip.append(use, dismiss);
    return chip;
  }));
  strip.hidden = !items.length && !starterChips.length;
  // The host shows the newest three by the closed launcher.
  emit('suggestions', { items: items.slice(0, 3).map(({ id, text }) => ({ id, text })) });
}
/** Sends suggestion `id`'s text as the visitor's message; what waits in the message box, text and files, stays there. */
async function useSuggestion(id) {
  const item = suggestions.list().find((entry) => entry.id === id);
  if (!item) throw Error('That suggestion is no longer available');
  await ensureAuthenticated().catch((error) => { if (error.signIn) login(); throw error; });
  const sent = await control().suggest(item.text);
  suggestions.take(id);
  renderSuggestions();
  return sent;
}
renderSuggestions();
// The starters leave the row once the chat has its first message. Drawing the chat again (drawForLevel) makes a new
// transcript, which is watched instead.
const starterWatch = new MutationObserver(() => { if (!chatEmpty() && strip.querySelector('.wa-starter')) renderSuggestions(); });
function watchStarters() {
  starterWatch.disconnect();
  const watched = root.querySelector('#chat-messages');
  if (starters.length && watched) starterWatch.observe(watched, { childList: true, subtree: true });
}
watchStarters();

// A returning visitor reconnects at once; a first visit still creates nothing until they type. Somebody signed in
// on the website comes in when they open the chat, so looking at pages alone makes no account for them either.
if (!website.on || website.known() || RESUME_KEYS.some(readKey)) void website.switchedOff().then(refresh);

/** Removes everything this browser keeps of the chat and the people who used it here. */
async function forgetHere(person) {
  for (const key of RESUME_KEYS) writeKey(key, '');
  suggestions.forget();
  closedChat.forget();
  try { sessionStorage.removeItem(VISIT_KEY); } catch { /* storage blocked */ }
  forgetDrafts();
  await Promise.all([clearConversations(), browser.forget(person)]);
}
/** Nobody is in this chat any more: it goes from the screen at once, ends on the server and loads afresh. */
async function startAgain(person) {
  const used = credential;
  document.body.style.visibility = 'hidden';
  root.disconnectChat?.();
  browser.end();
  credential = null;
  clearAssets();
  delete root.dataset.session;
  // A server that does not answer holds nothing up; the credential then ends by its time.
  const ended = used && fetch('/api/v3/embed/' + encodeURIComponent(agentId) + '/sign-out', {
    method: 'POST', credentials: 'omit', keepalive: true, headers: { Authorization: 'Bearer ' + used }, signal: AbortSignal.timeout(5000),
  }).catch(() => {});
  await Promise.all([ended, forgetHere(person)]);
  location.reload();
}

// The conversation on screen, for this visit only (this tab): the website's next page opens the same one.
const VISIT_KEY = 'webagent.widget.session:' + agentId + ':' + hostOrigin;
root.addEventListener('chat:session', (event) => {
  try { sessionStorage.setItem(VISIT_KEY, event.detail?.session?.id || ''); } catch { /* storage blocked */ }
});
/** This visit's conversation, unless it was archived meanwhile. */
async function visitedSession(items) {
  let id = '';
  try { id = sessionStorage.getItem(VISIT_KEY) || ''; } catch { /* storage blocked */ }
  const chat = await chatOf(items, id);
  return chat?.status === 'archived' ? null : chat;
}
/** Chat `id` of this agent from `items`, else by its id: a new one without a message yet is in no list. */
async function chatOf(items, id) {
  const listed = items.find((item) => item.id === id);
  if (listed || !id) return listed;
  const data = await request('/sessions/' + encodeURIComponent(id) + '?view=summary').catch(() => null);
  return data?.session?.agent_id === agentId ? { ...data.session, id } : null;
}

/** Switches the chat to a credential: the requested or first session, or the agent's Main Chat. */
function adopt(value) {
  if (value.resume_token) keepResume(value.resume_token, value.user?.is_guest === true);
  credential = value.token;
  expires = value.expires_at;
  identity = { ...value.user, is_admin: false };
  void browser.person(identity.user_id, value.browser === true, identity.is_guest === true);
}

// The files the chat is drawn from now: the public ones are a visitor's.
let drawnFor = '';
/** Draws the chat again with the controls of the person who signed in, keeping what they typed. A
 *  visitor's files are the ones already on screen, so signing in as a guest redraws nothing. */
async function drawForLevel(files, description) {
  const key = files ? JSON.stringify(files) : '';
  if (key === drawnFor) return;
  drawnFor = key;
  const typed = root.querySelector('.composer-input')?.value || '';
  seedChatConfig({ agent: agentId, profile: 'widget', docs: chatFiles(files || descriptor.web_chat) });
  root.dataset.chatMount = '';
  await mountChat(root, 'widget', agentId, transport, null, files ? { ...descriptor.agent, description } : descriptor.agent);
  root.querySelector('#composer')?.prepend(picked, carouselHost(strip));
  watchStarters();
  if (typed) setDraft(typed);
}

/** The conversations with this agent that this person can open. */
async function activeChats() {
  const listing = await request('/sessions?status=active');
  return (Array.isArray(listing) ? listing : listing.sessions || []).filter((item) => item.agent_id === agentId);
}
/** Where a person lands among `items`. A new guest has no session yet; connecting follows engagement, so one is started for them. */
const landingChat = (items) => items.find((item) => item.id === mainChatId) || items.find((item) => item.main_chat) || items[0]
  || request('/sessions', 'POST', { agent_id: agentId, client_request_id: crypto.randomUUID(), reuse_draft: true });
/** After leaving somebody else's chat: one of the person's own (`shared` marks a chat somebody else shared). */
async function openOwnChat() {
  await root.attachChat(await landingChat((await activeChats()).filter((item) => item.shared !== true)));
}

/** `joined`: the chat to open for somebody who joined it by a link made on this website. */
async function connected(value, joined = '') {
  clearAssets();
  adopt(value);
  await drawForLevel(value.web_chat, value.description);
  // The visitor's own Main Chat with this agent (created the first time; none while the agent's
  // Main Notes is off): where returning visitors land.
  const main = await request('/models/agents/' + encodeURIComponent(agentId) + '/main-chat/open', 'POST', {}).catch(() => null);
  mainChatId = main?.session_id || null;
  const items = await activeChats();
  const wanted = params.get('session_id');
  await root.attachChat(items.find((item) => item.id === wanted) || await chatOf(items, joined) || await visitedSession(items) || await landingChat(items));
  // Closed on the page before this one: it goes on where it was.
  if (!windowOpen()) closedChat.resume(root.dataset.session || '');
  note('');
  emit('authentication', { connected: true, is_guest: !!identity.is_guest });
}

// The guest sign-in in flight: a request made while the visitor types may have started it, and the
// first message then waits for it instead of being refused.
let admitting = null;
function guest() {
  if (admitting) return admitting;
  if (authBusy) return Promise.reject(Error('Connection is pending'));
  authBusy = true;
  admitting = (async () => {
    try { await connected(await publicRequest('/embed/' + encodeURIComponent(agentId) + '/guest', { origin: hostOrigin, browser_id: browserId() })); }
    finally { authBusy = false; admitting = null; }
  })();
  return admitting;
}

/** Renews an expired or revoked credential from the resume token, once at a time. */
function refresh() {
  refreshing ||= (async () => { authBusy = true; try { return await reconnect(); } finally { authBusy = false; refreshing = null; } })();
  return refreshing;
}

async function ensureAuthenticated() {
  // One under way: its credential is there before its chat can take a message, so wait for the whole of it.
  // Looked at again after each wait, so a second caller joins the sign-in that followed.
  while (admitting || refreshing) await (admitting || refreshing);
  if (credential && Date.now() / 1000 < expires) return;
  if (await refresh()) return;
  if (website.known()) throw Error(NOT_CONFIRMED);
  if (website.on && !(access.guest_access && descriptor.visitors)) throw Error(SIGN_IN_THERE);
  if (descriptor.guests_only && !(access.guest_access && descriptor.visitors)) throw Error('This chat takes no visitors at the moment');
  if (!(access.guest_access && descriptor.visitors)) throw Object.assign(Error('Sign in to send your message'), { signIn: true });
  await guest();
}

// Sign-in runs in a first-party popup: a PKCE challenge, consent at /app?embed_auth=connect, then
// a one-use redemption. The popup gets the challenge only from this frame, and after consent hands
// back the one-time code that redemption needs (auth-handoff.js). Only same-origin messages from
// this popup count, and the popup closes once the credential is redeemed.
const signIn = guard(async (register = false) => {
  if (authBusy) throw Error('Connection is pending');
  // A new window for each Connect, so its opener is always this frame.
  const opened = window.open('about:blank', '_blank', 'popup,width=580,height=720');
  if (!opened) throw Error('Allow the sign-in popup to connect');
  popup = opened;
  authBusy = true;
  try {
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    const verifier = [...bytes].map((x) => x.toString(16).padStart(2, '0')).join('');
    const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
    const proof = btoa(String.fromCharCode(...new Uint8Array(hash))).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
    const challenge = await publicRequest('/embed/' + encodeURIComponent(agentId) + '/challenge', { origin: hostOrigin, code_challenge: proof });
    const abort = new AbortController();
    const finish = () => { abort.abort(); authBusy = false; };
    let code = '';
    let joined = '';
    authWatch = watchAuthorization({
      redeem: () => (code
        ? publicRequest('/embed/redeem', { challenge_id: challenge.challenge_id, code_verifier: verifier, redeem_code: code })
        : Promise.reject(Error('Connect was not finished.'))),
      connected: async (value) => { finish(); opened.close(); await connected(value, joined); },
      ended: (error) => { finish(); opened.close(); note('Sign-in ended. Type /login to try again. ' + (error.message || '')); },
      isClosed: () => opened.closed,
      isExpired: () => Date.now() / 1000 >= challenge.expires_at,
    });
    window.addEventListener('message', connectListener(opened, location.origin, challenge.challenge_id, (value, session) => {
      code = value;
      joined = session;
      void authWatch.complete();
    }), { signal: abort.signal });
    opened.location = '/app?embed_auth=' + (register ? 'signup' : 'connect');
    note('Complete sign-in in the popup.');
  } catch (error) {
    authBusy = false;
    opened.close();
    throw error;
  }
});

/** The Connect card for somebody who joined a chat by a link made on this website and came back to it. */
function connectJoined() {
  if (descriptor.guests_only) return;
  // Connecting replaces the guest this browser keeps for the website, and a guest has no password to come back with.
  const kept = identity?.is_guest || readKey(SITE_GUEST_KEY);
  openWidgetSignIn(root, {
    title: 'Go on with the chat you joined',
    label: 'Connect',
    message: `Connect in a secure window on ${location.host}, and the chat opens here.`
      + (kept ? ' If you chatted on this website before as another guest, those chats won’t open here any more.' : ''),
    signIn: () => signIn(),
  });
}

function login(command = 'login') {
  if (website.on) { note(website.here ? 'You are signed in with your account on this website.' : SIGN_IN_THERE); return; }
  // An agent with accounts of its own: signing in to them is for its chat in the app.
  if (descriptor.guests_only) { note('There is no sign-in here. Send a message to chat as a guest.'); return; }
  const register = command === 'signup';
  const live = credential && Date.now() / 1000 < expires;
  openWidgetSignIn(root, {
    register,
    agent: descriptor.agent.name || brand.name,
    message: `${register ? 'Create your account' : 'Sign in'} on ${location.host} in a secure popup to use your account access on ${hostOrigin}. Your password is never entered on this website.`,
    identity: live ? (identity.is_guest ? 'Guest' : identity.user) : '',
    signIn: () => signIn(register),
    guest: !live && access.guest_access && descriptor.visitors ? guard(guest) : null,
  });
}

// Before a credential there is no session, so the chat has not wired Send yet: the first send
// (button or Enter) connects a guest when allowed, then sends the draft; /login and /signup open sign-in.
const firstSend = guard(async () => {
  const draft = root.querySelector('.composer-input')?.value.trim() || '';
  const typed = signInCommand(draft);
  if (typed) { setDraft(''); login(typed); return; }
  if (!draft) return;
  await ensureAuthenticated().catch((error) => { if (error.signIn) login(); throw error; });
  await control().send();
});
root.addEventListener('click', (event) => {
  if (root.chatControl || !event.target.closest('.composer-btn-send')) return;
  event.stopPropagation();
  void firstSend();
}, true);
root.addEventListener('keydown', (event) => {
  if (root.chatControl || event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  const field = event.target.closest?.('.composer-input');
  if (!field || window.matchMedia('(pointer: coarse)').matches) return;
  // In list mode a list item keeps Enter for the composer's list editing.
  if (!event.ctrlKey && !event.metaKey && (field.dataset.listEnter || 'list') === 'list'
    && enterContinuesList(field.value, field.selectionStart, field.selectionEnd)) return;
  event.preventDefault();
  void firstSend();
}, true);

// Wiki links in replies open in the reader with the visitor's own access; the host widens the
// window while it is open.
const wikiReader = createWikiReader({ request: (path) => request(path), onToggle: (open) => emit('reader', { open }) });
document.addEventListener('webagent:wiki-open', (event) => { event.preventDefault(); wikiReader.open(event.detail.slug); });

const control = () => {
  if (!root.chatControl) throw Error('Type /login to sign in, or send a message to chat as a guest');
  return root.chatControl;
};

// What only the visitor does, in the chat itself: nothing a website's code can send, decide or stop.
const VISITOR_ONLY = ['send', 'setDraft', 'approve', 'recover', 'stop', 'continue'];

// The exact supported parent command set. The website's page can send any of them itself, not only
// through the loader, so none may put words into the chat or decide something for the visitor.
async function action(command, args) {
  if (command === 'visibility') {
    if (typeof args.visible !== 'boolean') throw Error('Visibility must be boolean');
    const wasOpen = windowOpen();
    root.dataset.embedVisible = String(args.visible);
    if (args.visible && website.on && !credential) void refresh();
    if (args.visible) closedChat.opened();
    else if (wasOpen && root.dataset.session) closedChat.closed(...asItCloses());
    document.dispatchEvent(new Event('v3:chat-visibility'));
    return { visible: args.visible };
  }
  if (command === 'setTheme') {
    if (!['light', 'dark', 'auto'].includes(args.theme)) throw Error('Theme must be light, dark or auto');
    hostTheme = args.theme;
    applyTheme();
    emit('theme', { theme });
    return { theme };
  }
  if (command === 'layout') {
    if (!['', 'left', 'right'].includes(args.panel)) throw Error('Panel side must be left, right or empty');
    setPanel(args.panel);
    // The card has its own corners and shadow again in a floating window, which takes them over.
    announceLook(root);
    return { panel: args.panel };
  }
  if (command === 'frame') {
    // The host grew (rect given: where the chat sits inside the larger frame) or restored the frame.
    const rect = args.rect;
    const ok = rect && ['x', 'y', 'w', 'h', 'r'].every((key) => Number.isFinite(rect[key]) && rect[key] >= 0 && rect[key] <= 10000);
    document.documentElement.classList.toggle('wa-frame-grown', Boolean(ok));
    document.body.classList.toggle('wa-frame-grown', Boolean(ok));
    for (const key of ['x', 'y', 'w', 'h', 'r']) {
      if (ok) document.body.style.setProperty(`--wa-frame-${key}`, `${Math.round(rect[key])}px`);
      else document.body.style.removeProperty(`--wa-frame-${key}`);
    }
    return { grown: Boolean(ok) };
  }
  if (VISITOR_ONLY.includes(command)) throw Error('Only the visitor can do this, in the chat');
  if (command === 'setElementContext') {
    if (typeof args.text !== 'string' || args.text.length > 2000) throw Error('Invalid page context');
    setPageContext(args.text);
    return { updated: true };
  }
  if (command === 'trigger') {
    if (typeof args.event !== 'string' || args.event.length > 64) throw Error('Invalid trigger event');
    const data = args.data && typeof args.data === 'object' && !Array.isArray(args.data) ? args.data : {};
    if (JSON.stringify(data).length > 4096) throw Error('Trigger data is too large');
    const made = suggestions.fire(triggerRules, args.event, data);
    if (made.length) renderSuggestions();
    return { suggested: made.length };
  }
  if (command === 'useSuggestion') {
    if (typeof args.id !== 'string') throw Error('Suggestion ID required');
    // The bubble stands on the website's page, whose code can press it too: page text never goes along unseen.
    setPageContext('');
    // The visitor pressed a bubble: they read in the chat why nothing was sent.
    return useSuggestion(args.id).catch((error) => { noteError(error); throw error; });
  }
  // Back from the join page: only shows the Connect card. An answer still on its way would draw the chat over it.
  if (command === 'connectJoined') {
    await refreshing?.catch(() => {});
    connectJoined();
    return { shown: true };
  }
  if (command === 'dismissNoted') { closedChat.dismissed(); return { dismissed: true }; }
  if (command === 'dismissSuggestion') {
    if (typeof args.id !== 'string') throw Error('Suggestion ID required');
    suggestions.take(args.id);
    renderSuggestions();
    return { dismissed: true };
  }
  await ensureAuthenticated();
  if (command === 'openNoted') {
    if (noted && noted !== root.dataset.session) await openSession(noted);
    return { opened: true };
  }
  // The app's own "Open in widget" only: a website does not choose the visitor's chat.
  if (command === 'selectSession') {
    if (hostOrigin !== location.origin) throw Error('Only the visitor can do this, in the chat');
    if (typeof args.sessionId !== 'string') throw Error('Session ID required');
    await openSession(args.sessionId);
    return { session_id: root.dataset.session };
  }
  if (command === 'showSessions') {
    root.querySelector('.chat-session-title')?.click();
    return { shown: true };
  }
  if (command === 'newSession') {
    const created = await request('/sessions', 'POST', { agent_id: agentId, client_request_id: crypto.randomUUID(), reuse_draft: true });
    await root.attachChat(created);
    return { session_id: created.id };
  }
  throw Error('Unknown widget command');
}

async function openSession(id) {
  const data = await request('/sessions/' + encodeURIComponent(id) + '?view=summary');
  await root.attachChat({ ...(data.session || {}), id });
}

function setDraft(text) {
  if (typeof text !== 'string') throw Error('Draft must be text');
  const field = root.querySelector('.composer-input');
  if (!field) return;
  field.value = toDisplayBullets(text);
  field.dispatchEvent(new Event('input', { bubbles: true }));
}

// The website's sign-in, outside the commands below (website-pass.js): its passes, and word that somebody signed in
// or out there.
window.addEventListener('message', (event) => {
  const m = event.data;
  if (event.source !== parent || event.origin !== hostOrigin || m?.namespace !== namespace || m.version !== version
    || m.channel !== channel || typeof m.id !== 'string' || m.id.length > 128) return;
  if (m.type === 'pass') { website.answer(m); return; }
  if (m.type !== 'identify' && m.type !== 'sign-out') return;
  const reply = (result) => parent.postMessage({ namespace, version, type: 'result', channel, id: m.id, ...result }, hostOrigin);
  if (m.type === 'sign-out') {
    // Answered first: the chat loads again, and the loader gives up what it still waits for.
    reply({ ok: true, result: { signed_out: true } });
    void website.leave();
    return;
  }
  if (!website.on) { reply({ ok: false, error: 'Sign-in from this website is not switched on for this agent.' }); return; }
  // Nobody who only looks at the page gets an account: they come in when they open the chat.
  if (!windowOpen() && !credential && !website.known()) { reply({ ok: true, result: { signed_in: false } }); return; }
  website.doubt();
  void (async () => {
    while (admitting || refreshing) await (admitting || refreshing).catch(() => {});
    // A sign-in that was under way may have used a pass from before.
    website.doubt();
    await refresh();
    if (website.known() && !website.confirmed) {
      if (website.here) note(NOT_CONFIRMED);
      throw Error(NOT_CONFIRMED);
    }
    return { signed_in: website.confirmed };
  })().then((result) => reply({ ok: true, result }), (error) => reply({ ok: false, error: error.message }));
});

// Signed out, or somebody else came in, in another tab of this browser: this one shows that person's chat no longer.
window.addEventListener('storage', (event) => {
  if (event.key === PERSON_KEY || event.key === null) void website.elsewhere((event.key && event.newValue) || '');
});

// Parent commands run one at a time; a bounded receipt journal replays identical IDs and
// rejects a reused ID with changed input.
const receipts = new Map();
let queue = Promise.resolve();
window.addEventListener('message', (event) => {
  const m = event.data;
  if (event.source !== parent || event.origin !== hostOrigin || m?.namespace !== namespace || m.version !== version
    || m.type !== 'command' || m.channel !== channel) return;
  if (typeof m.id !== 'string' || m.id.length > 128 || typeof m.command !== 'string' || !m.args || typeof m.args !== 'object') return;
  let input;
  try { input = JSON.stringify([m.command, m.args]); if (input.length > 2 * 1024 * 1024) return; } catch { return; }
  const reply = (result) => parent.postMessage({ namespace, version, type: 'result', channel, id: m.id, ...result }, hostOrigin);
  if (receipts.has(m.id)) {
    const previous = receipts.get(m.id);
    if (previous.input !== input) { reply({ ok: false, error: 'Request ID reused with different input' }); return; }
    previous.promise.then(reply);
    return;
  }
  if (receipts.size >= 128) {
    for (const [id, receipt] of receipts) if (receipt.done) { receipts.delete(id); break; }
    if (receipts.size >= 128) { reply({ ok: false, error: 'Too many pending commands' }); return; }
  }
  const entry = { input, done: false };
  entry.promise = queue.then(() => action(m.command, m.args))
    .then((result) => ({ ok: true, result }), (error) => ({ ok: false, error: error.message }))
    .then((value) => { entry.done = true; return value; });
  receipts.set(m.id, entry);
  queue = entry.promise.then(() => {});
  entry.promise.then(reply);
});

window.addEventListener('pagehide', () => {
  if (windowOpen() && root.dataset.session) closedChat.closed(...asItCloses());
  closedChat.stop();
  website.stop();
  wikiReader.destroy();
  browser.end();
  authWatch?.cancel();
  root.disconnectChat?.();
  clearAssets();
  credential = null;
  popup?.close();
});
parent.postMessage({ namespace, version, type: 'ready', channel }, hostOrigin);
readySent = true;
for (const message of early.splice(0)) parent.postMessage(message, hostOrigin);
// Suggestions restored from this visit reach the launcher once the host knows the channel.
renderSuggestions();

// Panels past the chat's edge: while a panel is open on <body> (popover, dialog, chip popup),
// ask the host to grow the frame; when the last one closes, ask it to restore. The popover keeps
// itself open through the resize while body.dataset.frameResizing is set. A hover text fits inside the
// chat and is no panel: a frame resized under the pointer would lose the press that follows.
const BODY_PARTS = new Set(['SCRIPT', 'STYLE', 'TEMPLATE', 'LINK']);
let framePanels = false;
framePanelsOpen = () => framePanels;
requestAnimationFrame(sendZones);
const panelOpen = () => [...document.body.children].some((node) => !BODY_PARTS.has(node.tagName)
  && !node.classList.contains('wa-embed-root') && !node.classList.contains('wa-wiki-reader')
  && node.id !== 'chat-panel' && node.getAttribute('role') !== 'tooltip' && !node.hidden && ((box) => box.width * box.height > 0)(node.getBoundingClientRect()));
new MutationObserver(() => {
  const open = panelOpen();
  if (open === framePanels) return;
  framePanels = open;
  document.body.dataset.frameResizing = 'true';
  setTimeout(() => { delete document.body.dataset.frameResizing; }, 400);
  emit('frame', { grow: open });
  sendZones();
}).observe(document.body, { childList: true });
// Only sanitized UI configuration crosses the bridge; each host tap requests its own local pulse.
void vibrationConfigReady.then(() => emit('vibration-config', { config: getVibrationConfig() }));
emit('theme', { theme: theme === 'light' ? 'light' : 'dark' });
