// Signing in to the new shell, moved from legacy shell/app.js and legacy embed/authorize.js. Before the
// shell boots, gate() handles what needs no signed-in shell: a mailed link (/app#verify=,
// /app#reset=), an uninitialised server (setup page), a signed-out visitor (the sign-in screen:
// password, account creation, guest, passkey, second step, forgotten password) and the embedded
// widget's sign-in popup (/app?embed_auth=connect). A finished sign-in reloads, so the shell boots signed in.

import { handleEmailLink, mountForgotPassword, secondStep } from './email-link.js';
import { mountPasskeyLogin, passkeysSupported, PASSKEY_SIGN_IN_OFFERED } from '../../components/passkey/passkey.js';
import { HANDOFF, handoffMessage } from '../../embed/auth-handoff.js';
import { keptReturn } from '../website-return.js';
import { SIGNED_OUT, signedOutByForce, watchSignIn } from '../sign-in-again.js';
import { agentChatPath, openRoute, readAgentPath } from '../agent-address.js';

const HERE = new URL('.', import.meta.url);

async function call(path, method = 'GET', body, csrf = '') {
  const response = await fetch('/api/v3' + path, {
    method, credentials: 'same-origin', cache: 'no-store',
    headers: { 'Content-Type': 'application/json', ...(method === 'GET' ? {} : { 'x-csrf-token': csrf }) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    const error = Error(data.error || data.message || `Request failed (${response.status})`);
    error.status = response.status;
    throw error;
  }
  return data;
}

function stylesheet() {
  const href = new URL('sign-in.css', HERE).href;
  if (!document.querySelector(`link[href="${href}"]`)) {
    document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
}

/** The sign-in screen over the whole page; it stays until a sign-in reloads the page. `guest: false`
 * leaves "Continue as guest" out, where only an account will do. `agent` is the agent whose accounts
 * are meant; none: the app's own. `over` puts the same card in front of the page instead, which keeps what is
 * on it: a dialog nobody can close, with `notice` {title, text} on it. `onSignedIn` stands in for the reload.
 * `another` is what "Use another account" does; none: no such button. Returns {close}. */
export async function showSignIn({ guest = true, agent = '', over = false, notice = null, another = null, onSignedIn: signedIn = () => window.location.reload() } = {}) {
  const at = agent ? { agent } : {};
  stylesheet();
  const markup = await fetch(new URL('sign-in.html', HERE));
  if (!markup.ok) throw Error(`The sign-in form did not load (${markup.status})`);
  const overlay = document.createElement(over ? 'dialog' : 'div');
  overlay.id = 'app-restricted-overlay';
  overlay.innerHTML = await markup.text();
  if (!over) document.body.classList.add('app-restricted');
  document.body.append(overlay);
  if (notice) sayWhy(overlay, notice);
  if (over) keepOpen(overlay);
  const $ = (id) => overlay.querySelector('#' + id);
  const form = $('login-form');
  const status = $('registration-status');
  // Why this browser was signed out, kept across the reload that followed.
  try {
    status.textContent = sessionStorage.getItem('v3-signed-out-message') || '';
    sessionStorage.removeItem('v3-signed-out-message');
  } catch {}
  const host = overlay.querySelector('[data-private-access-form]');
  const reveal = overlay.querySelector('[data-private-access-reveal]');
  reveal.onclick = () => {
    host.hidden = false;
    reveal.hidden = true;
    reveal.setAttribute('aria-expanded', 'true');
    $('login-username').focus({ preventScroll: true });
  };
  // Opened after a press on Sign in (no guests), or with a sign-out reason: the form shows at once.
  if (status.textContent || !guest) reveal.onclick();
  if (over) takeMailedLink(overlay);

  const passwordError = (message = '') => {
    const field = $('login-password');
    const error = $('login-password-error');
    error.textContent = message;
    error.hidden = !message;
    if (message) field.setAttribute('aria-invalid', 'true');
    else field.removeAttribute('aria-invalid');
  };
  $('login-password').addEventListener('input', () => passwordError());
  $('login-username').addEventListener('input', () => passwordError());

  // Guest sign-in and the approval notice follow the server's access mode.
  const approval = overlay.querySelector('.private-access-approval');
  try {
    const policy = await call('/auth/access-mode');
    $('guest-login').hidden = !guest || !policy.guest_access;
    approval.hidden = policy.access_mode !== 'admin_approval';
  } catch {
    $('guest-login').hidden = true;
  }
  $('guest-login').onclick = async () => {
    $('guest-login').disabled = true;
    try { await call('/auth/guest-login', 'POST', at); signedIn(); }
    catch (error) { status.textContent = error.message; $('guest-login').disabled = false; }
  };

  let registerMode = false;
  // While the second password is typed, a difference shows at once and goes when they match.
  const MISMATCH = 'The two passwords do not match.';
  const passwordsDiffer = () => $('login-password').value !== $('register-repeat').value;
  form.addEventListener('input', () => {
    if (registerMode) passwordError($('register-repeat').value && passwordsDiffer() ? MISMATCH : '');
  });
  $('register-toggle').onclick = () => {
    registerMode = !registerMode;
    passwordError();
    status.classList.remove('is-error');
    status.textContent = '';
    $('login-title').textContent = registerMode ? 'Create account' : 'Sign in';
    $('login-submit').textContent = registerMode ? 'Create account' : 'Sign in';
    $('register-toggle').textContent = registerMode ? 'Back to sign in' : 'Create an account';
    // Create account asks for the password twice; both must match before anything is sent.
    const repeat = $('register-repeat');
    repeat.value = '';
    repeat.hidden = repeat.disabled = !registerMode;
    repeat.required = registerMode;
    $('login-password').autocomplete = registerMode ? 'new-password' : 'current-password';
    $('login-password').minLength = registerMode ? 8 : 0;
    $('passkey-login').hidden = registerMode || !PASSKEY_SIGN_IN_OFFERED || !passkeysSupported();
  };
  // The popup of the website widget's /signup opens on Create account (web/embed/embed-app.js).
  if (new URL(window.location.href).searchParams.get('embed_auth') === 'signup') {
    $('register-toggle').click();
    reveal.onclick();
  }

  form.onsubmit = async (event) => {
    event.preventDefault();
    if (registerMode && passwordsDiffer()) { passwordError(MISMATCH); return; }
    const submit = $('login-submit');
    submit.disabled = true;
    passwordError();
    status.classList.remove('is-error');
    status.textContent = registerMode ? 'Creating account…' : 'Signing in…';
    try {
      const data = new FormData(form);
      const body = { username: String(data.get('username')).trim(), password: data.get('password'), ...at };
      const result = await call(registerMode ? '/auth/register' : '/auth/login', 'POST', body);
      // An account with a second factor answers with a step token; the cookie comes after the code.
      if (result.second_factor) {
        status.textContent = '';
        if (await secondStep(result.step, result.methods)) signedIn();
        return;
      }
      if (result.pending_approval) {
        $('login-password').value = '';
        $('register-repeat').value = '';
        status.textContent = 'Account created and waiting for administrator approval.';
        return;
      }
      signedIn();
    } catch (error) {
      if (!registerMode && error.status === 401) {
        status.textContent = '';
        passwordError('Incorrect username or password. Please try again.');
      } else {
        status.classList.add('is-error');
        status.textContent = error.message;
      }
    } finally {
      submit.disabled = false;
    }
  };
  if (another) {
    const button = $('another-account');
    button.hidden = false;
    button.onclick = async () => {
      button.disabled = true;
      try { await another(); } catch { status.textContent = 'The app could not be reached. Try again in a moment.'; }
      button.disabled = false;
    };
  }
  mountForgotPassword($('forgot-password'), $('forgot-form'), agent);
  mountPasskeyLogin($('passkey-login'), status, $('login-username'), signedIn, agent);
  return { close: () => { overlay.dispatchEvent(new Event('signed-in')); overlay.close?.(); overlay.remove(); } };
}

// A modal dialog holds the page behind it still, other dialogs too. Esc and the phone's back would close it, so
// the box opens again at once.
function keepOpen(dialog) {
  dialog.setAttribute('closedby', 'none');
  dialog.dataset.over = ''; // where email-link.js puts its panels
  dialog.setAttribute('aria-labelledby', 'signed-out-title');
  dialog.setAttribute('aria-describedby', 'signed-out-text');
  let wanted = true;
  dialog.addEventListener('signed-in', () => { wanted = false; });
  dialog.addEventListener('cancel', (event) => event.preventDefault());
  dialog.addEventListener('close', () => { if (wanted) dialog.showModal(); });
  // Keys typed here are not shortcuts of the page behind.
  dialog.addEventListener('keydown', (event) => { if (event.key === 'Escape') event.preventDefault(); event.stopPropagation(); });
  dialog.showModal();
}

// A link from a mail (new password, email address) opens its panel before this box: it comes in front of the box, or
// it could not be used.
function takeMailedLink(dialog) {
  const panel = document.querySelector('[aria-labelledby="email-link-title"]');
  if (!panel || dialog.contains(panel)) return;
  dialog.append(panel);
  panel.querySelector('input, button')?.focus({ preventScroll: true });
}

// Signed out without their own Sign Out: the screen says so for as long as it shows, with the form open.
function sayOnScreen() {
  const overlay = document.getElementById('app-restricted-overlay');
  const line = sayWhy(overlay, SIGNED_OUT);
  const reveal = overlay.querySelector('[data-private-access-reveal]');
  if (!reveal.hidden) reveal.click();
  return { close: () => { line.hidden = true; } };
}
function sayWhy(overlay, { title, text }) {
  const line = overlay.querySelector('#signed-out-line');
  overlay.querySelector('#signed-out-title').textContent = title;
  overlay.querySelector('#signed-out-text').textContent = text;
  line.hidden = false;
  return line;
}

/** The challenge id that the widget frame which opened this popup hands over (see
 * web/embed/auth-handoff.js); null when there is no opener. Messages from any other window or
 * origin are ignored, so a Connect page opened any other way has nothing to show: `hint(true)`
 * says so (at once without an opener, after 5 s without an answer) and `hint(false)` takes it back. */
function challengeFromOpener(opener, hint) {
  if (!opener) { hint(true); return Promise.resolve(null); }
  return new Promise((resolve) => {
    const timer = setTimeout(() => hint(true), 5000);
    window.addEventListener('message', function listen(event) {
      const data = handoffMessage(event, opener, location.origin);
      if (data?.type !== 'challenge' || typeof data.challenge_id !== 'string') return;
      clearTimeout(timer);
      window.removeEventListener('message', listen);
      hint(false);
      resolve(data.challenge_id);
    });
    opener.postMessage({ namespace: HANDOFF, type: 'ready' }, location.origin);
  });
}

/** The card that asks whether a website's chat may use this account, not yet on the page. */
export function embedConnectCard() {
  const card = document.createElement('section');
  card.className = 'wa-embed-connect';
  const title = Object.assign(document.createElement('h1'), { textContent: 'Connect website chat' });
  const detail = document.createElement('p');
  const status = document.createElement('p');
  status.setAttribute('role', 'status');
  const connect = Object.assign(document.createElement('button'), { type: 'button', textContent: 'Connect', disabled: true });
  const cancel = Object.assign(document.createElement('button'), { type: 'button', textContent: 'Cancel' });
  cancel.onclick = () => window.close();
  card.append(title, detail, connect, cancel, status);
  const overlay = document.createElement('div');
  overlay.id = 'app-restricted-overlay';
  overlay.append(card);
  const says = (origin, agent, person) => `${origin} wants to use ${agent} as ${person}. `
    + 'You chat there with your own access. The website’s own code can send suggestions the agent’s owner prepared as your message, '
    + 'but it can’t write other messages or approve anything for you.';
  return { overlay, detail, status, connect, says };
}

/** The embedded widget's sign-in popup: takes the challenge from the widget frame that opened it,
 * explains the request and authorizes it on consent. */
async function authorizeEmbed(me) {
  stylesheet();
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: '/web/embed/embed-base.css' }));
  document.body.classList.add('app-restricted');
  const { overlay, detail, status, connect, says } = embedConnectCard();
  document.body.append(overlay);
  const opener = window.opener;
  const hint = (shown) => {
    status.textContent = shown ? 'Open Connect from the chat on the website.' : '';
    connect.hidden = shown;
  };
  // Not awaited: the page shows (with the hint, when nothing comes) while the challenge is on its way.
  void challengeFromOpener(opener, hint).then(async (challenge) => {
    if (!challenge) return;
    let session = '';
    try {
      const info = await call('/embed/challenges/' + encodeURIComponent(challenge));
      detail.textContent = says(info.origin, info.agent.name, me.display_name || me.user || 'your account');
      // The chat they joined by a link made on this website, if they come from there.
      session = keptReturn({ user: me.user_id, agent: info.agent.id, origin: info.origin });
      connect.disabled = false;
    } catch (error) {
      status.textContent = error.message;
      return;
    }
    connect.onclick = async () => {
      connect.disabled = true;
      try {
        const { redeem_code: code } = await call('/embed/authorize', 'POST', { challenge_id: challenge }, me.csrf_token);
        // The code goes only to the widget frame that opened this popup; that frame closes it
        // once the credential is redeemed.
        opener.postMessage({ namespace: HANDOFF, type: 'authorized', challenge_id: challenge, redeem_code: code, ...(session && { session_id: session }) }, location.origin);
        // Not "Connected" yet: the chat on the website still redeems the code, and closes this
        // window when it is done; if that fails, the chat says so and closes it too.
        status.textContent = 'Finishing the connection in the website’s chat…';
      } catch (error) {
        status.textContent = error.message;
        connect.disabled = false;
      }
    };
  });
}

/** The agent an agent's address names, by id or, when the server does not say, by its short name. */
async function addressedAgent(linkedAgent) {
  const name = readAgentPath(window.location.pathname)?.name;
  return name ? linkedAgent(name) : '';
}

/** Runs before the shell boots; true means this page is the sign-in screen or popup instead.
 * `linkedAgent(name)` gives the id of the agent an address names. */
export async function gate(linkedAgent) {
  handleEmailLink();
  try {
    const setup = await call('/auth/setup-status');
    if (!setup.initialized) { window.location.replace('/setup.html'); return true; }
  } catch {
    // An unreachable server is the shell's problem to show; carry on.
  }
  let me;
  try {
    me = await call('/auth/me');
  } catch (error) {
    if (error.status !== 401) return false;
    // Notifications on this device pause until its person signs in (web/push/device.js).
    void import('../../push/device.js').then((push) => push.pause()).catch(() => {});
    // Open registration boots the shell signed out on the onboarding chat; the first send there
    // creates the guest account (chat/session/session.js). Restricted mode keeps this screen.
    const policy = await call('/auth/access-mode').catch(() => ({}));
    if (policy.guest_access && policy.onboarding_agent) {
      window.__webagentSignedOut = { agent: policy.onboarding_agent, notice: policy.guest_notice };
      return false;
    }
    await showSignIn({ agent: await addressedAgent(linkedAgent) });
    if (signedOutByForce()) watchSignIn(null, { show: sayOnScreen });
    return true;
  }
  // The Connect popup: the challenge itself comes from the widget frame that opened it.
  if (new URL(window.location.href).searchParams.has('embed_auth')) { await authorizeEmbed(me); return true; }
  // An account at one agent starts in that agent's chat: the app's own agents are not for it.
  if (me.home_agent && window.location.pathname === '/app' && !window.location.search && !openRoute()) {
    window.history.replaceState(window.history.state, '', agentChatPath(me.home_agent));
  }
  return false;
}
