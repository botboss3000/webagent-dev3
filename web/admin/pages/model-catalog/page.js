// Model Catalog, moved from legacy main-panel/Administrator/app/pages/models/ (its old page.js is now
// models-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountAppModels } from './models-page.js';

export const meta = { title: 'Model Catalog', legacyIds: ['tab-app', 'app-models-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountAppModels(mount);
}
