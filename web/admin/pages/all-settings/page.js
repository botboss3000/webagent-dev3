// All settings: every described app setting, one row each, with a search box. The old App
// page mounts the same shared settings page as its "all-settings" panel. Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountSettingsPage } from '../../../ui-components/shared/config-rows/settings-page.js';

const SHARED = '../../../ui-components/shared/';

export const meta = { title: 'All settings', legacyIds: ['tab-app', 'app-all-settings-page'] };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    css: [`${SHARED}controls/controls.css`, `${SHARED}subpage-list/subpage-list.css`, `${SHARED}config-rows/config-rows.css`],
  });
  return mountSettingsPage(mount, { page: 'app' });
}
