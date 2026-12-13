// The sidebar's account section: the account row opens it in place, above the row. It holds
// what the old header's account menu held: Manage account, the theme choice, Send feedback
// (when the app config turns it on), Shut off execution (administrators) and Sign out.

import { icon } from '../components/icon/icon.js';
import { api } from './api.js';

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

/* The sidebar footer's sign-in and create-account form for a signed-out visitor; a finished sign-in reloads. */
function sidebarSignIn() {
  const form = element('form', 'account-sign-in');
  form.innerHTML = `<strong class="account-panel-label" data-title>Sign in</strong>
    <label>Username <input name="username" autocomplete="username" required></label>
    <label data-name hidden>Display name <input name="display_name" autocomplete="name" disabled></label>
    <label>Password <input name="password" type="password" autocomplete="current-password" required></label>
    <p class="account-sign-in-status" role="status"></p>
    <button class="btn" type="submit" data-submit>Sign in</button>
    <button class="btn account-sign-in-toggle" type="button" data-toggle>Create an account</button>`;
  const $ = (selector) => form.querySelector(selector);
  const status = $('.account-sign-in-status');
  let register = false;
  $('[data-toggle]').addEventListener('click', () => {
    register = !register;
    status.textContent = '';
    $('[data-title]').textContent = register ? 'Create account' : 'Sign in';
    $('[data-submit]').textContent = register ? 'Create account' : 'Sign in';
    $('[data-toggle]').textContent = register ? 'Back to sign in' : 'Create an account';
    $('[data-name]').hidden = !register;
    $('[name=display_name]').disabled = !register;
    $('[name=display_name]').required = register;
    $('[name=password]').autocomplete = register ? 'new-password' : 'current-password';
    $('[name=password]').minLength = register ? 8 : 0;
  });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const submit = $('[data-submit]');
    submit.disabled = true;
    status.textContent = register ? 'Creating account…' : 'Signing in…';
    try {
      const data = new FormData(form);
      const body = { username: String(data.get('username')).trim(), password: data.get('password') };
      if (register) body.display_name = String(data.get('display_name')).trim();
      const response = await fetch(`/api/v3/auth/${register ? 'register' : 'login'}`, {
        method: 'POST', credentials: 'same-origin', cache: 'no-store',
        headers: { 'Content-Type': 'application/json', 'x-csrf-token': '' },
        body: JSON.stringify(body),
      });
      const result = await response.json().catch(() => ({}));
      if (!response.ok) {
        throw Error(!register && response.status === 401 ? 'Incorrect username or password. Please try again.'
          : result.error || result.message || `Request failed (${response.status})`);
      }
      if (result.second_factor) {
        status.textContent = '';
        const { secondStep } = await import('./sign-in/email-link.js');
        if (await secondStep(result.step, result.methods)) window.location.reload();
        return;
      }
      if (result.pending_approval) {
        $('[name=password]').value = '';
        status.textContent = 'Account created and waiting for administrator approval.';
        return;
      }
      window.location.reload();
    } catch (error) {
      status.textContent = error.message;
    } finally {
      submit.disabled = false;
    }
  });
  return form;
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
    setTheme(button.dataset.theme);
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
