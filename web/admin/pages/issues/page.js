// Issues: the shared issue tracker (docs/issue-reporting.md). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountIssues } from './issues-page.js';

export const meta = { title: 'Issues', wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['../users/users.css', './issues.css'] });
  return mountIssues(mount);
}
