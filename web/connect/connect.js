// The page where a person allows an outside agent, or continues without an account where the agent
// takes visitors (docs/outside-agents.md). The server reads the request in this page's address and
// says what to show. Every name comes from the app that asks, so it is only ever set as text. Allow
// sends back what was shown, sealed by the server; the browser then goes to the address the server
// gives.
import { showSignIn } from '../shell/sign-in/sign-in.js';
import { requestTouchVibration } from '../components/vibrate/vibrate.js';
import { passkeyReauth, passkeysSupported } from '../components/passkey/passkey.js';

// The colours the person chose in the app, as the shell stores them.
document.body.classList.toggle('light-mode', localStorage.getItem('v3-theme') === 'light');
const main = document.querySelector('.connect');
let csrf = '';

async function call(path, method = 'GET', body) {
  const response = await fetch('/api/v3' + path, {
    method, credentials: 'same-origin', cache: 'no-store',
    headers: { 'Content-Type': 'application/json', ...(csrf ? { 'x-csrf-token': csrf } : {}) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Object.assign(Error(data.error || `Request failed (${response.status})`), { status: response.status, data });
  return data;
}

function node(tag, text, className) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (className) element.className = className;
  return element;
}

function button(label, primary, press) {
  const element = node('button', label, primary ? 'btn btn-primary' : 'btn');
  element.type = 'button';
  element.addEventListener('click', requestTouchVibration);
  element.addEventListener('click', press);
  return element;
}

const go = (address) => window.location.assign(address);
const strong = (text) => node('strong', text);

/** Who asks. Only the address of a published document is proven; a name is always a claim. */
function heading(client, agent) {
  const title = node('h1');
  if (client.checked) title.append('Connect ', strong(client.host), ', which calls itself ', strong(client.name), ', to ', strong(agent));
  else title.append('Connect an app that calls itself ', strong(client.name), ' to ', strong(agent));
  return title;
}

/** What the connection may do, in the order a person needs it. */
function rights(shown) {
  const list = node('ul');
  const add = (text) => list.append(node('li', text));
  const { visitor } = shown;
  const you = visitor ? '' : `${shown.account.username}, ${shown.level}`;
  if (visitor) {
    add(shown.way === 'mcp_tools'
      ? 'It can use the tools a visitor has with this agent.'
      : 'It can send messages to this agent, within the limits for visitors. The agent runs tools for it.');
  } else if (shown.way === 'mcp_tools') {
    add(`It can use all the tools your level has with this agent, as you (${you}).`);
    add('It can read this agent’s instructions if your level can, and your other chats with this agent.');
  } else {
    add(`It can send messages to this agent as you (${you}). They count toward your message allowance.`);
    add('The agent runs tools for it.');
  }
  add('This agent’s approval mode decides what asks you first.');
  add(shown.guard_on
    ? 'Critical tools always ask you.'
    : `The Tool guard is off for ${visitor ? 'visitors' : 'your level'}, so in Auto mode nothing asks you first.`);
  return list;
}

function until(seconds) {
  const date = new Date(seconds * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'long', day: 'numeric' });
  return `It ends on ${date}.`;
}

/** The password (with a code where the account uses one) or a passkey, before an administrator's Allow. */
async function confirmPanel(allow, status) {
  const factors = await call('/auth/second-factors');
  const panel = node('div', '', 'connect-confirm');
  panel.append(node('p', 'Confirm it is you first.'));
  const run = async (press, proof) => {
    press.disabled = true;
    status.textContent = '';
    try {
      await proof();
      await allow();
    } catch (error) {
      status.textContent = error.message;
    } finally {
      press.disabled = false;
    }
  };
  if (factors.passkeys > 0 && passkeysSupported()) {
    const use = button('Use a passkey', false, () => run(use, () => passkeyReauth(call)));
    panel.append(use);
  }
  // A password is no proof for an account whose only second factor is a passkey.
  if (factors.passkeys === 0 || factors.totp) {
    const form = node('form', '', 'connect-confirm');
    const field = (label, type, autocomplete) => {
      const box = node('label', label);
      const input = Object.assign(document.createElement('input'), { type, autocomplete, maxLength: 1024 });
      box.append(input);
      form.append(box);
      return input;
    };
    const password = field('Current password', 'password', 'current-password');
    const code = factors.totp ? field('Code from your authenticator app (or a recovery code)', 'text', 'one-time-code') : null;
    const send = button('Confirm and allow', true, () => {});
    send.type = 'submit';
    form.append(send);
    form.onsubmit = (event) => {
      event.preventDefault();
      // Nothing typed sends no code, which is not counted as a wrong try.
      const typed = code?.value.trim() || '';
      const digits = typed.replace(/\s+/g, '');
      const second = !typed ? {} : /^\d{6}$/.test(digits) ? { code: digits } : { recovery_code: typed };
      void run(send, () => call('/auth/reauth', 'POST', { password: password.value, ...second }));
    };
    panel.append(form);
  }
  return panel;
}

/** Who asks for what, above the lines only one kind of person reads. */
function introduction(shown) {
  const parts = [heading(shown.client, shown.agent.name)];
  if (!shown.client.checked) parts.push(node('p', 'WebAgent could not check who this is.', 'connect-warning'));
  return [...parts, rights(shown)];
}

/** Where it leads, until when, and the warning above every choice. */
function closing({ client, visitor, ends_at: end }) {
  return [
    node('p', client.loopback ? 'You will return to a program on this computer.' : `You will return to ${client.return_host}.`),
    // A visitor has no account page to cancel it on.
    node('p', until(end) + (visitor ? '' : ' You can cancel it any time under Manage account, Connected agents.'), 'connect-quiet'),
    node('p', 'Continue only if you just started this yourself.'),
  ];
}

function errorLine() {
  const status = node('p', '', 'connect-error');
  status.setAttribute('role', 'alert');
  return status;
}

/** Signed out, on an agent that takes visitors. A visitor this browser was before comes first. */
function visitor(shown) {
  const status = errorLine();
  const actions = node('div', '', 'connect-choices');
  const waiting = (on) => { for (const one of actions.querySelectorAll('button')) one.disabled = on; };
  // Two presses would make two guests, so every button waits for the answer.
  const proceed = (line) => async () => {
    waiting(true);
    status.textContent = '';
    try {
      const { redirect } = await call('/oauth/consent/visitor', 'POST', { request: shown.request, line });
      go(redirect);
    } catch (error) {
      status.textContent = error.message;
      waiting(false);
    }
  };
  const visits = shown.earlier_visitors || [];
  // The time only tells several visits apart.
  const exact = { dateStyle: 'medium', ...(visits.length > 1 ? { timeStyle: 'short' } : {}) };
  const choices = visits.map((one) => {
    const used = new Date(one.last_used_at * 1000).toLocaleString(undefined, exact);
    return [`Continue as the visitor you were (last used ${used})`, proceed(one.line)];
  });
  // A finished sign-in reloads this page, whose address still holds the request.
  const signIn = ['Sign in', () => { waiting(true); showSignIn({ guest: false }).catch((error) => { status.textContent = error.message; waiting(false); }); }];
  if (choices.length) choices.push(['Start as a new visitor', proceed(null)], signIn);
  else choices.push(signIn, ['Continue as visitor', proceed(null)]);
  choices.push(['Cancel', () => go(shown.deny_url)]);
  actions.append(...choices.map(([label, press], at) => button(label, at === 0, press)));
  main.replaceChildren(...introduction(shown),
    node('p', 'A visitor has no account. The app that connects can open the approval links it gets for this visitor.'),
    ...closing(shown), status, actions);
}

function ready(shown) {
  const status = errorLine();
  const parts = introduction(shown);
  if (shown.administrator) {
    parts.push(node('p', shown.way === 'mcp_tools'
      ? 'You are an administrator. This includes administrator tools.'
      : 'You are an administrator. By asking this agent, it can make it use administrator tools.', 'connect-warning'));
  }
  parts.push(...closing(shown));

  const send = async () => {
    const { redirect } = await call('/oauth/consent/approve', 'POST', { request: shown.request });
    go(redirect);
  };
  const actions = node('div', '', 'connect-actions');
  const allow = button('Allow', true, async () => {
    allow.disabled = true;
    status.textContent = '';
    try {
      await send();
    } catch (error) {
      if (error.data?.reauth) {
        try {
          const panel = await confirmPanel(send, status);
          allow.hidden = true;
          actions.before(panel);
          panel.querySelector('input, button')?.focus();
          return;
        } catch (failure) {
          status.textContent = failure.message;
        }
      } else {
        status.textContent = error.message;
      }
      allow.disabled = false;
    }
  });
  actions.append(button('Cancel', false, () => go(shown.deny_url)), allow);
  main.replaceChildren(...parts, status, actions);
}

function refused(error) {
  const parts = [node('h1', 'This cannot be connected'), node('p', error.message)];
  if (error.data?.deny_url) parts.push(button('Go back to the app', false, () => go(error.data.deny_url)));
  main.replaceChildren(...parts);
}

async function start() {
  try {
    // A signed-out browser has no request token and needs none to look.
    csrf = (await call('/auth/me').catch(() => ({}))).csrf_token || '';
    const shown = await call('/oauth/consent/preview', 'POST', { query: window.location.search });
    if (shown.state === 'ready') return ready(shown);
    if (shown.visitor) return visitor(shown);
    const { client } = shown;
    main.replaceChildren(node('h1', 'Sign in to continue'), node('p', client.checked ? client.host : client.name));
    // A finished sign-in reloads this page, whose address still holds the request.
    await showSignIn({ guest: false });
  } catch (error) {
    refused(error);
  }
}

void start();
