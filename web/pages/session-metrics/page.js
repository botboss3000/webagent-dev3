// Session metrics, moved from legacy main-panel/session-metrics/ (that folder now holds a stub that
// re-exports this start). Public on purpose: it is the agent browsers' landing page.

import { mountPageAssets } from '../../shell/page-assets.js';
import { start as startMetrics } from './session-metrics.js';

export const meta = { title: 'Session metrics', wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { html: 'session-metrics.html', css: ['session-metrics.css'] });
  return startMetrics(mount);
}
