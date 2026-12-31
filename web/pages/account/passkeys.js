'use strict';
// Passkeys, in Password and Authentication (Manage account): the account's passkeys with their names and
// dates, Rename, Remove and Add a passkey. Adding and removing first ask the person to confirm it is
// them. Both end the account's other sign-ins; this one is re-issued by the server (`turn.adopt`).
import { addPasskey, passkeysSupported, PASSKEY_SIGN_IN_OFFERED } from '../../components/passkey/passkey.js';
import { actions, button, confirmStep, day, form, heading, help, item, node, rows, say, status } from '../shared/account-parts.js';

export function mountPasskeys(host, { request }, turn) {
  const line = status(), { adopt } = turn;

  // One name field with a button: naming a new passkey, or renaming one.
  function nameStep(text, label, value, work) {
    const box = node('div', '', 'account-section');
    if (text) box.append(help(text));
    form(box, { label, saved: false, extra: [button('Cancel', '', () => turn.reload())], save: (values) => work(values['passkey-name'].trim()),
      fields: [{ key: 'passkey-name', title: 'Name', value, placeholder: 'For example: Work laptop', maxLength: 64 }] });
    say(line);
    turn.show([box, line]);
  }

  return async (note = '') => {
    const [{ passkeys }, factors] = await Promise.all([request('/auth/passkeys'), request('/auth/second-factors')]);
    if (turn.gone()) return;
    // While passkeys are not offered, only an account that already has one sees them.
    host.hidden = !passkeys.length && !PASSKEY_SIGN_IN_OFFERED;
    if (host.hidden) return;
    say(line, note);
    const ask = (options) => turn.show([confirmStep({ request, factors, cancel: () => turn.reload(), ...options })]);
    const list = rows('Passkeys');
    for (const passkey of passkeys) {
      const name = passkey.label || 'Passkey';
      item(list, name, `Added ${day(passkey.created_at)} · last used ${day(passkey.last_used_at)}`, [
        ['Rename', () => nameStep('', 'Save name', passkey.label || '', async (label) => { await request('/auth/passkeys/' + encodeURIComponent(passkey.id), 'PATCH', { label }); await turn.reload('Name saved.'); })],
        ['Remove', () => ask({ text: `Remove ${name}? This signs you out everywhere else.`, label: 'Remove', danger: true, next: async () => {
          adopt(await request('/auth/passkeys/' + encodeURIComponent(passkey.id), 'DELETE'));
          await turn.reload('Passkey removed. Your other sign-ins were ended.');
        } })]], passkey.possibly_copied ? { warning: 'This passkey may have been copied. Remove it if you did not copy it.' } : {});
    }
    const add = PASSKEY_SIGN_IN_OFFERED && passkeysSupported() && passkeys.length < 10 ? button('Add a passkey', 'primary', () => ask({
      text: 'Confirm it is you to add a passkey. Adding one signs you out everywhere else.',
      next: async () => nameStep('Your browser or phone will ask you to create the passkey with your fingerprint, face or screen lock.', 'Create passkey', '', async (label) => {
        adopt(await addPasskey(request, label));
        await turn.reload('Passkey added. Your other sign-ins were ended.');
      }) })) : null;
    // Where a passkey works and how to get back in without one (design 6.6, 11).
    const more = node('details', '', 'account-more');
    more.append(node('summary', 'If you lose your passkeys'), help(`A passkey works only at ${location.host || 'this address'}. If you lose every passkey and do not use the authenticator app, an administrator has to remove them after confirming who you are; after that only your password opens the account, so keep it.`));
    host.replaceChildren(heading('Passkeys'), help('Your fingerprint, face or screen lock works as the second step after the password.'), list,
      ...(passkeysSupported() ? [] : [help('This browser cannot use passkeys here.')]), ...(add ? [actions(add)] : []), more, line);
  };
}
