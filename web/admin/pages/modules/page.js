// Modules, moved from legacy main-panel/Administrator/app/pages/modules/ (its old page.js is now
// modules-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountModules } from './modules-page.js';

export const meta = { title: 'Modules', legacyIds: ['tab-app', 'app-modules-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountModules(mount);
}
