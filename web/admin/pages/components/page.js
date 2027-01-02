// Components: every shared component, shown live. samples.js draws the cards, component-usage.js finds
// where each is used, and the tests open this same page (__fixtures__/page-fixture.mjs). A subpage list keeps the
// inventory short: building blocks, full features, behaviours, then the chat's own parts, notifications, the
// sign-in screens and the page that connects an outside agent. Which block to use when: docs/ui-components.md.
// Gated by web/admin/.

import { mountPageAssets } from '../../../shell/page-assets.js';
import { createSubpage, createSubpageList } from '../../../components/subpage-list/subpage-list.js';
import { createPageSearch } from '../../../components/page-search/page-search.js';
import { components, chatComponents } from '../../../components/components.js';
import { mountComponentCards, mountChatControlCards, mountChatPanelCards, mountConnectCard, mountNotificationCards, mountSignInCards } from './samples.js';
import { surfaceStylesCard } from './surface-styles.js';

export const meta = { title: 'Components', note: 'Live specimens of every component in the inventory', wide: true };

const inGroup = (group) => components.filter((component) => component.group === group).length;

// One row per kind of feature; its subpage holds that category's cards from the gallery.
const CATEGORIES = [
  {
    id: 'blocks',
    title: 'Building blocks',
    hint: inGroup('block') + ' parts every page is built from; those being merged are listed last',
    icon: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/>',
  },
  {
    id: 'features',
    title: 'Full features',
    hint: inGroup('feature') + ' finished pieces that do one job, such as sign-in',
    icon: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M8 14h8"/>',
  },
  {
    id: 'behaviours',
    title: 'Behaviours',
    hint: inGroup('behaviour') + ' things that work without being seen, such as press effects',
    icon: '<path d="M13 3L5 14h6l-1 7 8-11h-6l1-7z"/>',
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
  {
    id: 'notifications',
    title: 'Notifications',
    hint: 'Each kind as a pop-up in the app and on a phone or computer',
    icon: '<path d="M6 16V11a6 6 0 0 1 12 0v5l2 2H4z"/><path d="M10 21h4"/>',
  },
  {
    id: 'sign-in',
    title: 'Sign-in & restricted access',
    hint: 'Every screen that asks a person to sign in or keeps them out',
    icon: '<rect x="4" y="10" width="16" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3M12 14v3"/>',
  },
  {
    id: 'outside-agents',
    title: 'Connecting outside agents',
    hint: 'The page where a person lets an assistant such as Claude use an agent',
    icon: '<rect x="2" y="8" width="7" height="8" rx="2"/><rect x="15" y="8" width="7" height="8" rx="2"/><path d="M9 12h6"/>',
  },
];

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    // The shell already links the primitive stylesheets; these are the samples' and the list's own.
    css: [
      '../../../components/popover/popover.css',
      '../../../components/session-menu/session-menu.css',
      '../../../components/subpage-list/subpage-list.css',
      '../../../components/page-search/page-search.css',
      './samples.css',
    ],
  });
  const page = document.createElement('div');
  page.className = 'gallery-page';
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
  const category = (id) => CATEGORIES.find((entry) => entry.id === id);
  for (const [id, group] of [['blocks', 'block'], ['features', 'feature'], ['behaviours', 'behaviour']]) {
    pageFor(category(id), (grid) => mountComponentCards(grid, group));
  }
  // The surface styles card comes first: it explains the styles every chat part below can name.
  pageFor(category('chat-controls'), mountChatControlCards).prepend(surfaceStylesCard());
  await mountChatPanelCards(pageFor(category('chat-panels'), () => {}));
  await mountNotificationCards(pageFor(category('notifications'), () => {}));
  await mountSignInCards(pageFor(category('sign-in'), () => {}));
  await mountConnectCard(pageFor(category('outside-agents'), () => {}));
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
  // Attached only once every card is in place, so the panel never shows half the cards.
  mount.append(page);
}
