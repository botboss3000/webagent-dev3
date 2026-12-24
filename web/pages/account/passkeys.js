'use strict';
// Passkeys (Manage account): the account's passkeys with their names and dates, Rename,
// Remove and Add a passkey. Adding and removing first ask the person to confirm it is them in
// a small panel inside the section (one of their passkeys, or the password plus a code when
// they use the authenticator app), not a browser dialog. Both end the account's other
// sign-ins; this one is re-issued by the server, so the new CSRF token from the answer is
// handed back through `onSignIn`.
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { addPasskey, passkeyReauth, passkeysSupported, PASSKEY_SIGN_IN_OFFERED } from '../../components/passkey/passkey.js';

export function mountPasskeys(host, request, onSignIn) {
  let disposed = false;
  // While passkeys are not offered, only an account that already has one sees this section.
  if (!PASSKEY_SIGN_IN_OFFERED) host.hidden = true;
  const node = (tag, text, cls) => { const n = document.createElement(tag); if (text) n.textContent = text; if (cls) n.className = cls; return n; };
  const button = (label, primary) => { const b = node('button', label, 'account-btn' + (primary ? ' account-btn-primary' : '')); b.type = 'button'; b.addEventListener('click', requestTouchVibration); return b; };
  const field = (id, label, input) => { const box = node('div', null, 'account-field'); const l = node('label', label); l.htmlFor = id; input.id = id; box.append(l, input); return box; };
  const input = (type, autocomplete, extra = {}) => { const i = document.createElement('input'); Object.assign(i, {type, autocomplete, maxLength: 1024}, extra); return i; };
  const row = (...items) => { const r = node('div', null, 'account-row account-email-actions'); r.append(...items); return r; };
  const status = node('span', '', 'account-status'); status.setAttribute('role', 'status');
  const title = () => node('h2', 'Passkeys', 'account-section-title');
  const show = (...parts) => { if (!disposed) host.replaceChildren(title(), ...parts); };
  const date = seconds => seconds ? new Date(seconds * 1000).toLocaleDateString(undefined, {year: 'numeric', month: 'short', day: 'numeric'}) : 'never';
  const adopt = data => { if (data?.csrf_token) onSignIn(data.csrf_token); return data; };
  const fail = error => { if (!disposed) status.textContent = error.message; };

  // Ask for a fresh proof, then run `next`. A passkey works on its own; the password needs a
  // code once the authenticator is on, and is no proof at all for an account whose only second
  // factor is a passkey.
  function confirmThen(text, summary, next) {
    const box = node('div', null, 'account-reauth');
    box.append(node('p', text, 'account-session-help'));
    const passkey = summary.passkeys > 0 && passkeysSupported();
    const byPassword = summary.passkeys === 0 || summary.totp;
    const run = async proof => { try { await proof(); await next(); } catch (error) { fail(error); } };
    if (passkey) {
      const use = button('Use a passkey', true);
      use.onclick = () => { use.disabled = true; run(() => passkeyReauth(request)).finally(() => { use.disabled = false; }); };
      box.append(row(use));
    }
    if (byPassword) {
      const password = input('password', 'current-password');
      const code = input('text', 'one-time-code', {inputMode: 'numeric', maxLength: 13});
      box.append(field('passkeys-password', 'Current password', password));
      if (summary.totp) box.append(field('passkeys-code', 'Code from your authenticator app (or a recovery code)', code));
      const go = button('Continue', !passkey);
      go.onclick = () => {
        go.disabled = true;
        // Nothing typed sends no code (not counted as a wrong try); spaces inside a code go.
        const typed = code.value.trim();
        const digits = typed.replace(/\s+/g, '');
        const proof = !summary.totp || !typed ? {} : /^\d{6}$/.test(digits) ? {code: digits} : {recovery_code: typed};
        run(() => request('/auth/reauth', 'POST', {password: password.value, ...proof})).finally(() => { go.disabled = false; });
      };
      box.append(row(go));
    }
    if (!passkey && !byPassword) box.append(node('p', 'Use a browser that can use your passkey to confirm it is you.', 'account-session-help'));
    const cancel = button('Cancel');
    cancel.onclick = () => load();
    box.append(row(cancel, status));
    show(box);
    box.querySelector('input, button')?.focus();
  }

  function nameThen() {
    const box = node('div', null, 'account-reauth');
    box.append(node('p', 'Your browser or phone will ask you to create the passkey with your fingerprint, face or screen lock.', 'account-session-help'));
    const name = input('text', 'off', {maxLength: 64, placeholder: 'For example: Work laptop'});
    box.append(field('passkeys-new-name', 'Name for this passkey', name));
    const create = button('Create passkey', true);
    create.onclick = async () => {
      create.disabled = true;
      status.textContent = 'Waiting for your browser…';
      try {
        adopt(await addPasskey(request, name.value.trim()));
        await load();
        status.textContent = 'Passkey added. Your other sign-ins were ended.';
      } catch (error) { fail(error); }
      finally { create.disabled = false; }
    };
    const cancel = button('Cancel');
    cancel.onclick = () => load();
    box.append(row(create, cancel, status));
    show(box);
    name.focus();
  }

  function renameThen(passkey) {
    const box = node('div', null, 'account-reauth');
    const name = input('text', 'off', {maxLength: 64, value: passkey.label || ''});
    box.append(field('passkeys-rename', 'New name', name));
    const save = button('Save name', true);
    save.onclick = async () => {
      save.disabled = true;
      try { await request('/auth/passkeys/' + encodeURIComponent(passkey.id), 'PATCH', {label: name.value.trim()}); await load(); status.textContent = 'Name saved.'; }
      catch (error) { fail(error); }
      finally { save.disabled = false; }
    };
    const cancel = button('Cancel');
    cancel.onclick = () => load();
    box.append(row(save, cancel, status));
    show(box);
    name.focus();
  }

  async function load() {
    let list, summary;
    try { [list, summary] = await Promise.all([request('/auth/passkeys'), request('/auth/second-factors')]); }
    catch (error) { if (!disposed) host.hidden = false; show(node('p', error.message, 'account-session-help')); return; }
    if (disposed || (host.hidden && !list.passkeys.length)) return;
    host.hidden = false;
    const parts = [node('p', 'Sign in with your fingerprint, face or screen lock instead of a password. After a password, a passkey also works as the second step.', 'account-session-help')];
    for (const passkey of list.passkeys) {
      const line = node('div', null, 'account-signin-row account-passkey');
      const text = node('div', null, 'account-passkey-text');
      text.append(node('strong', passkey.label || 'Passkey'), node('span', `Added ${date(passkey.created_at)} · Last used ${date(passkey.last_used_at)}`, 'account-session-help'));
      if (passkey.possibly_copied) text.append(node('span', 'This passkey may have been copied. Remove it if you did not copy it.', 'account-passkey-warning'));
      const rename = button('Rename');
      rename.onclick = () => renameThen(passkey);
      const remove = button('Remove');
      remove.onclick = () => confirmThen('Removing a passkey signs you out everywhere else.', summary, async () => {
        adopt(await request('/auth/passkeys/' + encodeURIComponent(passkey.id), 'DELETE'));
        await load();
        status.textContent = 'Passkey removed. Your other sign-ins were ended.';
      });
      const actions = node('div', null, 'account-linked-actions');
      actions.append(rename, remove);
      line.append(text, actions);
      parts.push(line);
    }
    if (!list.passkeys.length) parts.push(node('p', 'No passkeys yet.', 'account-session-help'));
    // Where a passkey works and how to get back in without one (design 6.6, 11).
    parts.push(node('p', `A passkey works only at ${location.host}, not at another address of this app. If you lose every passkey and do not use the authenticator app, an administrator has to remove your passkeys after confirming who you are; after that only your password opens the account, so keep it.`, 'account-session-help'));
    const actions = [];
    if (!passkeysSupported()) parts.push(node('p', 'This browser cannot make or use passkeys here.', 'account-session-help'));
    else if (PASSKEY_SIGN_IN_OFFERED && list.passkeys.length < 10) {
      const add = button('Add a passkey', true);
      add.onclick = () => confirmThen('Confirm it is you to add a passkey. Adding one signs you out everywhere else.', summary, async () => nameThen());
      actions.push(add);
    }
    parts.push(row(...actions, status));
    show(...parts);
  }

  load();
  return () => { disposed = true; };
}
