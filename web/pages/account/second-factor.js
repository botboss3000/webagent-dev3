'use strict';
// Authenticator app, in Password and Authentication (Manage account): the switch for the second sign-in
// step, and new recovery codes. Every change first asks the person to confirm it is them. A change ends
// the account's other sign-ins; this one is re-issued by the server (`turn.adopt`).
import { brand } from '../../shared-assets/brand/brand.js';
import { createToggleRow } from '../../components/config-rows/config-rows.js';
import { actions, button, confirmStep, form, help, item, node, rows, say, status } from '../shared/account-parts.js';

export function mountSecondFactor(host, { request }, turn) {
  const line = status(), { adopt } = turn;
  const copy = (text) => navigator.clipboard?.writeText(text).then(() => say(line, 'Copied.'), () => say(line, 'Copy is not available here; select the text instead.', true));

  function showCodes(codes) {
    const text = codes.join('\n');
    const download = button('Download', '', () => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob([text + '\n'], { type: 'text/plain' })); a.download = 'webagent-recovery-codes.txt'; a.click(); URL.revokeObjectURL(a.href); });
    say(line);
    turn.show([help('Save these recovery codes now. Each works once if you lose your phone, and they are not shown again.'), node('pre', text, 'account-codes'),
      actions(button('I saved them', 'primary', () => turn.reload()), button('Copy', '', () => copy(text)), download), line], true);
  }

  async function setup() {
    const data = await request('/auth/totp/setup', 'POST', {});
    const open = node('a', 'Open in the app', 'btn'); open.href = data.link;
    const box = node('div', '', 'account-section');
    box.append(help(`1. Add ${brand.name} to your authenticator app, with the button on this phone or by typing the key.`), node('code', data.key, 'account-codes'),
      actions(open, button('Copy key', '', () => copy(data.key.replace(/ /g, '')))));
    form(box, { label: 'Turn on', saved: false, extra: [button('Cancel', '', () => turn.reload())], fields: [{ key: 'totp-code', title: '2. Type the 6-digit code it shows', autocomplete: 'one-time-code', inputMode: 'numeric', maxLength: 6 }],
      save: async (values) => showCodes(adopt(await request('/auth/totp/enable', 'POST', { code: values['totp-code'].trim() })).recovery_codes) });
    say(line);
    turn.show([box, line]);
  }

  return async (note = '') => {
    const factors = await request('/auth/second-factors');
    if (turn.gone()) return;
    say(line, note);
    const ask = (options) => turn.show([confirmStep({ request, factors, cancel: () => turn.reload(), ...options })]);
    const list = rows();
    createToggleRow(list, { title: 'Authenticator app', hint: 'Signing in also asks for a code from an app on your phone.', hover: false, value: factors.totp,
      onSave: async (on) => ask(on ? { text: 'Confirm it is you to set up the authenticator.', next: setup }
        : { text: 'Turning the authenticator off signs you out everywhere else.', label: 'Turn off', danger: true, next: async () => { adopt(await request('/auth/totp', 'DELETE')); await turn.reload('The authenticator is off.'); } }) });
    const left = factors.recovery_codes_left;
    if (factors.totp) item(list, 'Recovery codes', 'For signing in without your phone.', [['Make new codes', () => ask({ text: 'New codes replace the old ones and sign you out everywhere else.', label: 'Make new codes',
      next: async () => showCodes(adopt(await request('/auth/recovery-codes', 'POST', {})).recovery_codes) })]], left > 2 ? { tag: left + ' left' } : { warning: left ? `Only ${left} left.` : 'None left.' });
    host.replaceChildren(list, line);
  };
}
