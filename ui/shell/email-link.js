'use strict';
// Email confirmation links (`/app#verify=<token>`). The token is after `#`, so it never
// reaches the server's logs, Cloudflare or a Referer header; this page reads it, removes it
// from the address bar at once, then posts it. Works signed in or out, in any browser.
export function handleEmailLink() {
  const match = /^#verify=([0-9a-f]{64})$/.exec(location.hash);
  if (!location.hash.startsWith('#verify=')) return;
  history.replaceState(null, '', location.pathname + location.search);
  const panel = document.createElement('div');
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-modal', 'true');
  panel.setAttribute('aria-labelledby', 'email-link-title');
  Object.assign(panel.style, {position: 'fixed', inset: '0', zIndex: '10000', display: 'flex', alignItems: 'center', justifyContent: 'center', padding: '16px', background: 'rgba(0,0,0,0.55)'});
  const card = document.createElement('div');
  Object.assign(card.style, {maxWidth: '420px', width: '100%', boxSizing: 'border-box', padding: '20px', borderRadius: '10px', background: 'var(--bg-elev, #1e1e1e)', color: 'var(--fg-1, #eee)', border: '1px solid var(--border, #444)', font: 'inherit'});
  const title = document.createElement('h2');
  title.id = 'email-link-title';
  title.textContent = 'Email address';
  Object.assign(title.style, {margin: '0 0 8px', fontSize: '18px'});
  const text = document.createElement('p');
  text.setAttribute('role', 'status');
  text.textContent = 'Confirming…';
  const done = document.createElement('button');
  done.type = 'button';
  done.textContent = 'Continue';
  Object.assign(done.style, {minHeight: '44px', padding: '8px 16px', marginTop: '8px', borderRadius: '6px', border: '1px solid var(--border-strong, var(--border, #555))', background: 'var(--bg-1, #2a2a2a)', color: 'inherit', font: 'inherit', fontWeight: '600', cursor: 'pointer', webkitTapHighlightColor: 'transparent'});
  done.onclick = () => panel.remove();
  card.append(title, text, done);
  panel.append(card);
  document.body.append(panel);
  done.focus();
  const refused = 'This link is no longer valid. Ask for a new one.';
  if (!match) { text.textContent = refused; return; }
  fetch('/api/v3/auth/email/verify', {method: 'POST', credentials: 'same-origin', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({token: match[1]})})
    .then(response => response.json().catch(() => ({})).then(data => {
      text.textContent = response.ok ? (data.message || 'Your email address is confirmed.') : (data.error || refused);
    }))
    .catch(() => { text.textContent = 'The app could not be reached. Open the link again in a moment.'; });
}
