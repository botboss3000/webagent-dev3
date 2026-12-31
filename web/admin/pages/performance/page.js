// Performance Tracker: builder and auditor performance from the build audit records
// (docs/build-audit.md, "Performance Tracker"). Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountPerformance } from './performance-page.js';

export const meta = { title: 'Performance Tracker', wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { css: ['../users/users.css', '../issues/issues.css', './performance.css'] });
  return mountPerformance(mount);
}
