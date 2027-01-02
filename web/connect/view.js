// What the connect page shows (docs/outside-agents.md): a person allows an outside agent, or continues
// without an account where the agent takes visitors. The server says what to show; every name comes from
// the app that asks or from an agent's owner, so it is only ever set as text. The
// general link leads to the app's own agent. Allow sends back what was shown, sealed by the server.
// The Components page draws the same view with sample answers (admin/pages/components/connect-demo.js).
import { brand } from '../shared-assets/brand/brand.js';
import { createChoiceCards } from '../components/config-controls/config-controls.js';
import { passkeyReauth, passkeysSupported } from '../components/passkey/passkey.js';
import { appTile, button, icons, middle, node, unverified, warning } from './parts.js';

// Long enough to read who is connected.
const SHOWN_MS = 1500;
const WAYS = [
  { value: 'mcp_agent', title: 'Ask this agent', hint: 'It sends messages; the agent does the work and answers.' },
  { value: 'mcp_tools', title: 'Use its tools directly', hint: 'It does the thinking itself and runs the agent’s tools.' },
];

const quiet = (text) => node('p', text, 'connect-quiet');
/** The asking app at the start of a sentence. Only the address of a published document is proven. */
const appName = (client) => (client.checked ? client.host : 'This app');
const returnsTo = (client) => (client.loopback ? 'a program on this computer' : client.return_host);
const day = (seconds) => new Date(seconds * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'long', day: 'numeric' });

function line(role) {
  const status = node('p', '', 'connect-error');
  status.setAttribute('role', role);
  return status;
}

/** What the connection may do, in the order a person needs it. */
function rights({ way, level, guard_on: guard }) {
  const list = node('ul');
  const lines = way === 'mcp_tools'
    ? [`It can use all the tools your level (${level}) has with this agent, as you.`,
      'It can read this agent’s instructions if your level can, and your other chats with this agent.']
    : [`It can send messages to this agent as you (${level}). They count toward your message allowance.`,
      'The agent runs tools for it.'];
  lines.push('This agent’s approval mode decides what asks you first.', guard ? 'Critical tools always ask you.'
    : 'The Tool guard is off for your level, so in Auto mode nothing asks you first.');
  list.append(...lines.map((text) => node('li', text)));
  return list;
}

/**
 * Draws the page into `main` for the request `query`. `call(path, method, body)` asks the server,
 * `session()` renews what identifies this browser, `signInForm(options)` gives the form (createAccountSignIn) and
 * `go(address)` leaves the page; `returnAfter` 0 leaves only on a press.
 */
export function mountConnect({ main, query, call, session = async () => {}, signInForm, go, returnAfter = SHOWN_MS }) {
  // One form for the whole visit, so choosing a way keeps what is typed in it.
  let form = null;
  function theForm(agent = '') {
    if (form) return form;
    form = node('section', '', 'connect-part');
    const title = node('h2', 'Sign in');
    form.append(title, signInForm({
      forgot: true,
      agent,
      onMode: (register) => { title.textContent = register ? 'Create an account' : 'Sign in'; },
      onSignedIn: async () => { form = null; await session(); await load(); },
    }));
    return form;
  }
  // The way the person picked; signing in keeps it.
  let picked = null;
  // The app's icon once the server has it: null while asked, '' when there is none.
  let icon = null;
  let drawn = false;
  let loads = 0;

  /** Asked apart, because the app's own site may be slow; the tile keeps its place meanwhile. */
  async function findIcon(client) {
    if (icon !== null || !client.checked) return;
    icon = await call('/oauth/consent/icon', 'POST', { query }).then((found) => found.icon || '', () => '');
    if (!icon.startsWith('data:image/')) icon = '';
    main.querySelector('.connect-icon')?.replaceWith(appTile(client, icon));
  }

  const pictures = ({ client, agent }) => icons({ client, agent, icon });

  function head(shown) {
    const { client, agent } = shown;
    const parts = [pictures(shown), node('h1', `Connect ${client.checked ? client.host : 'an app'} to ${agent ? agent.name : brand.name}`)];
    if (!client.checked) parts.push(unverified(client));
    if (shown.account) parts.push(middle(`Signed in as ${shown.account.username}`));
    return parts;
  }

  function show(...parts) {
    main.replaceChildren(...parts.filter(Boolean));
    // The first view leaves the focus alone; a later one starts at its heading.
    const title = main.querySelector('h1');
    title.tabIndex = -1;
    if (drawn) title.focus();
    drawn = true;
  }

  const cancel = (shown, className) => button('Cancel', () => go(shown.deny_url), className);

  /** Allowed: says as whom, then goes back by itself, which hands the app its connection. */
  function connected(shown, who, redirect) {
    const { client, agent } = shown;
    const said = node('p', `${appName(client)} can now use `, 'connect-middle');
    said.append(node('strong', agent.name), '.');
    show(pictures(shown), node('h1', `You are connected as ${who}`), said,
      middle(`Returning to ${returnsTo(client)}…`), button('Return now', () => go(redirect), 'btn btn-primary'));
    if (returnAfter) setTimeout(() => go(redirect), returnAfter);
  }

  /** Asking or using the tools: a question only where both are open to this person. */
  function ways(shown) {
    if ((shown.ways || []).length < 2) return null;
    const cards = createChoiceCards({ label: 'What it may do', value: shown.way, options: WAYS.filter((one) => shown.ways.includes(one.value)),
      onChange: async (way) => { picked = way; await load(); main.querySelector('.connect-ways input:checked')?.focus(); } });
    cards.element.classList.add('connect-ways');
    return cards.element;
  }

  /** Signed out: the form, and below it going on without an account where the agent allows it. */
  function signedOut(shown) {
    const parts = [...head(shown), theForm(shown.sign_in_at)];
    if (shown.visitor) parts.push(node('div', 'or', 'connect-or'), ...visitor(shown));
    show(...parts, cancel(shown, 'connect-link'));
  }

  /** Somebody without an account; a visitor this browser was before comes first. */
  function visitor(shown) {
    const { client } = shown;
    const status = line('alert');
    const actions = node('div', '', 'connect-choices');
    // Two presses would make two guests, so every button waits for the answer.
    const waiting = (on) => { for (const one of main.querySelectorAll('.connect-choices button, .connect-link')) one.disabled = on; };
    const proceed = (visit) => async () => {
      waiting(true);
      status.textContent = '';
      try {
        const { redirect } = await call('/oauth/consent/visitor', 'POST', { request: shown.request, line: visit });
        connected(shown, 'a visitor', redirect);
      } catch (error) {
        status.textContent = error.message;
        waiting(false);
      }
    };
    const visits = shown.earlier_visitors || [];
    // The time only tells several visits apart.
    const exact = { dateStyle: 'medium', ...(visits.length > 1 ? { timeStyle: 'short' } : {}) };
    actions.append(...visits.map((one) => {
      const used = new Date(one.last_used_at * 1000).toLocaleString(undefined, exact);
      return button(`Continue as the visitor you were (last used ${used})`, proceed(one.line));
    }), button(visits.length ? 'Start as a new visitor' : 'Continue as visitor', proceed(null)));
    const may = shown.way === 'mcp_tools' ? 'can use the tools a visitor has with this agent' : 'can send messages to this agent, within the limits for visitors';
    return [ways(shown), actions, status,
      quiet(`No account needed. ${appName(client)} ${may}, and it can open the approval links it gets for you. This agent’s approval mode decides what asks you first. `
        + (shown.guard_on ? 'Critical tools always ask you.' : 'The Tool guard is off for visitors, so in Auto mode nothing asks you first.')),
      quiet(`You will return to ${returnsTo(client)}. It ends on ${day(shown.ends_at)}. Continue only if you just started this yourself.`)];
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
      const use = button('Use a passkey', () => run(use, () => passkeyReauth(call)));
      panel.append(use);
    }
    // A password is no proof for an account whose only second factor is a passkey.
    if (factors.passkeys === 0 || factors.totp) {
      const proof = node('form', '', 'connect-confirm');
      const field = (label, type, autocomplete) => {
        const box = node('label', label, 'connect-field');
        const input = Object.assign(node('input'), { className: 'ac-input ac-input-lg', type, autocomplete, maxLength: 1024 });
        box.append(input);
        proof.append(box);
        return input;
      };
      const password = field('Current password', 'password', 'current-password');
      const code = factors.totp ? field('Code from your authenticator app (or a recovery code)', 'text', 'one-time-code') : null;
      const send = button('Confirm and allow', () => {}, 'btn btn-primary');
      send.type = 'submit';
      proof.append(send);
      proof.onsubmit = (event) => {
        event.preventDefault();
        // Nothing typed sends no code, which is not counted as a wrong try.
        const typed = code?.value.trim() || '';
        const digits = typed.replace(/\s+/g, '');
        const second = !typed ? {} : /^\d{6}$/.test(digits) ? { code: digits } : { recovery_code: typed };
        void run(send, () => call('/auth/reauth', 'POST', { password: password.value, ...second }));
      };
      panel.append(proof);
    }
    return panel;
  }

  function ready(shown) {
    const status = line('alert');
    const send = async () => {
      const { redirect } = await call('/oauth/consent/approve', 'POST', { request: shown.request });
      connected(shown, shown.account.username, redirect);
    };
    const actions = node('div', '', 'connect-actions');
    const allow = button('Allow', async () => {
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
    }, 'btn btn-primary');
    actions.append(cancel(shown), allow);
    show(...head(shown), ways(shown), rights(shown),
      shown.administrator && warning(shown.way === 'mcp_tools' ? 'You are an administrator. This includes administrator tools.'
        : 'You are an administrator. By asking this agent, it can make it use administrator tools.'),
      quiet(`You will return to ${returnsTo(shown.client)}. It ends on ${day(shown.ends_at)}, and you can cancel it any time under Manage account, Connected agents. Continue only if you just started this yourself.`),
      status, actions);
  }

  function refused(error) {
    show(node('h1', 'This cannot be connected'), node('p', error.message, 'connect-middle'),
      error.data?.deny_url && button('Go back to the app', () => go(error.data.deny_url)));
  }

  /** Asks what to show, for the way that was picked, if any. */
  async function load() {
    const mine = ++loads;
    let shown;
    try {
      shown = await call('/oauth/consent/preview', 'POST', { query, ...(picked ? { way: picked } : {}) });
    } catch (error) {
      if (mine !== loads) return;
      refused(error);
      return;
    }
    if (mine !== loads) return;
    if (shown.state === 'ready') ready(shown);
    else signedOut(shown);
    void findIcon(shown.client);
  }

  void session().then(() => load(null));
}
