// Saved site sign-ins belong to the signed-in user; cookies and vault values never come back from the API.
import { brand } from '../../../shared-assets/brand/brand.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { blockRow, listRow, GLOBE_ICON } from './rows.js';
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};
const when = seconds => seconds ? new Date(seconds * 1000).toLocaleString() : 'never';
const states = { signed_in: 'Signed in', expired: 'Needs sign-in again', failed: 'Sign-in failed' };

export function buildBrowserSites({ request }) {
  const content = node('div', 'ab-help');
  const row = blockRow({ icon: GLOBE_ICON, name: 'Signed-in sites', desc: 'Sites the browser stays signed in to for you', content });
  const summary = row.querySelector('.list-hint');
  content.append(
    node('p', 'ac-hint', `Sites the browser stays signed in to for you. The ${brand.name} app always signs in by itself (Sign in to ${brand.name} above).`),
    node('p', 'ac-hint', 'To add one, ask the agent in a chat to set up your sign-in for the site. It asks you to save your user name, password and any authenticator secret in the private credential panel, signs in with them, then asks you to approve saving the sign-in.'),
    node('p', 'ac-hint', 'The agent only names vault entries and never sees a password, code or cookie. Each value is typed only into sign-in fields on its own site, and each saved sign-in opens only its own site. Removing a site deletes its saved sign-in; your vault entries stay.'));
  const list = node('div', 'ab-rows');
  const notice = node('p', 'ac-hint', 'Loading signed-in sites…');
  notice.setAttribute('role', 'status');
  content.append(list, notice);
  const load = async () => {
    try {
      const { sites = [] } = await request('/browser/sites');
      list.replaceChildren();
      for (const site of sites) {
        const steps = site.steps ? site.steps + ' sign-in steps' : 'no sign-in steps';
        const remove = node('button', 'btn btn-sm', 'Remove sign-in'); remove.type = 'button';
        remove.onclick = async event => {
          requestTouchVibration(event);
          if (!await confirmDialog({title: 'Remove the saved sign-in for ' + site.origin + '?', text: 'Your vault entries stay.', approveLabel: 'Remove', danger: true})) return;
          remove.disabled = true;
          try { await request('/browser/sites/' + encodeURIComponent(site.id), 'DELETE'); await load(); }
          catch { notice.textContent = 'Could not remove the sign-in. Reload and try again.'; remove.disabled = false; }
        };
        list.append(listRow({ icon: GLOBE_ICON, name: site.origin, control: remove, desc: [
          (states[site.status] || 'Saved') + ' · ' + steps,
          'Saved ' + when(site.saved_at) + ' · last used ' + when(site.last_used),
          site.other_owner && 'Saved through another owner\'s agent; only agents of that owner use it.',
          site.vault?.length && 'Vault entries: ' + site.vault.join(', ')].filter(Boolean).join('\n') }));
      }
      summary.textContent = sites.length ? sites.map(site => site.origin.replace(/^https?:\/\//, '')).join(', ') : 'None yet. Open to see how to add one';
      notice.textContent = sites.length ? '' : 'No saved sign-ins yet.';
    } catch {
      summary.textContent = notice.textContent = 'Signed-in sites are unavailable. Reload to retry.';
    }
  };
  load();
  return row;
}
