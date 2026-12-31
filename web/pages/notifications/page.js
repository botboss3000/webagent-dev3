// Notifications, moved from legacy main-panel/notifications/ (that folder now holds a stub that
// re-exports this start). The administrator alerts section loads from web/admin/notifications/.

import { mountPageAssets } from '../../shell/page-assets.js';
import { start as startNotifications } from './notifications-page.js';

export const meta = { title: 'Notifications', legacyIds: ['tab-notifications'], wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['notifications.css', 'conversation.css'] });
  return startNotifications(mount);
}
