// Saved site sign-ins belong to the signed-in user; cookies and vault values never come back from the API.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { removeQuestion, siteLines } from '../../shared/saved-sites.js';
import { blockRow, listRow, GLOBE_ICON } from './rows.js';
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};

export function buildBrowserSites({ request }) {
  const content = node('div', 'ab-help');
  const row = blockRow({ icon: GLOBE_ICON, name: 'Signed-in sites', desc: 'Sites the browser stays signed in to for you', content });
  const summary = row.querySelector('.list-hint');
  content.append(
    node('p', 'ac-hint', 'With “Browser page, then server”, sign in to a site in the Browser page or in the chat’s browser and press Save when the app offers it. With “My browser, then server”, do the same in your own browser when its extension offers it. Or ask the agent in a chat to set up your sign-in: you type the password in a private form and approve saving the sign-in.'),
    node('p', 'ac-hint', 'The agent never sees a password, code or cookie, and each sign-in opens only its own site. Removing a site deletes its sign-in, with the password when it was saved in the browser. Vault entries you made yourself stay. It does not sign you out at the website. You get a notification each time a sign-in is saved or replaced.'));
  const list = node('div', 'ab-rows');
  const notice = node('p', 'ac-hint', 'Loading signed-in sites…');
  notice.setAttribute('role', 'status');
  content.append(list, notice);
  const load = async () => {
    try {
      const { sites = [] } = await request('/browser/sites');
      list.replaceChildren();
      for (const site of sites) {
        const remove = node('button', 'btn btn-sm', 'Remove sign-in'); remove.type = 'button';
        remove.onclick = async event => {
          requestTouchVibration(event);
          if (!await confirmDialog(removeQuestion(site))) return;
          remove.disabled = true;
          try { await request('/browser/sites/' + encodeURIComponent(site.id), 'DELETE'); await load(); }
          catch { notice.textContent = 'Could not remove the sign-in. Reload and try again.'; remove.disabled = false; }
        };
        list.append(listRow({ icon: GLOBE_ICON, name: site.origin, control: remove, desc: siteLines(site).join('\n') }));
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
