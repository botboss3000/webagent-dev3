// Wiki, moved from legacy main-panel/wiki/ (that folder now holds a stub that re-exports this
// start). Everyone sees it, not just administrators.

import { mountPageAssets } from '../../shell/page-assets.js';
import { start as startWiki } from './wiki-page.js';

export const meta = { title: 'Wiki', wide: true };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, { html: 'wiki.html', css: ['wiki.css', '../../shared-assets/shared/css/markdown.css'] });
  return startWiki(mount);
}
