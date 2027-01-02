'use strict';
// Copied from legacy shell/email-link.js for the new shell; the old app keeps its own copy.
// Mailed links and the forgotten-password form. Links are `/app#verify=<token>` (confirm an
// email address) and `/app#reset=<token>` (choose a new password). The token is after `#`, so
// it never reaches the server's logs, Cloudflare or a Referer header; this page reads it,
// removes it from the address bar at once, then posts it. Works signed in or out, in any
// browser. A reset never signs anyone in.
import { passkeyStep, passkeysSupported } from '../../components/passkey/passkey.js';

const REFUSED = 'This link is no longer valid. Ask for a new one.';

function el(tag, text) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  return node;
}

function button(label) {
  const b = el('button', label);
  b.type = 'button';
  Object.assign(b.style, {minHeight: '44px', padding: '8px 16px', marginTop: '8px', marginRight: '8px', borderRadius: '6px', border: '1px solid var(--border-strong, var(--border, #555))', background: 'var(--bg-1, #2a2a2a)', color: 'inherit', font: 'inherit', fontWeight: '600', cursor: 'pointer', webkitTapHighlightColor: 'transparent'});
  return b;
}

// A centred panel over the page with a title and a status line; returns its parts.
function panel(titleText) {
  const shade = el('div');
  shade.setAttribute('role', 'dialog');
  shade.setAttribute('aria-modal', 'true');
  shade.setAttribute('aria-labelledby', 'email-link-title');
  // Scrolls when the card is taller than the screen (a long passkey list on a phone); the
  // card's auto margins centre it otherwise.
  Object.assign(shade.style, {position: 'fixed', inset: '0', zIndex: '10000', display: 'flex', overflowY: 'auto', padding: '16px', boxSizing: 'border-box', background: 'rgba(0,0,0,0.55)'});
  const card = el('div');
  Object.assign(card.style, {maxWidth: '420px', width: '100%', margin: 'auto', boxSizing: 'border-box', padding: '20px', borderRadius: '10px', background: 'var(--bg-elev, #1e1e1e)', color: 'var(--fg-1, #eee)', border: '1px solid var(--border, #444)', font: 'inherit'});
  const title = el('h2', titleText);
  title.id = 'email-link-title';
  Object.assign(title.style, {margin: '0 0 8px', fontSize: '18px'});
  const text = el('p');
  text.setAttribute('role', 'status');
  card.append(title);
  shade.append(card);
  // Over the sign-in box that covers the app (sign-in.js, `over`), only what is inside it can be used.
  (document.querySelector('dialog#app-restricted-overlay[data-over]') || document.body).append(shade);
  const close = button('Continue');
  close.onclick = () => shade.remove();
  return {card, text, close};
}

async function post(path, body) {
  const response = await fetch('/api/v3' + path, {method: 'POST', credentials: 'same-origin', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)});
  const data = await response.json().catch(() => ({}));
  return {ok: response.ok, status: response.status, message: data.message || data.error || '', data};
}

const shortDate = seconds => seconds ? new Date(seconds * 1000).toLocaleDateString(undefined, {year: 'numeric', month: 'short', day: 'numeric'}) : 'never';

// What the reset link guards, shown on the reset panel before the new password: the
// username, the passkeys and the authenticator app. Ones added in the last 30 days get a
// Remove box (someone who added one with a stolen password cannot keep the account after a
// reset); older ones can only be removed by the administrator. Resolves to a function giving
// the ids of the boxes ticked. Rejects with {status} when the look-up fails.
async function resetChoices(token, card, before) {
  const {ok, data, status} = await post('/auth/password-reset/confirm', {token, inspect: true})
    .catch(() => ({ok: false, data: {}, status: 0}));
  if (!ok) throw {status};
  if (data.username) card.insertBefore(el('p', 'Account: ' + String(data.username)), before);
  const rows = (Array.isArray(data.passkeys) ? data.passkeys : []).map(passkey => ({
    id: String(passkey.id || ''), removable: passkey.removable === true,
    words: 'Passkey "' + String(passkey.label || 'Passkey') + '", added ' + shortDate(passkey.created_at) + ', last used ' + shortDate(passkey.last_used_at)}));
  if (data.authenticator) rows.push({id: 'authenticator', removable: data.authenticator.removable === true,
    words: 'Authenticator app, on since ' + shortDate(data.authenticator.enabled_at)});
  if (!rows.length) return () => [];
  const box = el('fieldset');
  Object.assign(box.style, {border: '1px solid var(--border, #555)', borderRadius: '6px', margin: '12px 0 4px', padding: '8px 12px', minWidth: '0'});
  box.append(el('legend', 'Sign-in methods on this account'));
  box.append(el('p', 'Tick any you do not recognise: whoever added it could still sign in. Only ones added in the last 30 days can be removed here.'));
  const checks = rows.map((row, index) => {
    const line = el(row.removable ? 'label' : 'div');
    Object.assign(line.style, {display: 'flex', gap: '8px', alignItems: 'flex-start', minHeight: '44px', padding: '6px 0', cursor: row.removable ? 'pointer' : 'default'});
    const words = el('span', row.removable ? 'Remove: ' + row.words + ' (added recently)' : row.words + '. Not yours? Ask the administrator to remove it.');
    Object.assign(words.style, {minWidth: '0', overflowWrap: 'anywhere'});
    if (!row.removable) { line.append(words); box.append(line); return null; }
    const check = el('input');
    Object.assign(check, {type: 'checkbox', id: 'reset-method-' + index, value: row.id});
    Object.assign(check.style, {width: '20px', height: '20px', margin: '2px 0 0', flex: 'none'});
    line.append(check, words);
    box.append(line);
    return check;
  }).filter(Boolean);
  card.insertBefore(box, before);
  return () => checks.filter(check => check.checked).map(check => check.value);
}

function verify(token) {
  const {card, text, close} = panel('Email address');
  text.textContent = 'Confirming…';
  card.append(text, close);
  close.focus();
  if (!token) { text.textContent = REFUSED; return; }
  post('/auth/email/verify', {token})
    .then(({ok, message}) => { text.textContent = ok ? (message || 'Your email address is confirmed.') : (message || REFUSED); })
    .catch(() => { text.textContent = 'The app could not be reached. Open the link again in a moment.'; });
}

/** The new-password panel; `methods` looks up what the link guards (the Components page gives its own). */
export function reset(token, methods = resetChoices) {
  const {card, text, close} = panel('Choose a new password');
  if (!token) { text.textContent = REFUSED; card.append(text, close); close.focus(); return; }
  const label = el('label', 'New password (at least 8 characters)');
  label.htmlFor = 'reset-new-password';
  Object.assign(label.style, {display: 'block', margin: '4px 0'});
  const input = el('input');
  Object.assign(input, {id: 'reset-new-password', type: 'password', autocomplete: 'new-password', minLength: 8, maxLength: 1024});
  Object.assign(input.style, {width: '100%', boxSizing: 'border-box', padding: '10px', font: 'inherit', borderRadius: '6px', border: '1px solid var(--border, #555)', background: 'var(--bg-1, #2a2a2a)', color: 'inherit'});
  const show = button('Show');
  show.setAttribute('aria-pressed', 'false');
  show.onclick = () => { const hidden = input.type === 'password'; input.type = hidden ? 'text' : 'password'; show.textContent = hidden ? 'Hide' : 'Show'; show.setAttribute('aria-pressed', String(hidden)); };
  const save = button('Change password');
  // Off until the sign-in methods are listed, so a reset never runs without the list.
  save.disabled = true;
  let chosen = () => [];
  save.onclick = async () => {
    if (input.value.length < 8) { text.textContent = 'Use at least 8 characters.'; return; }
    save.disabled = true;
    text.textContent = 'Saving…';
    try {
      const remove_passkeys = chosen();
      const {ok, message, data} = await post('/auth/password-reset/confirm', {token, new_password: input.value, ...(remove_passkeys.length ? {remove_passkeys} : {})});
      if (!ok) { text.textContent = message || REFUSED; return; }
      const name = data.username ? ' as ' + String(data.username) : '';
      const guarded = data.passkeys_left > 0 || data.authenticator_on;
      // An account at one agent is signed in to in that agent's chat, not in this app's own form.
      const where = token.startsWith('app_accounts.') ? '' : ' in the chat of the agent the mail named';
      text.textContent = 'Password changed. Sign in' + name + where + '.' + (guarded ? ' Sign-in still asks for a passkey or a code.' : '');
      for (const node of card.querySelectorAll('fieldset, p:not([role=status])')) node.remove();
      label.remove(); input.remove(); show.remove(); save.remove(); card.append(close); close.focus();
    } catch { text.textContent = 'The app could not be reached. Try again in a moment.'; }
    finally { save.disabled = false; }
  };
  card.append(label, input, show, save, text);
  input.focus();
  const load = () => {
    text.textContent = 'Loading the sign-in methods on this account…';
    methods(token, card, label).then(choices => {
      chosen = choices;
      save.disabled = false;
      text.textContent = '';
    }).catch(({status}) => {
      if (status === 400) {
        text.textContent = REFUSED;
        label.remove(); input.remove(); show.remove(); save.remove(); card.append(close);
        return;
      }
      text.textContent = 'The sign-in methods on this account could not be loaded.';
      const again = button('Try again');
      const without = button('Continue without the list');
      again.onclick = () => { again.remove(); without.remove(); load(); };
      without.onclick = () => { again.remove(); without.remove(); text.textContent = ''; save.disabled = false; };
      card.insertBefore(again, text);
      card.insertBefore(without, text);
    });
  };
  load();
}

// Handle a mailed link in the address, once, at start-up.
export function handleEmailLink() {
  const hash = location.hash;
  const kind = hash.startsWith('#verify=') ? 'verify' : hash.startsWith('#reset=') ? 'reset' : '';
  if (!kind) return;
  history.replaceState(null, '', location.pathname + location.search);
  const token = (/^#(?:verify|reset)=((?:app_accounts|acc_[0-9a-f]{32})\.[0-9a-f]{64})$/.exec(hash) || [])[1] || '';
  (kind === 'verify' ? verify : reset)(token);
}

// The sign-in form's "Forgot password?": one address field and "Send link". The answer is the
// same whatever the address (the server decides); only a verified address gets a mail. `agent` is
// the agent whose accounts are meant; none: the app's own.
export function mountForgotPassword(toggle, form, agent = '') {
  if (!toggle || !form) return;
  const input = form.querySelector('input');
  const status = form.querySelector('[role=status]');
  toggle.onclick = () => { form.hidden = !form.hidden; toggle.setAttribute('aria-expanded', String(!form.hidden)); if (!form.hidden) input.focus(); };
  form.onsubmit = async event => {
    event.preventDefault();
    const submit = form.querySelector('button[type=submit]');
    submit.disabled = true;
    status.textContent = 'Sending…';
    try {
      const {message} = await post('/auth/password-reset', {email: input.value.trim(), ...(agent && {agent})});
      status.textContent = message || 'Try again in a moment.';
    } catch { status.textContent = 'The app could not be reached. Try again in a moment.'; }
    finally { submit.disabled = false; }
  };
}

// The second sign-in step: a passkey, a 6-digit code from the authenticator app, or a
// recovery code, as the account's `methods` allow. Resolves to the sign-in answer (cookie set
// by the server) or null when the person goes back.
export function secondStep(step, methods = ['totp', 'recovery']) {
  return new Promise(resolve => {
    const codes = methods.includes('totp');
    const passkey = methods.includes('passkey') && passkeysSupported();
    const {card, text, close} = panel(codes ? 'Enter your code' : 'Confirm with your passkey');
    close.remove();
    let recovery = false;
    const label = el('label', 'Code from your authenticator app');
    label.htmlFor = 'second-step-code';
    Object.assign(label.style, {display: 'block', margin: '4px 0'});
    const input = el('input');
    Object.assign(input, {id: 'second-step-code', inputMode: 'numeric', autocomplete: 'one-time-code', maxLength: 6, pattern: '[0-9]*'});
    Object.assign(input.style, {width: '100%', boxSizing: 'border-box', padding: '10px', font: 'inherit', fontSize: '20px', letterSpacing: '4px', borderRadius: '6px', border: '1px solid var(--border, #555)', background: 'var(--bg-1, #2a2a2a)', color: 'inherit'});
    const go = button('Sign in');
    const swap = button('Use a recovery code');
    const back = button('Back');
    const shade = card.parentElement;
    const finish = value => { shade.remove(); resolve(value); };
    swap.onclick = () => {
      recovery = !recovery;
      label.textContent = recovery ? 'One of your recovery codes' : 'Code from your authenticator app';
      Object.assign(input, recovery ? {inputMode: 'text', autocomplete: 'off', maxLength: 13, pattern: '.*'} : {inputMode: 'numeric', autocomplete: 'one-time-code', maxLength: 6, pattern: '[0-9]*'});
      swap.textContent = recovery ? 'Use the authenticator app' : 'Use a recovery code';
      input.value = '';
      input.focus();
    };
    back.onclick = () => finish(null);
    go.onclick = async () => {
      go.disabled = true;
      text.textContent = 'Checking…';
      try {
        const response = await fetch('/api/v3/auth/login/second-factor', {method: 'POST', credentials: 'same-origin', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({step, ...(recovery ? {recovery_code: input.value.trim()} : {code: input.value.trim()})})});
        const data = await response.json().catch(() => ({}));
        if (response.ok) return finish(data);
        text.textContent = response.status === 401 ? 'That code is not right. Try the newest code, or go back and sign in again.' : (data.error || 'Try again in a moment.');
      } catch { text.textContent = 'The app could not be reached. Try again in a moment.'; }
      finally { go.disabled = false; }
    };
    input.addEventListener('keydown', event => { if (event.key === 'Enter') go.click(); });
    const usePasskey = button('Use your passkey');
    usePasskey.onclick = async () => {
      usePasskey.disabled = true;
      text.textContent = 'Waiting for your passkey…';
      try {
        const signed = await passkeyStep(step);
        if (signed) return finish(signed);
        text.textContent = '';
      } catch (error) { text.textContent = error.status === 401 ? 'That passkey did not confirm it. Try again, or go back and sign in again.' : (error.message || 'Try again in a moment.'); }
      finally { usePasskey.disabled = false; }
    };
    if (!codes && !passkey) text.textContent = 'This browser cannot use your passkey. Sign in on a browser that can, or ask an administrator for help.';
    card.append(...(passkey ? [usePasskey] : []), ...(codes ? [label, input, go, swap] : []), back, text);
    (passkey ? usePasskey : codes ? input : back).focus();
  });
}
