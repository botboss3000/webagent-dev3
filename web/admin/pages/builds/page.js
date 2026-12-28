// Builds, moved from legacy main-panel/Administrator/builds/ (with app/builds.js and the scheduler
// panel); that folder now holds a stub that re-exports this start. Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { start as startBuilds } from './builds-page.js';

export const meta = { title: 'Builds', legacyIds: ['tab-builds'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['builds.css'] });
  return startBuilds(mount);
}
