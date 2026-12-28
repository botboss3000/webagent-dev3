// The page behind an outside agent's link (docs/outside-agents/handover.md 6.2). The link's secret
// stands after `#`, so it reaches no server log; it leaves the address bar before this page asks
// the server anything. It shows only what waits for the person (panel-page.js), so it opens fast;
// the whole chat is one press away. A visitor's link opens the one chat it is for, in this tab
// only, as soon as somebody looks at the page. The link of a person with an account only names the
// chat: this page asks for the app's sign-in first.
import { button as press, node, plainPage } from '../connect/parts.js';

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

async function call(path, options = {}) {
  const response = await fetch('/api/v3' + path, { credentials: 'omit', cache: 'no-store', ...options });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Object.assign(Error(data.error || `Request failed (${response.status})`), { status: response.status });
  return data;
}

const step = (name) => call('/handover/' + name, {
  method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ token: sent }),
});

/** A page of its own: nobody has said yet which app asks. */
function page(title, text, ...more) {
  frame.hidden = true;
  card.hidden = false;
  plainPage(card, title, text, ...more);
}

/** Why a link opens nothing: the reason is the title, and what to do stands below it. */
function closed(reason) {
  const [title, ...rest] = reason.split('. ');
  page(title.replace(/\.$/, ''), rest.join('. '));
}

/** The one button of a card; `act` leaves the page, or throws what `failed` or else the card
 * then shows. */
function action(label, act, failed, className = 'btn btn-primary') {
  const status = node('p', '', 'connect-error');
  status.setAttribute('role', 'alert');
  const button = press(label, async () => {
    button.disabled = true;
    status.textContent = '';
    try {
      await act();
    } catch (error) {
      if (failed) { failed(error); return; }
      status.textContent = error.message;
      button.disabled = false;
    }
  }, className);
  return [status, button];
}

/** Once somebody looks at the page: a browser may load it unseen, and the link works once. */
const looked = () => new Promise((resolve) => {
  const look = () => {
    if (document.hidden) return;
    document.removeEventListener('visibilitychange', look);
    resolve();
  };
  document.addEventListener('visibilitychange', look);
  look();
});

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
  page('An assistant you connected needs you', 'Sign in to see what it needs.', ...action('Sign in', async () => {
    const { showSignIn } = await import('../shell/sign-in/sign-in.js');
    await showSignIn({ guest: false });
  }));
}

const chatAddress = (id) => '/app?session_id=' + encodeURIComponent(id);

/** What waits in chat `id` of the person signed in as `me`, over the app's own sign-in. */
async function accountPage(id, me) {
  const [{ showPanels }, { api }] = await Promise.all([panelPage, import('../shell/api.js')]);
  const full = node('a', 'Open the full chat', 'connect-link');
  full.href = chatAddress(id);
  showPanels(card, {
    sessionId: id, me, request: api, full,
    failed: (error) => {
      if (error.status === 401) signInCard();
      else if (error.status === 403 || error.status === 404) closed('This chat is not available. It was deleted or belongs to another account.');
      else notLoaded();
    },
  });
}

function notLoaded() {
  page('The page could not be loaded', 'Check your connection, then try again.', ...action('Try again', () => window.location.reload()));
}

/** Keep for this tab only: a reload goes on, closing the tab ends it. */
function keep(opened) {
  try { sessionStorage.setItem(KEPT, JSON.stringify(opened)); } catch { /* storage blocked */ }
}

/** What waits in the chat of a visitor's opened link, and the way to the whole chat. A failure
 * leaves a card, never an empty page: the link is spent by then, but this tab holds the
 * credential, so a reload goes on. */
async function visitorPage(opened) {
  const authorization = { Authorization: 'Bearer ' + opened.credential };
  let over = false, stop = () => {};
  const end = () => {
    if (over) return;
    over = true;
    stop();
    try { sessionStorage.removeItem(KEPT); } catch { /* storage blocked */ }
    panel.disconnectChat?.();
    panel.replaceChildren();
    closed('This page has ended. Ask your assistant for a new link.');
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
    const [{ showFullChat }, { secretWarning, origin }] = await Promise.all([import('./full-chat.js'), panelPage]);
    const stopChat = await showFullChat({
      page: opened, panel, bar, request, authorization, back: origin(opened.outside), warning: secretWarning(opened.outside),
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
  }, failed, 'connect-link');
  const below = node('div', '', 'handover-full');
  below.append(status, full);
  const { showPanels } = await panelPage;
  stop = showPanels(card, {
    sessionId: opened.session_id, me: { user_id: opened.user_id }, request, visitor: true, full: below, failed,
  });
}

async function start() {
  try {
    if (sent) {
      if (sent !== beforeSignIn()) keepLink('');
      const shown = await step('inspect');
      if (shown.who === 'visitor') {
        await looked();
        const opened = { ...await step('visit'), outside: { name: shown.outside_name, host: shown.outside_host, checked: shown.outside_checked === true } };
        keep(opened);
        return await visitorPage(opened).catch(notLoaded);
      }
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
    return closed(error.message);
  }
  let kept = null;
  try { kept = JSON.parse(sessionStorage.getItem(KEPT)); } catch { /* storage blocked */ }
  if (!kept?.credential && !kept?.account) return closed(NOT_VALID);
  try {
    if (kept.credential) return await visitorPage(kept);
    const me = await account();
    return me ? await accountPage(kept.session_id, me) : signInCard();
  } catch {
    return notLoaded();
  }
}

void start();
