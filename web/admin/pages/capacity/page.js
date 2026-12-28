// Capacity, moved from legacy main-panel/Administrator/app/pages/capacity/ (its old page.js is now
// capacity-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountCapacity } from './capacity-page.js';

export const meta = { title: 'Capacity', legacyIds: ['tab-app', 'app-capacity-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountCapacity(mount);
}
