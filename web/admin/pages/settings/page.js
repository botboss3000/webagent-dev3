// App settings, moved from legacy main-panel/Administrator/app/pages/settings/ (its old page.js is now
// settings-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountAppSettings } from './settings-page.js';

export const meta = { title: 'App Settings', legacyIds: ['tab-app', 'app-settings-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountAppSettings(mount);
}
