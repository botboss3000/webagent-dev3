// Users, moved from legacy main-panel/Administrator/app/pages/users/ (its old page.js is now
// users-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountUsers } from './users-page.js';

export const meta = { title: 'Users', legacyIds: ['tab-app', 'app-users-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['users.css'] });
  return mountUsers(mount);
}
