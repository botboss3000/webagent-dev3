// The page behind an outside agent's link (docs/outside-agents/handover.md 6.2). The link's secret
// stands after `#`, so it reaches no server log; it leaves the address bar before this page asks
// the server anything. A visitor's link opens the one chat it is for, in this tab only. The link
// of a person with an account only names the chat, and the app's own sign-in decides: this page
// asks for it first, as the app would open a signed-out browser on another agent's chat.
const LINK = 'webagent.handover.link';
const sent = window.location.hash.slice(1) || beforeSignIn();
window.history.replaceState(null, '', window.location.pathname);

import { requestTouchVibration } from '../components/vibrate/vibrate.js';

const KEPT = 'webagent.handover';
const RECHECK_MS = 10_000;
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

/** The one button of a card; `press` leaves the page, or throws what the card then shows. */
function action(label, press) {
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
    // This tab only: a reload goes on, closing the tab ends it.
    try { sessionStorage.setItem(KEPT, JSON.stringify(page)); } catch { /* storage blocked */ }
    await openChat(page);
  }), node('p', 'Only open this if you asked your assistant to do something.', 'handover-quiet'));
}

/** Whether somebody with an account is signed in here; a guest has none. */
async function hasAccount() {
  try {
    return (await call('/auth/me', { credentials: 'same-origin' })).role !== 'guest';
  } catch (error) {
    if (error.status === 401) return false;
    throw error;
  }
}

async function accountCard() {
  const [status, button] = action('Open the chat', async () => {
    // The link works once, so it is not spent before the sign-in. Without storage the app asks.
    if (!await hasAccount() && keepLink(sent)) {
      const { showSignIn } = await import('../shell/sign-in/sign-in.js');
      await showSignIn({ guest: false });
      return;
    }
    const { session_id: id } = await step('open');
    keepLink('');
    window.location.assign('/app?session_id=' + encodeURIComponent(id));
  });
  card.replaceChildren(node('h1', 'An assistant you connected needs you'), node('p', 'Open the chat to see what it needs.'), status, button);
  // Back from the sign-in: the button was pressed before it.
  if (beforeSignIn() && await hasAccount()) button.click();
}

/** Whether the page has ended or could not show its chat: nothing asks the server any more. */
let over = false;

/** The one way to the chat. A failure leaves a card, never an empty page: the link is spent by
 * then, but this tab holds the credential, so a reload goes on. */
async function openChat(page) {
  try {
    await showChat(page);
  } catch {
    if (over) return;
    over = true;
    panel.disconnectChat?.();
    closed('The chat could not be loaded', 'Check your connection, then try again.');
    card.append(...action('Try again', () => window.location.reload()));
  }
}

async function showChat(page) {
  const { credential, outside } = page;
  // Read only now: a page somebody just looks at needs none of the chat.
  const [{ mountChat }, { createFetchStream }, { seedChatConfig }] = await Promise.all([
    import('../chat/chat.js'), import('../chat/core/fetch-stream.js'), import('../components/chat-config/chat-config.js'),
  ]);
  const authorization = { Authorization: 'Bearer ' + credential };
  const pictures = new Map();
  let timer = 0;

  const end = (text) => {
    if (over) return;
    over = true;
    clearInterval(timer);
    try { sessionStorage.removeItem(KEPT); } catch { /* storage blocked */ }
    panel.disconnectChat?.();
    panel.replaceChildren();
    for (const url of pictures.values()) URL.revokeObjectURL(url);
    closed('This page has ended', text);
  };
  const request = async (path, method = 'GET', body) => {
    try {
      return await call(path, {
        method, headers: { 'Content-Type': 'application/json', ...authorization },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
    } catch (error) {
      if (error.status === 401) end('Ask your assistant for a new link.');
      throw error;
    }
  };

  let asked = 0;
  const check = async () => {
    if (over || document.hidden) return;
    const mine = ++asked;
    const answer = await request('/handover/waiting').catch(() => null);
    if (!answer || over || mine !== asked) return;
    bar.toggleAttribute('data-waiting', Boolean(answer.waiting));
    const text = answer.waiting ? `Waiting for you: ${answer.waiting.need}`
      : `Nothing is waiting for you now. You can go back to ${outside.name}.`;
    if (bar.textContent !== text) bar.textContent = text;
  };

  const layout = matchMedia('(max-width: 800px)').matches ? 'mobile' : 'desktop';
  seedChatConfig({ agent: page.agent_id, profile: layout, docs: page.web_chat[layout] });
  card.hidden = true;
  frame.hidden = false;
  // Not the app's own chat column: it changes no address and holds no screen lock.
  panel.dataset.chatSecondary = 'yes';
  panel.secretWarning = warning(outside);
  await mountChat(panel, layout, page.agent_id, {
    connect: false,
    // Nothing of this chat stays in the browser when the tab is closed.
    keepCopy: false,
    welcome: null,
    me: { user_id: page.user_id, is_guest: true, is_admin: false },
    request,
    createStream: (url) => createFetchStream(url, { headers: () => authorization }),
    resolveAsset: async (url) => {
      if (pictures.has(url)) return pictures.get(url);
      const response = await fetch(url, { credentials: 'omit', headers: authorization });
      if (!response.ok) throw Error('Attachment access denied');
      const address = URL.createObjectURL(await response.blob());
      pictures.set(url, address);
      return address;
    },
    onRuns: () => void check(),
  }, null, page.agent || { name: 'Agent' });
  timer = setInterval(check, RECHECK_MS);
  document.addEventListener('visibilitychange', () => void check());
  void check();
  await panel.attachChat({ id: page.session_id, agent_id: page.agent_id });
}

async function start() {
  if (sent) {
    try {
      if (sent !== beforeSignIn()) keepLink('');
      const shown = await step('inspect');
      if (shown.who === 'visitor') visitorCard(shown);
      else await accountCard();
    } catch (error) {
      keepLink('');
      closed('This link cannot be opened', error.message);
    }
    return;
  }
  let page = null;
  try { page = JSON.parse(sessionStorage.getItem(KEPT)); } catch { /* storage blocked */ }
  if (!page?.credential) return closed('This link cannot be opened', NOT_VALID);
  await openChat(page);
}

void start();
