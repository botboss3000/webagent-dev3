// User policies, moved from legacy main-panel/Administrator/app/pages/user-policies/ (its old page.js is now
// user-policies-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountPolicies } from './user-policies-page.js';

export const meta = { title: 'User policies', legacyIds: ['tab-app', 'app-user-policies-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['../users/users.css'] });
  return mountPolicies(mount);
}
