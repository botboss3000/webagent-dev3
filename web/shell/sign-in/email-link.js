'use strict';
// Copied from legacy shell/email-link.js for the new shell; the old app keeps its own copy.
// Mailed links and the forgotten-password form. Links are `/app#verify=<token>` (confirm an
// email address) and `/app#reset=<token>` (choose a new password). The token is after `#`, so
// it never reaches the server's logs, Cloudflare or a Referer header; this page reads it,
// removes it from the address bar at once, then posts it. Works signed in or out, in any
// browser. A reset never signs anyone in.
import { passkeyStep, passkeysSupported } from '../../ui-components/shared/passkey/passkey.js';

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
  Object.assign(shade.style, {position: 'fixed', inset: '0', zIndex: '10000', display: 'flex', alignItems: 'center', justifyContent: 'center', padding: '16px', background: 'rgba(0,0,0,0.55)'});
  const card = el('div');
  Object.assign(card.style, {maxWidth: '420px', width: '100%', boxSizing: 'border-box', padding: '20px', borderRadius: '10px', background: 'var(--bg-elev, #1e1e1e)', color: 'var(--fg-1, #eee)', border: '1px solid var(--border, #444)', font: 'inherit'});
  const title = el('h2', titleText);
  title.id = 'email-link-title';
  Object.assign(title.style, {margin: '0 0 8px', fontSize: '18px'});
  const text = el('p');
  text.setAttribute('role', 'status');
  card.append(title);
  shade.append(card);
  document.body.append(shade);
  const close = button('Continue');
  close.onclick = () => shade.remove();
  return {card, text, close};
}

async function post(path, body) {
  const response = await fetch('/api/v3' + path, {method: 'POST', credentials: 'same-origin', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)});
  const data = await response.json().catch(() => ({}));
  return {ok: response.ok, message: data.message || data.error || ''};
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

function reset(token) {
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
  save.onclick = async () => {
    if (input.value.length < 8) { text.textContent = 'Use at least 8 characters.'; return; }
    save.disabled = true;
    text.textContent = 'Saving…';
    try {
      const {ok, message} = await post('/auth/password-reset/confirm', {token, new_password: input.value});
      text.textContent = ok ? 'Password changed. Sign in.' : (message || REFUSED);
      if (ok) { label.remove(); input.remove(); show.remove(); save.remove(); card.append(close); close.focus(); }
    } catch { text.textContent = 'The app could not be reached. Try again in a moment.'; }
    finally { save.disabled = false; }
  };
  card.append(label, input, show, save, text);
  input.focus();
}

// Handle a mailed link in the address, once, at start-up.
export function handleEmailLink() {
  const hash = location.hash;
  const kind = hash.startsWith('#verify=') ? 'verify' : hash.startsWith('#reset=') ? 'reset' : '';
  if (!kind) return;
  history.replaceState(null, '', location.pathname + location.search);
  const token = (/^#(?:verify|reset)=([0-9a-f]{64})$/.exec(hash) || [])[1] || '';
  (kind === 'verify' ? verify : reset)(token);
}

// The sign-in form's "Forgot password?": one address field and "Send link". The answer is the
// same whatever the address (the server decides); only a verified address gets a mail.
export function mountForgotPassword(toggle, form) {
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
      const {message} = await post('/auth/password-reset', {email: input.value.trim()});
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
