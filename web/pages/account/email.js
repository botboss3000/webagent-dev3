'use strict';
// Email address (Manage account): the confirmed address, the address a link is waiting on
// (masked), and the controls to change, resend or remove it. The first address needs the
// current password or a passkey; changing or removing a confirmed one needs the password, and
// also a passkey or code when the account has one. The link works only while the sign-in that
// asked for it lasts. On a server without mail settings the section says so and
// offers nothing.
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { passkeyReauth, passkeysSupported } from '../../components/passkey/passkey.js';

export function mountEmail(host, request) {
  let disposed = false;
  const node = (tag, text, cls) => { const n = document.createElement(tag); if (text) n.textContent = text; if (cls) n.className = cls; return n; };
  const field = (id, label, input) => { const box = node('div', null, 'account-field'); const l = node('label', label); l.htmlFor = id; input.id = id; box.append(l, input); return box; };
  const input = (type, autocomplete) => { const i = document.createElement('input'); i.type = type; i.autocomplete = autocomplete; i.maxLength = type === 'email' ? 254 : 1024; return i; };
  const button = (label, primary) => { const b = node('button', label, 'account-btn' + (primary ? ' account-btn-primary' : '')); b.type = 'button'; b.addEventListener('click', requestTouchVibration); return b; };
  const status = node('span', '', 'account-status'); status.setAttribute('role', 'status');

  async function act(b, work) {
    b.disabled = true;
    try { const data = await work(); if (!disposed) { await load(); status.textContent = data?.message || 'Done.'; } }
    catch (error) { if (!disposed) status.textContent = error.message; }
    finally { b.disabled = false; }
  }

  async function load() {
    let data, factors;
    try { [data, factors] = await Promise.all([request('/auth/email'), request('/auth/second-factors').catch(() => ({}))]); }
    catch (error) { if (!disposed) { host.replaceChildren(node('h2', 'Email address', 'account-section-title'), node('p', error.message, 'account-session-help')); } return; }
    if (disposed) return;
    const parts = [node('h2', 'Email address', 'account-section-title')];
    if (!data.mail_set_up) {
      parts.push(node('p', 'Mail is not set up on this server, so an email address cannot be added yet.', 'account-session-help'));
      host.replaceChildren(...parts);
      return;
    }
    const hasPasskey = factors.passkeys > 0 && passkeysSupported();
    // A confirmed address on an account with a passkey or an authenticator changes only with
    // the password and a passkey or code together.
    const strict = !!data.email && (factors.passkeys > 0 || factors.totp === true);
    const line = node('p', null, 'account-session-help');
    if (data.email) {
      line.append(node('strong', data.email), ' ', node('span', 'Confirmed', 'account-email-tag account-email-confirmed'));
    } else {
      line.append(node('span', 'No confirmed address', 'account-email-tag'));
    }
    parts.push(line);
    if (data.pending) parts.push(node('p', 'A link is waiting to be opened at ' + data.pending + '. It works for 24 hours, as long as you stay signed in ' + (data.here ? 'here: open it before you sign out.' : 'where you asked for it.'), 'account-session-help'));
    if (data.ended) parts.push(node('p', 'The link sent to ' + data.ended + ' stopped working when the sign-in that asked for it ended. Send it again.', 'account-session-help'));
    if (strict) parts.push(node('p', 'Changing or removing this address needs your current password and ' + (factors.totp ? (factors.passkeys > 0 ? 'a passkey or a code from your authenticator app.' : 'a code from your authenticator app.') : 'a passkey.'), 'account-session-help'));
    const address = input('email', 'email'); address.inputMode = 'email';
    parts.push(field('account-email-address', data.email ? 'New email address' : 'Email address', address));
    const password = input('password', 'current-password');
    parts.push(field('account-email-password', 'Current password', password));
    const code = input('text', 'one-time-code'); code.inputMode = 'numeric'; code.maxLength = 13;
    if (strict && factors.totp) parts.push(field('account-email-code', 'Code from your authenticator app', code));
    // With a code typed, prove this sign-in first, then send the request with the password.
    // The proof lasts 10 minutes, so the code field is emptied once it was accepted: a second
    // press must not send the used code again (that would count as a wrong try).
    const proved = async () => {
      const typed = code.value.trim();
      const digits = typed.replace(/\s+/g, '');
      if (!(strict && factors.totp && typed)) return;
      await request('/auth/reauth', 'POST', { password: password.value, ...(/^\d{6}$/.test(digits) ? { code: digits } : { recovery_code: typed }) });
      code.value = '';
    };
    const withPassword = () => (password.value ? { current_password: password.value } : {});
    const row = node('div', null, 'account-row account-email-actions');
    const send = button(data.email ? 'Change address' : 'Send link', true);
    // The address is checked here first, so a typing mistake does not use up the code.
    send.onclick = () => act(send, async () => { if (!address.value.trim() || !address.checkValidity()) throw Error('Enter one email address'); await proved(); return request('/auth/email', 'PUT', { email: address.value.trim(), ...withPassword() }); });
    row.append(send);
    if (hasPasskey) {
      // A passkey: a fresh proof for this sign-in, then the request (with the password too for
      // a confirmed address on such an account).
      const withPasskey = button(strict ? 'Confirm with a passkey and change' : 'Use a passkey instead');
      withPasskey.onclick = () => act(withPasskey, async () => { await passkeyReauth(request); return request('/auth/email', 'PUT', { email: address.value.trim(), ...(strict ? withPassword() : {}) }); });
      row.append(withPasskey);
    }
    if (data.pending || data.ended) {
      // From another sign-in, or after the asking one ended, this needs the same proof as a new address.
      const resend = button('Send the link again');
      resend.onclick = () => act(resend, async () => { await proved(); return request('/auth/email/resend', 'POST', withPassword()); });
      row.append(resend);
      if (hasPasskey && strict) {
        const resendWithPasskey = button('Confirm with a passkey and send again');
        resendWithPasskey.onclick = () => act(resendWithPasskey, async () => { await passkeyReauth(request); return request('/auth/email/resend', 'POST', withPassword()); });
        row.append(resendWithPasskey);
      }
    }
    if (data.email) {
      const remove = button('Remove address');
      remove.onclick = () => act(remove, async () => { await proved(); return request('/auth/email', 'DELETE', withPassword()); });
      row.append(remove);
      if (hasPasskey && strict) {
        const removeWithPasskey = button('Confirm with a passkey and remove');
        removeWithPasskey.onclick = () => act(removeWithPasskey, async () => { await passkeyReauth(request); return request('/auth/email', 'DELETE', withPassword()); });
        row.append(removeWithPasskey);
      }
    }
    row.append(status);
    parts.push(row);
    host.replaceChildren(...parts);
  }

  load();
  return () => { disposed = true; };
}
