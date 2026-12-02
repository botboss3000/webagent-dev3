// Components: the component gallery inside the app's main panel, so the sidebar opens it like
// every other section instead of leaving the app. The cards themselves come from
// gallery/gallery.js, which the standalone gallery page draws too. Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { mountGallery } from '../../gallery/gallery.js';

export const meta = { title: 'Components', note: 'Live specimens of every component in the inventory' };

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    // The shell already links the primitive stylesheets; these three are the gallery's own.
    css: [
      '../../../components/popover/popover.css',
      '../../../components/session-menu/session-menu.css',
      '../../gallery/gallery.css',
    ],
  });
  const page = document.createElement('div');
  page.className = 'gallery-page gallery-page-panel';
  const grid = document.createElement('div');
  grid.className = 'gallery-grid';
  page.append(grid);
  mount.append(page);
  mountGallery(grid);
}
