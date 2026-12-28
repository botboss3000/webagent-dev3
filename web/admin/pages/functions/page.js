// Functions, moved from legacy main-panel/Administrator/app/pages/functions/ (its old page.js is now
// functions-page.js, which the old App page imports directly). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountFunctions } from './functions-page.js';

export const meta = { title: 'Functions', legacyIds: ['tab-app', 'app-functions-page'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url);
  return mountFunctions(mount);
}
