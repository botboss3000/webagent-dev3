'use strict';
// Authenticator app (Manage account): turn the second sign-in step on or off and make new
// recovery codes. Every change first asks the person to confirm it is them (password, plus a
// code once the authenticator is on) in a small panel inside the section, not a browser
// dialog. A change ends the account's other sign-ins; this one is re-issued by the server, so
// the new CSRF token from the answer is handed back through `onSignIn`.
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { passkeyReauth, passkeysSupported } from '../../components/passkey/passkey.js';

export function mountSecondFactor(host, request, onSignIn) {
  let disposed = false;
  const node = (tag, text, cls) => { const n = document.createElement(tag); if (text) n.textContent = text; if (cls) n.className = cls; return n; };
  const button = (label, primary) => { const b = node('button', label, 'account-btn' + (primary ? ' account-btn-primary' : '')); b.type = 'button'; b.addEventListener('click', requestTouchVibration); return b; };
  const field = (id, label, input) => { const box = node('div', null, 'account-field'); const l = node('label', label); l.htmlFor = id; input.id = id; box.append(l, input); return box; };
  const input = (type, autocomplete, extra = {}) => { const i = document.createElement('input'); Object.assign(i, {type, autocomplete, maxLength: 1024}, extra); return i; };
  const status = node('span', '', 'account-status'); status.setAttribute('role', 'status');

  // An answer that re-issued this sign-in carries its new CSRF token.
  const adopt = data => { if (data?.csrf_token) onSignIn(data.csrf_token); return data; };

  function codesPanel(codes) {
    const box = node('div', null, 'account-codes');
    box.append(node('p', 'Recovery codes. Each works once if you lose your phone. They are shown only now.', 'account-session-help'));
    const list = node('pre', codes.join('\n'), 'account-codes-list');
    const copy = button('Copy');
    copy.onclick = () => navigator.clipboard?.writeText(codes.join('\n')).then(() => { status.textContent = 'Copied.'; }).catch(() => { status.textContent = 'Copy is not available here; select the codes instead.'; });
    const save = button('Download');
    save.onclick = () => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob([codes.join('\n') + '\n'], {type: 'text/plain'})); a.download = 'webagent-recovery-codes.txt'; a.click(); URL.revokeObjectURL(a.href); };
    const saved = button('I saved them', true);
    saved.onclick = () => load();
    const row = node('div', null, 'account-row account-email-actions');
    row.append(copy, save, saved);
    box.append(list, row);
    return box;
  }

  // Ask for a fresh proof, then run `next`. With a passkey on the account, one of its passkeys
  // is a proof on its own; the password alone is none once any second factor is on.
  function confirmThen(title, needsCode, next, passkeys = 0) {
    const box = node('div', null, 'account-reauth');
    box.append(node('p', title, 'account-session-help'));
    if (passkeys > 0 && passkeysSupported()) {
      const use = button('Use a passkey', true);
      use.onclick = async () => {
        use.disabled = true;
        try { await passkeyReauth(request); await next(); }
        catch (error) { if (!disposed) status.textContent = error.message; }
        finally { use.disabled = false; }
      };
      const passkeyRow = node('div', null, 'account-row account-email-actions');
      passkeyRow.append(use);
      box.append(passkeyRow);
    }
    const password = input('password', 'current-password');
    const byPassword = !(passkeys > 0 && !needsCode);
    if (byPassword) box.append(field('second-factor-password', 'Current password', password));
    const code = input('text', 'one-time-code', {inputMode: 'numeric', maxLength: 13});
    if (needsCode) box.append(field('second-factor-code', 'Code from your authenticator app (or a recovery code)', code));
    const go = button('Continue', true);
    go.hidden = !byPassword;
    const cancel = button('Cancel');
    cancel.onclick = () => load();
    go.onclick = async () => {
      go.disabled = true;
      try {
        // Nothing typed sends no code (not counted as a wrong try); spaces inside a code go.
        const typed = code.value.trim();
        const digits = typed.replace(/\s+/g, '');
        const proof = !needsCode || !typed ? {} : /^\d{6}$/.test(digits) ? {code: digits} : {recovery_code: typed};
        await request('/auth/reauth', 'POST', {password: password.value, ...proof});
        await next();
      } catch (error) { if (!disposed) status.textContent = error.message; }
      finally { go.disabled = false; }
    };
    const row = node('div', null, 'account-row account-email-actions');
    row.append(go, cancel, status);
    box.append(row);
    host.replaceChildren(node('h2', 'Authenticator app', 'account-section-title'), box);
    box.querySelector('input, button')?.focus();
  }

  async function setup() {
    const data = await request('/auth/totp/setup', 'POST', {});
    const box = node('div', null, 'account-reauth');
    box.append(node('p', 'Add WebAgent to your authenticator app, then type the 6-digit code it shows.', 'account-session-help'));
    const open = node('a', 'Open in authenticator app', 'account-btn');
    open.href = data.link;
    const key = node('code', data.key, 'account-codes-list');
    const copy = button('Copy key');
    copy.onclick = () => navigator.clipboard?.writeText(data.key.replace(/ /g, '')).then(() => { status.textContent = 'Copied.'; }).catch(() => {});
    const code = input('text', 'one-time-code', {inputMode: 'numeric', maxLength: 6});
    const turnOn = button('Turn on', true);
    turnOn.onclick = async () => {
      turnOn.disabled = true;
      try {
        const answer = adopt(await request('/auth/totp/enable', 'POST', {code: code.value.trim()}));
        host.replaceChildren(node('h2', 'Authenticator app', 'account-section-title'), codesPanel(answer.recovery_codes));
      } catch (error) { status.textContent = error.message; }
      finally { turnOn.disabled = false; }
    };
    const cancel = button('Cancel');
    cancel.onclick = () => load();
    const keyRow = node('div', null, 'account-row account-email-actions');
    keyRow.append(open, copy);
    const row = node('div', null, 'account-row account-email-actions');
    row.append(turnOn, cancel, status);
    box.append(keyRow, node('p', 'Or type this key:', 'account-session-help'), key, field('second-factor-new-code', 'Code from the app', code), row);
    host.replaceChildren(node('h2', 'Authenticator app', 'account-section-title'), box);
    code.focus();
  }

  async function load() {
    let data;
    try { data = await request('/auth/second-factors'); }
    catch (error) { if (!disposed) host.replaceChildren(node('h2', 'Authenticator app', 'account-section-title'), node('p', error.message, 'account-session-help')); return; }
    if (disposed) return;
    const parts = [node('h2', 'Authenticator app', 'account-section-title')];
    const line = node('p', null, 'account-session-help');
    line.append(node('span', data.totp ? 'On' : 'Off', 'account-email-tag' + (data.totp ? ' account-email-confirmed' : '')), ' ',
      data.totp ? `Sign-in asks for a code. ${data.recovery_codes_left} recovery codes left.` : 'Add a code from an app on your phone to every sign-in.');
    parts.push(line);
    const row = node('div', null, 'account-row account-email-actions');
    const run = work => async () => { try { await work(); } catch (error) { status.textContent = error.message; } };
    if (data.totp) {
      const off = button('Turn off');
      off.onclick = () => confirmThen('Turning off the authenticator signs you out everywhere else.', true, run(async () => { adopt(await request('/auth/totp', 'DELETE')); await load(); status.textContent = 'Authenticator turned off.'; }), data.passkeys);
      const codes = button('Make new recovery codes');
      codes.onclick = () => confirmThen('New codes replace the old ones and sign you out everywhere else.', true, run(async () => {
        const answer = adopt(await request('/auth/recovery-codes', 'POST', {}));
        host.replaceChildren(node('h2', 'Authenticator app', 'account-section-title'), codesPanel(answer.recovery_codes));
      }), data.passkeys);
      row.append(off, codes);
    } else {
      const on = button('Set up', true);
      on.onclick = () => confirmThen('Confirm it is you to set up the authenticator.', false, run(setup), data.passkeys);
      row.append(on);
    }
    row.append(status);
    parts.push(row);
    host.replaceChildren(...parts);
  }

  load();
  return () => { disposed = true; };
}
