// The sidebar's account section: the account row opens it in place, above the row. It holds
// what the old header's account menu held: Manage account, the theme choice, Send feedback
// (when the app config turns it on), Shut off execution (administrators) and Sign out.

import { icon } from '../components/icon/icon.js';
import { api } from './api.js';
import { createConfigForm, createConfigList, createTextRow } from '../components/config-rows/config-rows.js';
import { confirmDialog } from '../components/confirm-dialog/confirm-dialog.js';
import { mountPasskeyLogin } from '../components/passkey/passkey.js';

const THEMES = [
  { value: 'light', label: 'Light', iconName: 'sun' },
  { value: 'dark', label: 'Dark', iconName: 'moon' },
  { value: 'system', label: 'System', iconName: 'monitor' },
];

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}

function action(iconName, label, className = '') {
  const button = element('button', ('nav-item ' + className).trim());
  button.type = 'button';
  button.insertAdjacentHTML('beforeend', icon(iconName, 16));
  button.append(element('span', 'nav-label', label));
  return button;
}

// The feedback form, which the server forwards to the feedback relay as an issue.
function feedbackForm(onDone) {
  const form = element('form', 'account-feedback');
  form.setAttribute('aria-label', 'Send feedback');
  form.hidden = true;
  form.innerHTML = `
    <h2>Send feedback</h2>
    <fieldset class="account-feedback-types" aria-label="Feedback type">
      <label data-press="wide"><input type="radio" name="feedback-type" value="bug" checked>Bug</label>
      <label data-press="wide"><input type="radio" name="feedback-type" value="feature">Idea</label>
      <label data-press="wide"><input type="radio" name="feedback-type" value="message">Message</label>
    </fieldset>
    <textarea name="body" maxlength="8000" placeholder="What happened, or what would you like?" aria-label="Feedback"></textarea>
    <input name="email" type="email" maxlength="254" autocomplete="email" placeholder="Email for a reply (optional)" aria-label="Email for a reply (optional)">
    <p class="account-feedback-hint">Sent to the WebAgent developers as an issue. Your account name is not included. <span class="account-feedback-count">0</span>/8000</p>
    <p class="account-feedback-status" role="status" aria-live="polite"></p>
    <div class="account-feedback-buttons">
      <button type="button" class="btn" data-cancel>Cancel</button>
      <button type="submit" class="btn btn-primary">Send</button>
    </div>`;
  const body = form.elements.body;
  const status = form.querySelector('.account-feedback-status');
  const count = form.querySelector('.account-feedback-count');
  const send = form.querySelector('[type=submit]');
  let closeTimer = 0;
  const say = (text, kind = '') => {
    status.textContent = text;
    status.dataset.kind = kind;
  };
  const reset = () => {
    clearTimeout(closeTimer);
    form.reset();
    count.textContent = '0';
    say('');
    onDone();
  };
  body.addEventListener('input', () => {
    count.textContent = String(body.value.length);
  });
  form.querySelector('[data-cancel]').addEventListener('click', reset);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (!body.value.trim()) return say('Describe your feedback before sending.', 'error');
    send.disabled = true;
    say('Sending…');
    try {
      await api('/feedback', 'POST', {
        type: form.elements['feedback-type'].value,
        body: body.value,
        email: form.elements.email.value.trim() || null,
      });
      say('Thanks — your feedback was received.', 'success');
      closeTimer = setTimeout(reset, 1400);
    } catch (error) {
      say(error.message || 'Could not send feedback. Please try again.', 'error');
    } finally {
      send.disabled = false;
    }
  });
  return { form, reset, focus: () => body.focus() };
}

// Whether this browser is signed in as a guest with any chat, open or archived. No guest account
// (401) means none; a list that cannot be read counts as some, so chats are never left unsaid.
async function hasGuestChats() {
  try {
    const lists = await Promise.all(['active', 'archived'].map((status) => api(`/sessions?status=${status}&limit=1`)));
    return lists.some((list) => list.sessions.length > 0);
  } catch (error) {
    return error.status !== 401;
  }
}

const LEAVE_GUEST_CHATS = {
  title: 'Leave your guest chats?',
  text: 'Your guest chats stay on this guest account and will not open after you sign in.',
  approveLabel: 'Sign in',
};

/* The sidebar footer's sign-in and create-account form for a signed-out visitor; a finished sign-in
   reloads, and a sign-in that would leave guest chats behind asks first. */
function sidebarSignIn() {
  const box = element('div', 'account-sign-in');
  const list = createConfigList(box, { label: 'Sign in', plain: true });
  let register = false;
  // The shared config form: its one button signs in (or creates the account) with the rows' values.
  const form = createConfigForm(box, { saveLabel: 'Sign in', showDirty: false, showSaved: false, onSave: submit });
  const username = createTextRow(list, { title: 'Login', stacked: true, hover: false, key: 'username', form });
  const password = createTextRow(list, { title: 'Password', stacked: true, hover: false, key: 'password', form });
  // Create account asks for the password twice; both must match before anything is sent.
  const repeat = createTextRow(list, { title: 'Repeat password', stacked: true, hover: false, key: 'repeat_password', form });
  username.control.autocomplete = 'username';
  password.control.type = 'password';
  password.control.autocomplete = 'current-password';
  repeat.control.type = 'password';
  repeat.control.autocomplete = 'new-password';
  repeat.row.hidden = true;
  // Empties a field and its draft value; this also clears the form's last message.
  const clear = (row, key) => { row.setValue(''); form.set(key, ''); };
  form.attach();
  const save = form.element.querySelector('.ac-btn-primary');
  // Enter in any field signs in, as on any sign-in form.
  box.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && event.target.matches('input') && !save.disabled) save.click();
  });
  // While the second password is typed, a difference shows at once and goes when they match.
  // Runs after the form's own input handling, which clears the message.
  const MISMATCH = 'The two passwords do not match.';
  box.addEventListener('input', () => {
    if (!register || !repeat.getValue() || repeat.getValue() === password.getValue()) return;
    const state = form.element.querySelector('.cfr-form-state');
    state.textContent = MISMATCH;
    state.dataset.state = 'error';
  });
  const toggle = element('button', 'btn account-sign-in-toggle', 'Create account');
  toggle.type = 'button';
  // Right before the submit button; the shared form keeps its buttons at the right.
  save.before(toggle);
  // Someone with a passkey signs in without the password (also after being signed out for too
  // many wrong passwords). Hidden where the browser has no passkeys, and
  // everywhere until it is validated (PASSKEY_SIGN_IN_OFFERED in passkey.js).
  const passkey = element('button', 'btn account-sign-in-passkey', 'Sign in with a passkey');
  passkey.type = 'button';
  passkey.hidden = true;
  const said = element('p', 'account-sign-in-status');
  said.setAttribute('role', 'status');
  box.append(passkey, said);
  // No username field: the sidebar field is not marked for passkey autofill, so a background
  // request would bring nothing, use the passkey allowance all visitors share on every page view,
  // and block the passkey second step in Chrome and Edge. A challenge is asked only on a press.
  mountPasskeyLogin(passkey, said, null, () => window.location.reload());
  // Why this browser was signed out, kept across the reload that followed.
  try {
    said.textContent = sessionStorage.getItem('v3-signed-out-message') || '';
    sessionStorage.removeItem('v3-signed-out-message');
    // The shell opens the phone drawer so the reason is seen, on a chat page too.
    if (said.textContent) window.__webagentSignedOutReason = true;
  } catch {}
  toggle.addEventListener('click', () => {
    register = !register;
    list.setAttribute('aria-label', register ? 'Create account' : 'Sign in');
    save.textContent = register ? 'Create account' : 'Sign in';
    toggle.textContent = register ? 'Log in' : 'Create account';
    repeat.row.hidden = !register;
    clear(repeat, 'repeat_password');
    password.control.autocomplete = register ? 'new-password' : 'current-password';
  });
  // At the daily guest cap (chat/session/session.js) the form switches to Create account.
  window.addEventListener('v3-guest-cap', () => { if (!register) toggle.click(); });
  // A sign-in leaves this browser's guest chats on the guest account, so with any there it asks
  // first (password or passkey button alike). Creating an account keeps the chats and never asks.
  let approved = false;
  let asking = false;
  box.addEventListener('click', async (event) => {
    // The passkey button signs in also while the form shows Create account, so it asks there too.
    const button = event.target.closest('.account-sign-in-passkey')
      || (!register && event.target.closest('.cfr-form-bar .ac-btn-primary'));
    if (approved || !button) return;
    event.preventDefault();
    event.stopPropagation();
    if (asking) return;
    asking = true;
    const chats = await hasGuestChats();
    const proceed = !chats || (await confirmDialog(LEAVE_GUEST_CHATS));
    asking = false;
    if (!proceed) return;
    approved = true;
    button.click();
    // Asked once per page; with no chats yet, a later press looks again.
    approved = chats;
  }, true);

  async function submit(values) {
    {
      if (register && values.password !== values.repeat_password) throw Error(MISMATCH);
      const body = { username: String(values.username || '').trim(), password: values.password || '' };
      const response = await fetch(`/api/v3/auth/${register ? 'register' : 'login'}`, {
        method: 'POST', credentials: 'same-origin', cache: 'no-store',
        headers: { 'Content-Type': 'application/json', 'x-csrf-token': '' },
        body: JSON.stringify(body),
      });
      const result = await response.json().catch(() => ({}));
      if (!response.ok) {
        throw Error(!register && response.status === 401 ? 'Incorrect login or password. Please try again.'
          : result.error || result.message || `Request failed (${response.status})`);
      }
      if (result.second_factor) {
        const { secondStep } = await import('./sign-in/email-link.js');
        // An error keeps the button ready, so Back from the second step can be tried again.
        if (!(await secondStep(result.step, result.methods))) throw Error('Sign-in was not finished. Please try again.');
        window.location.reload();
        return;
      }
      if (result.pending_approval) {
        clear(password, 'password');
        clear(repeat, 'repeat_password');
        throw Error('Account created and waiting for administrator approval.');
      }
      window.location.reload();
    }
  }
  return box;
}

/**
 * Fills `host` and wires `trigger` to open and close it. `getTheme` returns the saved choice
 * ('light', 'dark' or 'system') and `setTheme` stores and applies one. `signedOut` swaps the
 * account actions for a sign-in and create-account form in the panel. Returns { open, close, syncTheme }.
 */
export function mountAccountPanel(host, trigger, { me, getTheme, setTheme, beforeOpen, signedOut = false }) {
  const items = element('div', 'account-panel-items');

  const manage = element('button', 'btn account-panel-manage');
  manage.type = 'button';
  manage.insertAdjacentHTML('beforeend', icon('user', 15));
  manage.append('Manage Account');

  const themeLabel = element('span', 'account-panel-label', 'Theme');
  const themes = element('div', 'account-theme');
  themes.setAttribute('role', 'group');
  themes.setAttribute('aria-label', 'Theme');
  for (const theme of THEMES) {
    const button = element('button');
    button.type = 'button';
    button.dataset.theme = theme.value;
    button.dataset.press = 'wide';
    button.title = theme.label;
    button.setAttribute('aria-label', theme.label);
    button.insertAdjacentHTML('beforeend', icon(theme.iconName, 15));
    themes.append(button);
  }

  const feedbackButton = action('message', 'Send feedback');
  feedbackButton.hidden = true;
  const shutoff = action('square', 'Shut off execution', 'account-danger');
  shutoff.hidden = !me?.is_admin;
  const signOut = action('logout', 'Sign Out');
  manage.hidden = signedOut;
  signOut.hidden = signedOut;

  // A signed-out visitor (open registration) signs in or creates an account here, not on a full-page screen.
  if (signedOut) items.append(sidebarSignIn());
  items.append(
    manage,
    element('div', 'account-panel-divider'),
    themeLabel,
    themes,
    element('div', 'account-panel-divider'),
    feedbackButton,
    shutoff,
    signOut,
  );
  const feedback = feedbackForm(() => {
    feedback.form.hidden = true;
    items.hidden = false;
  });
  host.replaceChildren(items, feedback.form);

  let shutoffOn = false;
  const syncTheme = () => {
    const current = getTheme();
    for (const button of themes.children) {
      button.setAttribute('aria-pressed', String(button.dataset.theme === current));
    }
  };

  // Each open reads the switches the server holds, so the section never shows a stale state.
  async function refresh() {
    api('/auth/ui-config')
      .then((data) => {
        feedbackButton.hidden = data.app_ui?.feedback?.enabled !== true;
      })
      .catch(() => {});
    if (!me?.is_admin) return;
    try {
      shutoffOn = (await api('/status')).shutoff === true;
      shutoff.querySelector('.nav-label').textContent = shutoffOn
        ? 'Execution shut off — enable'
        : 'Shut off execution';
    } catch {
      /* the label keeps its last known state */
    }
  }

  function close() {
    if (host.hidden) return;
    host.hidden = true;
    feedback.reset();
    trigger.setAttribute('aria-expanded', 'false');
  }

  function open() {
    beforeOpen?.();
    syncTheme();
    host.hidden = false;
    trigger.setAttribute('aria-expanded', 'true');
    void refresh();
  }

  trigger.addEventListener('click', () => (host.hidden ? open() : close()));
  manage.addEventListener('click', () => {
    close();
    window.location.hash = '#/account';
  });
  themes.addEventListener('click', (event) => {
    const button = event.target.closest('button[data-theme]');
    if (!button) return;
    const box = button.getBoundingClientRect();
    setTheme(button.dataset.theme, { x: box.left + box.width / 2, y: box.top + box.height / 2 });
    syncTheme();
  });
  feedbackButton.addEventListener('click', () => {
    items.hidden = true;
    feedback.form.hidden = false;
    setTimeout(feedback.focus, 50);
  });
  shutoff.addEventListener('click', async () => {
    shutoff.disabled = true;
    try {
      await api('/control', 'PUT', { shutoff: !shutoffOn, client_request_id: crypto.randomUUID() });
    } catch {
      /* refresh shows whatever the server holds */
    }
    await refresh();
    shutoff.disabled = false;
  });
  signOut.addEventListener('click', async () => {
    signOut.disabled = true;
    try {
      await api('/auth/logout', 'POST', {});
    } finally {
      // The shell clears saved conversations and reloads into the sign-in screen.
      window.dispatchEvent(new Event('v3-account-signed-out'));
    }
  });

  return { open, close, syncTheme };
}
