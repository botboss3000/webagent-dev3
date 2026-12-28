// Dashboard, moved from legacy main-panel/Administrator/app/pages/dashboard/ (its old page.js is now
// dashboard-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountDashboard } from './dashboard-page.js';

export const meta = { title: 'Dashboard', legacyIds: ['tab-app', 'app-dashboard-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountDashboard(mount);
}
