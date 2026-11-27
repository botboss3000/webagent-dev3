'use strict';
// Mailed links and the forgotten-password form. Links are `/app#verify=<token>` (confirm an
// email address) and `/app#reset=<token>` (choose a new password). The token is after `#`, so
// it never reaches the server's logs, Cloudflare or a Referer header; this page reads it,
// removes it from the address bar at once, then posts it. Works signed in or out, in any
// browser. A reset never signs anyone in.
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
