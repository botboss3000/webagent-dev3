// Signed-in Sites (Manage account): the websites the server browser can sign in to for this person, in
// which browser each was saved, and Remove. Everybody finds them here; an agent's Browser Control
// lists the same ones for those who manage it.
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { help, item, rows, say, status } from '../shared/account-parts.js';
import { removeQuestion, siteLines } from '../shared/saved-sites.js';

export async function mountSavedSites(host, request) {
  let disposed = false;
  const line = status();
  async function load(said = '') {
    const { sites = [] } = await request('/browser/sites');
    if (disposed) return;
    const list = rows('Signed-in sites');
    for (const site of sites) {
      const made = item(list, site.origin.replace(/^https:\/\//, ''), siteLines(site).join('\n'), [['Remove', async () => {
        if (!await confirmDialog(removeQuestion(site))) return;
        await request('/browser/sites/' + encodeURIComponent(site.id), 'DELETE');
        await load('The sign-in for ' + site.origin + ' is removed.');
      }]]);
      made.row.querySelector('.list-hint').classList.add('account-lines');
    }
    host.replaceChildren(help('Your agents can sign in to these websites for you, without seeing the password. You get a notification each time a sign-in is saved or replaced.'),
      sites.length ? list : help('None are saved.'), line);
    say(line, said);
  }
  await load();
  return () => { disposed = true; };
}
