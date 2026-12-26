// The page behind an outside agent's link (docs/outside-agents/handover.md 6.2). The link's secret
// stands after `#`, so it reaches no server log; it leaves the address bar before this page asks
// the server anything. It shows only what waits for the person (panel-page.js), so it opens fast;
// the whole chat is one press away. A visitor's link opens the one chat it is for, in this tab
// only. The link of a person with an account only names the chat: this page asks for the app's
// sign-in first.
import { requestTouchVibration } from '../components/vibrate/vibrate.js';

const LINK = 'webagent.handover.link';
const sent = window.location.hash.slice(1) || beforeSignIn();
window.history.replaceState(null, '', window.location.pathname);

// Read at once, while the server is asked what the link is for. Who needs it hears of a failure.
const panelPage = import('./panel-page.js');
panelPage.catch(() => {});

const KEPT = 'webagent.handover';
const NOT_VALID = 'This link is not valid. Ask your assistant for a new one.';
const card = document.querySelector('.handover-card');
const frame = document.querySelector('.handover-chat');
const bar = document.querySelector('.handover-bar');
const panel = document.getElementById('chat-panel');

// The colours the person chose in the app, else their system's.
const stored = localStorage.getItem('v3-theme');
const light = stored ? stored === 'light' : matchMedia('(prefers-color-scheme: light)').matches;
document.body.classList.toggle('light-mode', light);
document.documentElement.style.colorScheme = light ? 'light' : 'dark';

// Another link opened in this same tab changes only the part after `#`.
window.addEventListener('hashchange', () => window.location.reload());

/** The link that waited in this tab for a finished sign-in, which reloads the page. */
function beforeSignIn() {
  try { return sessionStorage.getItem(LINK) || ''; } catch { return ''; }
}

function keepLink(link) {
  try {
    if (link) sessionStorage.setItem(LINK, link);
    else sessionStorage.removeItem(LINK);
    return true;
  } catch { return false; }
}

function node(tag, text, className) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (className) element.className = className;
  return element;
}

async function call(path, options = {}) {
  const response = await fetch('/api/v3' + path, { credentials: 'omit', cache: 'no-store', ...options });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Object.assign(Error(data.error || `Request failed (${response.status})`), { status: response.status });
  return data;
}

const step = (name) => call('/handover/' + name, {
  method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ token: sent }),
});

/** A card with nothing left to press. */
function closed(title, text) {
  frame.hidden = true;
  card.hidden = false;
  card.replaceChildren(node('h1', title), node('p', text));
}

/** The one button of a card; `press` leaves the page, or throws what `failed` or else the card
 * then shows. */
function action(label, press, failed) {
  const status = node('p', '', 'handover-error');
  status.setAttribute('role', 'alert');
  const button = node('button', label, 'btn btn-primary');
  button.type = 'button';
  button.addEventListener('click', requestTouchVibration);
  button.addEventListener('click', async () => {
    button.disabled = true;
    status.textContent = '';
    try {
      await press();
    } catch (error) {
      if (failed) { failed(error); return; }
      status.textContent = error.message;
      button.disabled = false;
    }
  });
  return [status, button];
}

/** Who asks. Only the address of a published document is proven; a name is always a claim. */
function heading({ name, host, checked }) {
  const title = node('h1');
  if (checked) title.append(node('strong', host), ', which calls itself ', node('strong', name), ', needs you');
  else title.append(node('strong', name), ' (unverified name) needs you');
  return title;
}

const warning = ({ name, host, checked }) => `What you type here goes to the visitor connection of ${name} (${checked ? host : 'address not checked'}), not to an account of yours. `
  + 'Whoever sent you this link can then use it through that connection. Only continue if you started this yourself.';

function visitorCard(shown) {
  const outside = { name: shown.outside_name, host: shown.outside_host, checked: shown.outside_checked === true };
  const chat = node('p', 'In the chat with ');
  chat.append(node('strong', shown.agent_name || 'this agent'), ':');
  card.replaceChildren(heading(outside), chat, node('p', shown.need, 'handover-need'), ...action('Open', async () => {
    const page = { ...await step('visit'), outside };
    keep(page);
    await visitorPage(page).catch(notLoaded);
  }), node('p', 'Only open this if you asked your assistant to do something.', 'handover-quiet'));
}

/** Who is signed in here with an account, or null; a guest has none. */
async function account() {
  try {
    const me = await call('/auth/me', { credentials: 'same-origin' });
    return me.role === 'guest' ? null : me;
  } catch (error) {
    if (error.status === 401) return null;
    throw error;
  }
}

function signInCard() {
  card.replaceChildren(node('h1', 'An assistant you connected needs you'), node('p', 'Sign in to see what it needs.'), ...action('Sign in', async () => {
    const { showSignIn } = await import('../shell/sign-in/sign-in.js');
    await showSignIn({ guest: false });
  }));
}

const chatAddress = (id) => '/app?session_id=' + encodeURIComponent(id);

/** What waits in chat `id` of the person signed in as `me`, over the app's own sign-in. */
async function accountPage(id, me) {
  const [{ showPanels }, { api }] = await Promise.all([panelPage, import('../shell/api.js')]);
  const full = node('a', 'Open the full chat', 'btn');
  full.href = chatAddress(id);
  showPanels(card, {
    sessionId: id, me, request: api, full, title: (name) => [node('strong', name), ' needs you'],
    failed: (error) => {
      if (error.status === 401) signInCard();
      else if (error.status === 403 || error.status === 404) closed('This chat is not available', 'It was deleted or belongs to another account.');
      else notLoaded();
    },
  });
}

function notLoaded() {
  closed('The page could not be loaded', 'Check your connection, then try again.');
  card.append(...action('Try again', () => window.location.reload()));
}

/** Keep for this tab only: a reload goes on, closing the tab ends it. */
function keep(page) {
  try { sessionStorage.setItem(KEPT, JSON.stringify(page)); } catch { /* storage blocked */ }
}

/** What waits in the chat of a visitor's opened link, and the way to the whole chat. A failure
 * leaves a card, never an empty page: the link is spent by then, but this tab holds the
 * credential, so a reload goes on. */
async function visitorPage(page) {
  const authorization = { Authorization: 'Bearer ' + page.credential };
  let over = false, stop = () => {};
  const end = () => {
    if (over) return;
    over = true;
    stop();
    try { sessionStorage.removeItem(KEPT); } catch { /* storage blocked */ }
    panel.disconnectChat?.();
    panel.replaceChildren();
    closed('This page has ended', 'Ask your assistant for a new link.');
  };
  const request = async (path, method = 'GET', body) => {
    try {
      return await call(path, {
        method, headers: { 'Content-Type': 'application/json', ...authorization },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
    } catch (error) {
      if (error.status === 401) end();
      throw error;
    }
  };
  const failed = () => {
    if (over) return;
    over = true;
    stop();
    panel.disconnectChat?.();
    notLoaded();
  };
  const [status, full] = action('Open the full chat', async () => {
    const { showFullChat } = await import('./full-chat.js');
    const stopChat = await showFullChat({
      page, panel, bar, request, authorization, warning: warning(page.outside),
      ready: () => {
        // The page can end while the chat's files are on their way; its card stays then.
        if (over) throw Error('This page has ended');
        stop();
        card.hidden = true;
        frame.hidden = false;
      },
    });
    if (over) stopChat();
    else stop = stopChat;
  }, failed);
  full.className = 'btn';
  const below = node('div', '', 'handover-full');
  below.append(status, full);
  const { showPanels } = await panelPage;
  stop = showPanels(card, {
    sessionId: page.session_id, me: { user_id: page.user_id }, request, warning: warning(page.outside), full: below,
    title: () => [...heading(page.outside).childNodes], failed,
  });
}

async function start() {
  try {
    if (sent) {
      if (sent !== beforeSignIn()) keepLink('');
      const shown = await step('inspect');
      if (shown.who === 'visitor') return visitorCard(shown);
      const me = await account();
      // The link works once, so it waits in this tab until somebody is signed in.
      if (!me) { keepLink(sent); return signInCard(); }
      const { session_id: id } = await step('open');
      keepLink('');
      keep({ account: true, session_id: id });
      return await accountPage(id, me).catch(notLoaded);
    }
  } catch (error) {
    keepLink('');
    return closed('This link cannot be opened', error.message);
  }
  let page = null;
  try { page = JSON.parse(sessionStorage.getItem(KEPT)); } catch { /* storage blocked */ }
  if (!page?.credential && !page?.account) return closed('This link cannot be opened', NOT_VALID);
  try {
    if (page.credential) return await visitorPage(page);
    const me = await account();
    return me ? await accountPage(page.session_id, me) : signInCard();
  } catch {
    return notLoaded();
  }
}

void start();
