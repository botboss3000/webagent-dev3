// The administrators' Messages page (docs/app-messages.md).
import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountMessages } from './messages-page.js';

export const meta = { title: 'Messages', legacyIds: ['admin-messages'] };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['messages.css', '../../../pages/notifications/conversation.css'] });
  return mountMessages(mount);
}
