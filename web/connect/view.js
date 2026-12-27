// What the connect page shows (docs/outside-agents.md): a person allows an outside agent, or continues
// without an account where the agent takes visitors. The server says what to show; every name comes from
// the app that asks or from an agent's owner, so it is only ever set as text. On the common link the
// person first finds the agent by name. Allow sends back what was shown, sealed by the server.
// The Components page draws the same view with sample answers (admin/gallery/connect-demo.js).
import { brand } from '../shared-assets/brand/brand.js';
import { agentAvatarElement, agentBackground, agentLetter } from '../components/agent-avatar/agent-avatar.js';
import { createChoiceCards } from '../components/config-controls/config-controls.js';
import { createSearchField } from '../components/search-field/search-field.js';
import { passkeyReauth, passkeysSupported } from '../components/passkey/passkey.js';
import { requestTouchVibration } from '../components/vibrate/vibrate.js';

// Long enough to read who is connected.
const SHOWN_MS = 1500;
const SEARCH_MS = 250;
const WAYS = [
  { value: 'mcp_agent', title: 'Ask this agent', hint: 'It sends messages; the agent does the work and answers.' },
  { value: 'mcp_tools', title: 'Use its tools directly', hint: 'It does the thinking itself and runs the agent’s tools.' },
];
const drawing = (size, body) => `<svg ${size} fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
const ARROW = drawing('width="68" height="16" viewBox="0 0 68 16"', '<path d="M2 8h58" stroke-dasharray="4 5"/><path d="M59 2l6 6-6 6"/>');
const QUESTION = drawing('width="30" height="30" viewBox="0 0 24 24"', '<path d="M9 9a3 3 0 1 1 4 2.8c-.7.3-1 .8-1 1.7M12 17h.01"/>');

function node(tag, text, className) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (className) element.className = className;
  return element;
}

function button(label, press, className = 'btn') {
  const element = node('button', label, className);
  element.type = 'button';
  element.addEventListener('click', requestTouchVibration);
  element.addEventListener('click', press);
  return element;
}

const quiet = (text) => node('p', text, 'connect-quiet');
const middle = (text) => node('p', text, 'connect-quiet connect-middle');
const warning = (text) => node('p', text, 'connect-warning');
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
  // One form for the whole visit, so choosing an agent or a way keeps what is typed in it.
  let form = null;
  function theForm() {
    if (form) return form;
    form = node('section', '', 'connect-part');
    const title = node('h2', 'Sign in');
    form.append(title, signInForm({
      forgot: true,
      onMode: (register) => { title.textContent = register ? 'Create an account' : 'Sign in'; },
      onSignedIn: async () => { form = null; await session(); await load(chosen); },
    }));
    return form;
  }
  let chosen = null;
  // The app's icon once the server has it: null while asked, '' when there is none.
  let icon = null;
  let drawn = false;
  let loads = 0;

  function source(client) {
    const tile = node('span', '', 'connect-icon');
    tile.setAttribute('role', 'img');
    tile.setAttribute('aria-label', client.checked ? client.host : 'Unverified app');
    if (!client.checked) tile.innerHTML = QUESTION;
    else if (icon) {
      const picture = Object.assign(node('img'), { alt: '', src: icon });
      tile.append(picture);
    } else if (icon === '') tile.textContent = agentLetter({ name: client.host });
    return tile;
  }

  /** Asked apart, because the app's own site may be slow; the tile keeps its place meanwhile. */
  async function findIcon(client) {
    if (icon !== null || !client.checked) return;
    icon = await call('/oauth/consent/icon', 'POST', { query }).then((found) => found.icon || '', () => '');
    if (!icon.startsWith('data:image/')) icon = '';
    main.querySelector('.connect-icon')?.replaceWith(source(client));
  }

  function icons({ client, agent }) {
    const row = node('div', '', 'connect-icons');
    const arrow = node('span', '', 'connect-arrow');
    arrow.innerHTML = ARROW;
    const target = node('span', '', 'connect-target');
    const tile = node('span', '', 'connect-icon');
    if (agent) {
      tile.style.background = agentBackground(agent);
      tile.style.color = '#fff';
      tile.textContent = agentLetter(agent);
      target.append(tile, node('small', `by ${brand.name}`));
    } else {
      tile.append(Object.assign(node('img'), { alt: brand.name, src: new URL('../shared-assets/brand/icon.svg', import.meta.url).href }));
      target.append(tile);
    }
    row.append(source(client), arrow, target);
    return row;
  }

  function head(shown) {
    const { client, agent } = shown;
    const parts = [icons(shown), node('h1', `Connect ${client.checked ? client.host : 'an app'} to ${agent ? agent.name : brand.name}`)];
    if (!client.checked) parts.push(warning(`We could not verify this app. It says its name is “${client.name}”. Continue only if you started this yourself.`));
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
    show(icons(shown), node('h1', `You are connected as ${who}`), said,
      middle(`Returning to ${returnsTo(client)}…`), button('Return now', () => go(redirect), 'btn btn-primary'));
    if (returnAfter) setTimeout(() => go(redirect), returnAfter);
  }

  /** The agents a search finds; before two letters, somebody signed in sees their own. */
  function finder(shown, say = '') {
    const field = node('div', 'Agent', 'connect-field');
    const box = createSearchField({ label: 'Agent', placeholder: 'Search by name', attributes: { maxlength: 100 },
      onInput: () => { clearTimeout(timer); timer = setTimeout(find, SEARCH_MS); } });
    const { input } = box;
    field.append(box.element);
    const results = node('div', '', 'connect-results');
    results.setAttribute('role', 'status');
    let asked = 0;
    let timer = null;
    const find = async () => {
      const search = input.value.trim();
      const mine = ++asked;
      const enough = search.length > 1;
      if (!enough && !shown.account) { results.replaceChildren(); return; }
      let parts;
      try {
        const { agents } = await call('/oauth/consent/agents', 'POST', { search: enough ? search : '' });
        parts = agents.map(pick);
        if (!enough && parts.length) parts.unshift(node('h2', 'Your agents'));
        if (!parts.length) {
          parts = [quiet(!enough ? 'Search for an agent by its name.' : shown.account ? 'No agent with that name.'
            : 'No agent with that name is open to visitors. Sign in to see your own agents.')];
        }
      } catch (error) { parts = [node('p', error.message, 'connect-error')]; }
      if (mine === asked) results.replaceChildren(...parts);
    };
    void find();
    const status = line('alert');
    status.textContent = say;
    return [status, field, results];
  }

  function about(agent) {
    const text = node('span', '', 'connect-agent-text');
    text.append(node('b', agent.name), node('span', agent.short_name));
    if (agent.description) text.append(node('span', agent.description));
    return [agentAvatarElement(agent, 36), text];
  }

  function pick(agent) {
    const card = button('', () => void load(agent.short_name), 'connect-agent');
    card.append(...about(agent));
    return card;
  }

  /** The agent chosen on the common link, with the way back to the search. */
  function chosenAgent(shown) {
    if (!shown.common || !shown.agent) return null;
    const box = node('div', '', 'connect-agent');
    box.append(...about(shown.agent), button('Change', () => void load(null)));
    return box;
  }

  /** Asking or using the tools: a question only where both are open to this person. */
  function ways(shown) {
    if ((shown.ways || []).length < 2) return null;
    const cards = createChoiceCards({ label: 'What it may do', value: shown.way, options: WAYS.filter((one) => shown.ways.includes(one.value)),
      onChange: async (way) => { await load(chosen, way); main.querySelector('.connect-ways input:checked')?.focus(); } });
    cards.element.classList.add('connect-ways');
    return cards.element;
  }

  /** Signed out: the form, and below it going on without an account where the agent allows it. */
  function signedOut(shown, say) {
    const start = shown.state === 'choose';
    const parts = [...head(shown), ...(start ? finder(shown, say) : [chosenAgent(shown)])];
    parts.push(theForm());
    if (start) {
      const press = button('Continue as visitor', () => {});
      press.disabled = true;
      parts.push(node('div', 'or', 'connect-or'), press, middle('Choose an agent first to continue as a visitor.'));
    } else if (shown.visitor) parts.push(node('div', 'or', 'connect-or'), ...visitor(shown));
    show(...parts, cancel(shown, 'connect-link'));
  }

  /** Somebody without an account; a visitor this browser was before comes first. */
  function visitor(shown) {
    const { client } = shown;
    const status = line('alert');
    const actions = node('div', '', 'connect-choices');
    // Two presses would make two guests, so every button waits for the answer.
    const waiting = (on) => { for (const one of main.querySelectorAll('.connect-choices button, .connect-link, .connect-agent .btn')) one.disabled = on; };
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
    show(...head(shown), chosenAgent(shown), ways(shown), rights(shown),
      shown.administrator && warning(shown.way === 'mcp_tools' ? 'You are an administrator. This includes administrator tools.'
        : 'You are an administrator. By asking this agent, it can make it use administrator tools.'),
      quiet(`You will return to ${returnsTo(shown.client)}. It ends on ${day(shown.ends_at)}, and you can cancel it any time under Manage account, Connected agents. Continue only if you just started this yourself.`),
      status, actions);
  }

  function refused(error) {
    show(node('h1', 'This cannot be connected'), node('p', error.message, 'connect-middle'),
      error.data?.deny_url && button('Go back to the app', () => go(error.data.deny_url)));
  }

  /** Asks what to show: for the agent `next` on the common link, and for `way` where one was picked. */
  async function load(next, way, say = '') {
    const mine = ++loads;
    let shown;
    try {
      shown = await call('/oauth/consent/preview', 'POST', { query, ...(next ? { agent: next } : {}), ...(way ? { way } : {}) });
    } catch (error) {
      if (mine !== loads) return;
      // An agent this person cannot use this way: back to the search, which says why.
      if (next) await load(null, undefined, error.message);
      else refused(error);
      return;
    }
    if (mine !== loads) return;
    chosen = next;
    if (shown.state === 'ready') ready(shown);
    else if (shown.account) show(...head(shown), ...finder(shown, say), cancel(shown, 'connect-link'));
    else signedOut(shown, say);
    void findIcon(shown.client);
  }

  void session().then(() => load(null));
}
