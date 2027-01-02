// The sidebar's account section: the account row opens it in place, above the row. It holds
// what the old header's account menu held: Manage account, the theme choice, Send feedback
// (when the app config turns it on), Shut off execution (administrators) and Sign out.

import { brand } from '../shared-assets/brand/brand.js';
import { icon } from '../components/icon/icon.js';
import { api } from './api.js';
import { motion } from '../components/motion/motion.js';
import { createAccountSignIn } from '../components/account-sign-in/account-sign-in.js';
import { signedOutByForce } from './sign-in-again.js';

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
    <h2>Send Feedback</h2>
    <fieldset class="account-feedback-types" aria-label="Feedback type">
      <label data-press="wide"><input type="radio" name="feedback-type" value="bug" checked>Bug</label>
      <label data-press="wide"><input type="radio" name="feedback-type" value="feature">Idea</label>
      <label data-press="wide"><input type="radio" name="feedback-type" value="message">Message</label>
    </fieldset>
    <textarea class="ac-input ac-input-lg" name="body" maxlength="8000" placeholder="What happened, or what would you like?" aria-label="Feedback"></textarea>
    <input class="ac-input ac-input-lg" name="email" type="email" maxlength="254" autocomplete="email" placeholder="Email for a reply (optional)" aria-label="Email for a reply (optional)">
    <p class="account-feedback-hint">Sent to the ${brand.name} developers as an issue. Your account name is not included. <span class="account-feedback-count">0</span>/8000</p>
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

  const feedbackButton = action('message', 'Send Feedback');
  feedbackButton.hidden = true;
  const shutoff = action('square', 'Shut Off Execution', 'account-danger');
  shutoff.hidden = !me?.is_admin;
  const signOut = action('logout', 'Sign Out');
  manage.hidden = signedOut;
  signOut.hidden = signedOut;

  // A signed-out visitor (open registration) signs in or creates an account here, not on a full-page screen.
  if (signedOut) {
    // The website widget's /signup opens this page as its popup (embed/embed-app.js).
    const signIn = createAccountSignIn({ register: new URLSearchParams(window.location.search).get('embed_auth') === 'signup' });
    items.append(signIn.element);
    // Why this browser was signed out, kept across the reload that followed. The box over the app says it when there is one.
    if (!signedOutByForce()) try {
      const reason = sessionStorage.getItem('v3-signed-out-message') || '';
      sessionStorage.removeItem('v3-signed-out-message');
      signIn.say(reason);
      // The shell opens the phone drawer so the reason is seen, on a chat page too.
      if (reason) window.__webagentSignedOutReason = true;
    } catch {}
  }
  items.append(manage, themes, feedbackButton, shutoff, signOut);
  const feedback = feedbackForm(() => {
    feedback.form.hidden = true;
    items.hidden = false;
  });
  // The clip lets the grid row grow from nothing to the body's height (shell.css).
  const clip = element('div', 'account-panel-clip');
  const body = element('div', 'account-panel-body');
  body.append(items, feedback.form);
  clip.append(body);
  host.replaceChildren(clip);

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
        ? 'Execution Shut Off — Enable'
        : 'Shut Off Execution';
    } catch {
      /* the label keeps its last known state */
    }
  }

  // Closing shrinks the section, inert at once, and hides it once the shrink has played.
  let shown = false;
  let closing = 0;
  function close() {
    if (!shown) return;
    shown = false;
    trigger.setAttribute('aria-expanded', 'false');
    host.classList.remove('is-open');
    host.inert = true;
    closing = setTimeout(() => {
      host.hidden = true;
      feedback.reset();
    }, motion().closeMs + 10);
  }

  // `immediate` shows it open at once, without the grow.
  function open({ immediate = false } = {}) {
    if (shown) return;
    shown = true;
    clearTimeout(closing);
    beforeOpen?.();
    syncTheme();
    host.hidden = false;
    host.inert = false;
    // Lay the closed state out first, so adding .is-open plays the grow.
    if (!immediate) void host.offsetHeight;
    host.classList.add('is-open');
    trigger.setAttribute('aria-expanded', 'true');
    void refresh();
  }

  trigger.addEventListener('click', () => (shown ? close() : open()));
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
    window.dispatchEvent(new Event('v3-signing-out'));
    try {
      await api('/auth/logout', 'POST', {});
    } finally {
      // The shell clears saved conversations and reloads into the sign-in screen.
      window.dispatchEvent(new Event('v3-account-signed-out'));
    }
  });

  return { open, close, syncTheme };
}
