// Actions, moved from legacy main-panel/Administrator/app/pages/actions/ (its old page.js is now
// actions-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountAppActions } from './actions-page.js';

export const meta = { title: 'Actions', legacyIds: ['tab-app', 'app-actions-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountAppActions(mount);
}
