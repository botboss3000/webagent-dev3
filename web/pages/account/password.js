'use strict';
// Password, in Password and Authentication (Manage account). A changed password ends every sign-in,
// this one included.
import { button, form, help, item, node, rows } from '../shared/account-parts.js';

export function mountPassword(host, page, turn) {
  function change() {
    const box = node('div', '', 'account-section');
    box.append(help('Changing your password signs you out everywhere, here too.'));
    const made = form(box, { label: 'Change password', saved: false, extra: [button('Cancel', '', () => turn.reload())], fields: [
      { key: 'current-password', title: 'Current password', type: 'password', autocomplete: 'current-password' },
      { key: 'new-password', title: 'New password', hint: 'At least 8 characters.', type: 'password', autocomplete: 'new-password' },
      { key: 'new-password-again', title: 'New password again', type: 'password', autocomplete: 'new-password' }],
    save: async (values) => {
      if (!values['current-password']) throw Error('Enter your current password.');
      if (values['new-password'].length < 8) throw Error('The new password needs at least 8 characters.');
      if (values['new-password'] !== values['new-password-again']) throw Error('The two new passwords do not match.');
      try { await page.request('/auth/change-password', 'POST', { current_password: values['current-password'], new_password: values['new-password'] }); }
      catch (error) {
        if (error.status !== 403 || error.message !== 'Current password is incorrect') throw error;
        const field = made.row['current-password'].control;
        field.setAttribute('aria-invalid', 'true'); field.focus();
        throw Error('That is not your current password.');
      }
      page.signal('v3-account-signed-out', { message: 'Password changed. Sign in again.' });
    } });
    made.row['current-password'].control.addEventListener('input', (event) => event.target.removeAttribute('aria-invalid'));
    // A difference shows while the second password is typed; after the form's own input handling.
    box.addEventListener('input', () => {
      const again = made.value('new-password-again');
      if (again && again !== made.value('new-password')) made.say('The two new passwords do not match yet.', true);
    });
    turn.show([box]);
  }
  return async () => {
    const list = rows();
    item(list, 'Password', 'Changing it signs you out everywhere, here too.', [['Change', change]]);
    host.replaceChildren(list);
  };
}
