// Manage account, moved from legacy main-panel/account/ and the account code in legacy shell/app.js
// (that folder now holds a stub that re-exports this start). Everyone signed in sees it.

import { mountPageAssets } from '../../shell/page-assets.js';
import { mountAccount } from './account-page.js';

export const meta = { title: 'Manage account', legacyIds: ['tab-account'], scrollFade: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    html: 'account.html',
    css: ['account.css', '../../components/plan-panel/plan-panel.css'],
  });
  const account = mountAccount(mount);
  // The old shell refreshes the page each time it is shown again.
  mount.refreshAccount = account.refresh;
  await account.refresh();
}
