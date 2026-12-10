// Components: the component gallery inside the app's main panel, so the sidebar opens it like
// every other section instead of leaving the app. The cards themselves come from
// gallery/gallery.js, which the standalone gallery page draws too. A subpage list keeps the
// inventory short: web components, chat controls and elements, and chat action panels.
// Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { createSubpage, createSubpageList } from '../../../components/subpage-list/subpage-list.js';
import { createPageSearch } from '../../../components/page-search/page-search.js';
import { components, chatComponents } from '../../../components/components.js';
import { mountComponentCards, mountChatControlCards, mountChatPanelCards } from '../../gallery/gallery.js';
import { surfaceStylesCard } from '../../gallery/surface-styles.js';

export const meta = { title: 'Components', note: 'Live specimens of every component in the inventory' };

// One row per kind of feature; its subpage holds that category's cards from the gallery.
const CATEGORIES = [
  {
    id: 'web-components',
    title: 'Web components',
    hint: components.length + ' frame primitives and page parts',
    icon: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
  },
  {
    id: 'chat-controls',
    title: 'Chat controls and elements',
    hint: chatComponents.length + ' composer, header and message parts',
    icon: '<path d="M4 5h16v11H9l-5 4V5z"/>',
  },
  {
    id: 'chat-panels',
    title: 'Chat action panels',
    hint: 'Approval, credential, presented and activity panels',
    icon: '<path d="M12 3l9 5-9 5-9-5 9-5z"/><path d="M3 13l9 5 9-5"/>',
  },
];

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    // The shell already links the primitive stylesheets; these are the gallery's and the list's own.
    css: [
      '../../../components/popover/popover.css',
      '../../../components/session-menu/session-menu.css',
      '../../../components/subpage-list/subpage-list.css',
      '../../../components/page-search/page-search.css',
      '../../gallery/gallery.css',
    ],
  });
  const page = document.createElement('div');
  page.className = 'gallery-page gallery-page-panel';
  const search = createPageSearch({ label: 'Search components', placeholder: 'Search components, controls and panels', root: page });
  page.append(search.element);
  const register = createSubpageList(page, { label: 'Component categories', categories: CATEGORIES });
  const grids = [];
  const pageFor = (category, draw) => {
    const section = createSubpage(register.stage, { id: category.id, title: category.title });
    const grid = document.createElement('div');
    grid.className = 'gallery-grid';
    section.body.append(grid);
    draw(grid);
    grids.push([category.id, grid]);
    return grid;
  };
  pageFor(CATEGORIES[0], mountComponentCards);
  // The surface styles card comes first: it explains the styles every chat part below can name.
  pageFor(CATEGORIES[1], mountChatControlCards).prepend(surfaceStylesCard());
  await mountChatPanelCards(pageFor(CATEGORIES[2], () => {}));
  register.present();
  // A category row is the group; the cards inside it are what a search shows as results.
  for (const row of page.querySelectorAll('.spl-row[data-register-for]')) {
    row.dataset.searchGroup = row.dataset.registerFor;
    row.dataset.search = row.querySelector('.spl-title')?.textContent || '';
  }
  for (const [categoryId, grid] of grids) {
    for (const card of grid.querySelectorAll('.gallery-card, .gallery-panel')) {
      card.dataset.searchItem = '';
      card.dataset.searchIn = categoryId;
    }
  }
  // The matching cards replace the category list while a query is present.
  search.setList(register.shell);
  // Attached only once every card is in place, so the panel never shows a half-drawn gallery.
  mount.append(page);
}
