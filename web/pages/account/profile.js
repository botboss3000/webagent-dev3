'use strict';
// Profile (Manage account): the display name, the username and the email address in one form with one
// Save. A display name needs nothing more. A new username or a first address also needs the current
// password or a passkey; changing or removing a confirmed address needs the password, and a passkey or
// code too when the account has one. A new address counts once the link mailed to it is opened, and that
// link works only while the sign-in that asked for it lasts.
import { passkeyReauth, passkeysSupported } from '../../components/passkey/passkey.js';
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { button, confirmStep, form, item } from '../shared/account-parts.js';

const sentence = (text) => (text ? text.replace(/[.!?]?$/, (end) => end || '.') : '');

export async function mountProfile(host, page) {
  const { request } = page;
  let disposed = false;

  async function load(note = '') {
    const [mail, factors] = await Promise.all([request('/auth/email'), request('/auth/second-factors').catch(() => ({ passkeys: 0 }))]);
    if (disposed) return;
    const me = page.me(), waiting = mail.pending || mail.ended;
    // What the account has now, once saved: the address stays the confirmed one until a link is opened.
    const saved = { name: me.display_name || me.user || '', user: me.user || '', email: mail.email || '' };
    const now = () => ({ name: made.value('display-name').trim(), user: made.value('login-name').trim(), email: made.value('email-address').trim() });
    const changed = () => { const next = now(); return { name: next.name !== saved.name, user: next.user !== saved.user, email: next.email !== saved.email }; };
    const hasPasskey = factors.passkeys > 0 && passkeysSupported();
    // A confirmed address on an account with a passkey or an authenticator needs the password and that.
    const both = !!saved.email && (factors.passkeys > 0 || factors.totp === true), strict = () => both && changed().email;

    async function save(withPasskey) {
      const next = now(), change = changed(), password = made.value('profile-password'), proof = password ? { current_password: password } : {};
      // Everything is checked first, so a typing mistake does not use up the code.
      if (!next.name || !next.user) throw Error('Enter a display name and a username.');
      if (change.email && next.email && !made.row['email-address'].control.checkValidity()) throw Error('Enter one email address.');
      if (strict() && !password) throw Error('Enter your current password too.');
      if (change.email && !next.email && !await confirmDialog({ title: 'Remove your email address?', text: 'You can then no longer reset a forgotten password by email.', approveLabel: 'Remove', danger: true })) throw Object.assign(Error('Nothing is changed.'), { quiet: true });
      if ((change.user || change.email) && (withPasskey || (strict() && !factors.totp))) await passkeyReauth(request);
      else if (strict()) {
        const typed = made.value('profile-code').trim(), digits = typed.replace(/\s+/g, '');
        // Nothing typed sends no code (not counted as a wrong try).
        await request('/auth/reauth', 'POST', { password, ...(!typed ? {} : /^\d{6}$/.test(digits) ? { code: digits } : { recovery_code: typed }) });
        // The proof lasts 10 minutes; a used code sent again would count as a wrong try.
        made.set('profile-code', '');
      }
      if (change.name || change.user) {
        const profile = await request('/auth/profile', 'PUT', { username: next.user, display_name: next.name, ...(change.user ? proof : {}) });
        Object.assign(saved, { name: next.name, user: next.user });
        page.update(profile);
        page.signal('v3-account-profile', { profile });
      }
      if (!change.email) return load('Saved');
      let answer;
      try { answer = await (next.email ? request('/auth/email', 'PUT', { email: next.email, ...proof }) : request('/auth/email', 'DELETE', proof)); }
      catch (error) { paint(); throw change.name || change.user ? Error('Your name is saved, but not the email address. ' + sentence(error.message)) : error; }
      return load(answer?.message || 'Saved');
    }

    const passkey = button('Use a passkey', '', async () => {
      passkey.disabled = true;
      try { await save(true); } catch (error) { made.say(error.message, !error.quiet); } finally { passkey.disabled = false; }
    });
    const box = document.createElement('div');
    const made = form(box, { extra: [passkey], saved: false, save: () => save(false), fields: [
      { key: 'display-name', title: 'Display name', hint: 'How you appear in the app.', value: saved.name, autocomplete: 'name', maxLength: 128 },
      { key: 'login-name', title: 'Username', hint: 'You sign in with it, and others use it to add you to an agent.', value: saved.user, autocomplete: 'username', maxLength: 128 },
      { key: 'email-address', title: 'Email', value: saved.email, type: 'email', autocomplete: 'email', inputMode: 'email', maxLength: 254,
        hint: !mail.mail_set_up ? 'Mail is not set up on this server, so an address cannot be added yet.' : saved.email ? 'Confirmed. For password resets.' : 'For password resets. We mail a link to confirm it.' },
      { key: 'profile-password', title: 'Current password', hint: 'A new username or email needs it.', type: 'password', autocomplete: 'current-password' },
      { key: 'profile-code', title: 'Code from your authenticator app', hint: hasPasskey ? 'Or a recovery code, or use a passkey instead.' : 'Or a recovery code.', autocomplete: 'one-time-code', inputMode: 'numeric', maxLength: 13 }] });
    made.row['email-address'].control.disabled = !mail.mail_set_up;

    // An address a link is waiting on (masked by the server) stands right under the field, until something is edited.
    const list = document.createElement('div');
    list.className = 'cfr-stage';
    const resend = () => {
      made.bar.hidden = true;
      for (const key of ['display-name', 'login-name', 'email-address']) made.row[key].control.disabled = true;
      list.replaceChildren(confirmStep({ request, factors: both ? factors : { ...factors, totp: false }, both, plain: !both, label: 'Send again', text: 'Confirm it is you to send the link to ' + waiting + ' again.', cancel: () => load(),
        next: async (password) => load((await request('/auth/email/resend', 'POST', password ? { current_password: password } : {}))?.message || 'Sent again.') }));
      list.querySelector('input,button')?.focus();
    };
    if (waiting) item(list, waiting, mail.pending ? 'Open the link we sent within 24 hours, while you stay signed in ' + (mail.here ? 'here.' : 'where you asked for it.') : 'This link stopped working when the sign-in that asked for it ended.', [['Send again', resend]], { tag: 'Not confirmed' });
    made.row['email-address'].row.after(list);

    // The password and code show only when a change needs them.
    function paint() {
      const { name, user, email } = changed(), ask = user || email;
      list.hidden = !waiting || name || ask;
      made.row['profile-password'].row.hidden = !ask;
      made.row['profile-code'].row.hidden = !(strict() && factors.totp);
      // Save itself asks for the passkey when that is the account's only other step.
      passkey.hidden = !ask || !hasPasskey || (strict() && !factors.totp);
    }
    made.list.addEventListener('input', () => { if (!made.bar.hidden) paint(); });
    paint();
    host.replaceChildren(box);
    if (note) made.say(note);
  }
  await load();
  return () => { disposed = true; };
}
