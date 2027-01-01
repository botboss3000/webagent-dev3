// Page access, moved from legacy main-panel/Administrator/app/pages/page-access/ (its old page.js is now
// page-access-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountPageAccess } from './page-access-page.js';

export const meta = { title: 'Page Access', legacyIds: ['tab-app', 'app-page-access-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['../users/users.css'] });
  return mountPageAccess(mount);
}
