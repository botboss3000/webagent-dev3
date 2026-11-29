// Host Admin, moved from legacy main-panel/Administrator/host-admin/ (that folder now holds a stub
// that re-exports this start). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { start as startHostAdmin } from './host-admin-page.js';

export const meta = { title: 'Host Admin', legacyIds: ['tab-host-admin'] };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['host-admin.css'] });
  return startHostAdmin(mount);
}
