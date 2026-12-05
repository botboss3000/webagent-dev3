// Ability configuration: administrators edit the app's own ability source files (groups,
// manifests, skills and tool definitions) as drafts, then Save them as one release from the shared
// save shelf. Gated by web/admin/.

import { api } from '../../../shell/api.js';
import { mountPageAssets } from '../../../shell/page-assets.js';
import { createSubpageLinks, createSubpageList, createSubpage } from '../../../components/subpage-list/subpage-list.js';
import { buildAbilityDefaultsPanels, buildAppDefaultsShelf, buildGroupDefaultsPanel, buildToolDefaultsPanel, createAppDefaults } from './app-defaults.js';

export const meta = { title: 'Ability configuration' };

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  element.className = className;
  element.textContent = text;
  return element;
};
const groupHint = group => {
  const names = group.items.map(item => item.name);
  const more = names.length > 3 ? ' +' + (names.length - 3) + ' more' : '';
  return names.length + (names.length === 1 ? ' ability · ' : ' abilities · ') + names.slice(0, 3).join(', ') + more;
};

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url,
    { css: ['page.css', '../../../pages/agent/abilities/ability-table.css', '../../../components/save-shelf/save-shelf.css'] });
  return renderAbilityConfiguration(mount);
}

// Lists every ability group, then a group's card and abilities, then one ability's files to edit.
async function renderAbilityConfiguration(host) {
  // The default agent's configuration catalog lists every installed ability whatever its
  // visibility; the files edited here are the same for every agent.
  const [data, drafts] = await Promise.all([api('/agents/shared_default/abilities'), api('/admin/app-defaults/drafts')]);
  const app = createAppDefaults(api, drafts);
  const page = node('div', 'conn-tab-content v3-abilities-page ability-configuration-page');
  const status = node('p', 'v3-ability-status');
  status.setAttribute('role', 'status');
  app.state.error = message => { status.textContent = 'Draft not saved: ' + message; };
  const reload = node('button', 'ac-btn ac-btn-sm', 'Reload abilities');
  reload.type = 'button';
  reload.onclick = () => renderAbilityConfiguration(host).catch(error => { status.textContent = error.message; });
  const head = node('div', 'ability-configuration-head');
  head.append(node('p', 'ac-hint', 'Edit the app\'s default tool and ability files. Edits are drafts until you Save; Save checks them and applies them at once.'));
  const search = node('input', 'ac-input v3-ability-search');
  search.type = 'search';
  search.placeholder = 'Search abilities and tools';
  search.setAttribute('aria-label', 'Search abilities');
  page.append(head, search);

  const groups = new Map();
  for (const ability of data.abilities || []) {
    const key = ability.group || 'Other';
    if (!groups.has(key)) groups.set(key, { name: ability.group_name || key, items: [] });
    const group = groups.get(key);
    group.icon ||= ability.group_icon;
    group.color ||= ability.group_color;
    group.svg ||= ability.group_icon_svg;
    group.items.push(ability);
  }
  const register = createSubpageList(page, { label: 'Ability groups', categories: [...groups].map(([groupId, group]) => ({
    id: 'g-' + groupId, title: group.name, hint: groupHint(group),
    lucide: group.icon || 'shield', color: group.color || '', svg: group.svg || '',
  })) });
  for (const [groupId, group] of groups) {
    const section = createSubpage(register.stage, { id: 'g-' + groupId, title: group.name });
    // The group's page shows its own card above its abilities; an ability's page is pushed on top.
    const holder = node('div', 'ab-holder');
    section.body.append(holder);
    holder.append(buildGroupDefaultsPanel(app, groupId, group.name));
    let open = false;
    const openAbility = ability => {
      if (open) register.pop();
      const body = node('div', 'ab-page');
      const config = node('div', 'ab-config');
      config.append(node('p', 'ac-hint', 'Edits are drafts of this ability\'s source files until you Save.'),
        ...buildAbilityDefaultsPanels(app, ability),
        ...(ability.tools || []).map(tool => buildToolDefaultsPanel(app, ability, tool)));
      body.append(config);
      open = register.push({ title: ability.name, body, claim: true, anyWidth: true, onPop: () => {
        open = false;
        holder.querySelector('.spl-row[data-register-link="' + ability.id + '"]')?.focus({ preventScroll: true });
      } });
    };
    createSubpageLinks(holder, { label: group.name + ' abilities', items: group.items.map(ability => ({
      id: ability.id, title: ability.name, hint: ability.description || '', icon: ability.icon || 'box',
      svg: ability.icon_svg || '', onSelect: () => openAbility(ability),
    })) });
    for (const ability of group.items) {
      const row = holder.querySelector('.spl-row[data-register-link="' + ability.id + '"]');
      if (row) row.dataset.abilityId = ability.id;
    }
  }
  // One search hides ability rows and the group rows with no matching ability.
  const matches = (ability, text) => [ability.name, ability.description, ...(ability.tools || []).map(tool => tool.name)]
    .some(value => String(value || '').toLowerCase().includes(text));
  search.addEventListener('input', () => {
    const text = search.value.trim().toLowerCase();
    for (const row of page.querySelectorAll('.spl-row[data-register-link]')) {
      const ability = (data.abilities || []).find(item => item.id === row.dataset.abilityId);
      (row.closest('.spl-item') || row).hidden = !!text && !!ability && !matches(ability, text);
    }
    for (const row of page.querySelectorAll('.spl-row[data-register-for]')) {
      const group = groups.get(row.dataset.registerFor.slice(2));
      (row.closest('.spl-item') || row).hidden = !!text && !group?.items.some(ability => matches(ability, text));
    }
  });
  page.append(status);
  // The shelf goes last so it can stick to the bottom of the page's column.
  head.append(buildAppDefaultsShelf(app, page, { onStatus: message => { status.textContent = message; } }), reload);
  host.replaceChildren(page);
  window.lucide?.createIcons({ nodes: [...page.querySelectorAll('[data-lucide]:not(.lucide)')] });
  register.present();
}
