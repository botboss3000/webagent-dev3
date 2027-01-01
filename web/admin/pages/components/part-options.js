// The settings of one chat part, under its sample on the Components page. They are the Chat designer's own
// list (web/pages/agent/chat-designer/designer-model.js) with its own inputs (setting-input.js), so a
// setting added there appears here by itself. Changes are kept on this page only: nothing is saved.

import { createConfigList, createControlRow } from '../../../components/config-rows/config-rows.js';
import { createButton } from '../../../components/button/button.js';
import { loadSharedStyles } from '../../../components/appearance/appearance.js';
import { getAt, layOver, setAt } from '../../../components/appearance/appearance-model.js';
import { loadChatConfig } from '../../../components/chat-config/chat-config.js';
import { partOptions } from '../../../pages/agent/chat-designer/designer-model.js';
import { DESIGNER_ONLY, settingInput } from '../../../pages/agent/chat-designer/setting-input.js';
import { linkCss, node, paragraph } from './sample-tools.js';

/** The chat's settings files and the parts each one holds, as the server splits them. */
const FILES = {
  'chat-header.json': { header: null },
  'chat-footer.json': { controls: ['controls'], chips: ['chips'], composer: null },
  'chat-messages.json': { 'bubble.user': ['user'], 'bubble.agent': ['agent'] },
  'chat-widget.json': { 'widget.launcher': ['launcher'] },
};
// Steps of a setting's path that its card already says.
const IMPLIED = new Set(['surface', 'controls', 'user', 'agent', 'launcher', 'input']);
const NOT_SETTINGS = new Set(['version', 'components', 'rows_keep', 'styles']);

/** The app's own chat settings, before any agent's: { file name: document }. */
export async function appChatDocs() {
  const names = Object.keys(FILES);
  const docs = await Promise.all(names.map((name) => loadChatConfig(name, { profile: 'desktop' })));
  return Object.fromEntries(names.map((name, index) => [name, docs[index]]));
}

/* Each part's settings in one file: the keys it owns, or (null) every key no other part owns. */
function treesOf(name, doc) {
  const owners = FILES[name];
  const taken = new Set(Object.values(owners).flatMap((keys) => keys || []));
  return Object.entries(owners).map(([component, keys]) => [component, Object.fromEntries(Object.entries(doc)
    .filter(([key]) => (keys ? keys.includes(key) : !taken.has(key) && !key.startsWith('_') && !NOT_SETTINGS.has(key))))]);
}

/** The documents with the draft's changes laid over them. */
export function changedDocs(docs, draft) {
  return Object.fromEntries(Object.entries(docs).map(([name, doc]) => [name,
    Object.keys(FILES[name]).reduce((changed, component) => layOver(changed, draft[component]?.common), doc)]));
}

/** The groups of settings a part has, without those only an agent's own Chat designer page can edit. */
export function settingGroups(docs, part, sub = '') {
  const components = Object.fromEntries(Object.entries(docs).flatMap(([name, doc]) => treesOf(name, doc))
    .map(([component, tree]) => [component, { common: tree }]));
  return partOptions(part, { components }, sub)
    .map((group) => ({ ...group, options: group.options.filter((option) => !DESIGNER_ONLY.has(option.spec.kind) && components[option.component]) }))
    .filter((group) => group.options.length);
}

/**
 * The closed "Options" list of one part. `draft` holds the changes ({part: {common: …}}) and `onChange()`
 * runs after each; `title` tells two lists of one card apart. The list is built when it is first opened. Returns the element, or null without settings.
 */
export function partOptionsList({ docs, part, sub = '', title = '', draft, onChange }) {
  const groups = settingGroups(docs, part, sub);
  if (!groups.length) return null;
  const list = node('details', 'g-part-options');
  list.dataset.part = part;
  const count = groups.reduce((sum, group) => sum + group.options.length, 0);
  list.append(node('summary', '', `${title ? `${title}: options` : 'Options'} (${count})`));
  list.addEventListener('toggle', async () => {
    if (!list.open || list.dataset.built) return;
    list.dataset.built = 'yes';
    linkCss(new URL('../../../pages/agent/chat-designer/designer.css', import.meta.url).href);
    const styles = Object.keys(await loadSharedStyles());
    const draw = () => {
      const body = node('div', 'g-part-options-body');
      body.append(paragraph('card-note', 'Changes show in the sample above and are not saved. Agents get these settings on their Chat Designer page.'));
      for (const group of groups) body.append(...groupRows(group));
      body.append(createButton({ label: 'Reset options', size: 'sm', onPress: () => {
        for (const key of Object.keys(draft)) delete draft[key];
        onChange();
        draw();
      } }).element);
      list.querySelector('.g-part-options-body')?.remove();
      list.append(body);
    };
    const row = (host, option) => {
      const { slot, row: line } = createControlRow(host, { title: option.title, hint: option.path.slice(0, -1).filter((key) => key !== sub && !IMPLIED.has(key)).join(' › ').replaceAll('_', ' ') });
      line.dataset.setting = option.id;
      slot.classList.add('cd-control');
      const path = [option.component, 'common', ...option.path];
      const fill = () => {
        const own = getAt(draft, path);
        const [base] = Object.keys(FILES).filter((name) => option.component in FILES[name]);
        const set = (value) => { setAt(draft, path, value); onChange(); };
        slot.replaceChildren(...settingInput({ option, value: own ?? getAt(docs[base], option.path), name: option.title, styles,
          live: set, commit: (value) => { set(value); fill(); } }));
      };
      fill();
    };
    // A surface has two dozen settings of its own, so they open separately.
    const groupRows = (group) => {
      const surface = group.options.filter((option) => option.path.includes('surface'));
      const others = group.options.filter((option) => !option.path.includes('surface'));
      const parts = [];
      if (others.length) {
        const holder = node('div');
        holder.append(node('p', 'g-part-options-title', group.title));
        const rows = createConfigList(holder, { label: group.title });
        for (const option of others) row(rows, option);
        parts.push(holder);
      }
      if (surface.length) {
        const more = node('details', 'g-part-surface');
        more.append(node('summary', '', `${group.title}: background, border and shadow (${surface.length})`));
        more.addEventListener('toggle', () => {
          if (more.querySelector('.cfr-list')) return;
          const rows = createConfigList(more, { label: group.title + ' surface' });
          for (const option of surface) row(rows, option);
        });
        parts.push(more);
      }
      return parts;
    };
    draw();
  });
  return list;
}
