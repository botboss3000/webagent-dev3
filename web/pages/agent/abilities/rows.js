'use strict';
// The one row everything inside an ability is built from: the ability list's own (icon tile, name over
// one line of text, figure, control), for its tools, skills, settings and connections alike. Skills and
// tools are brief setting rows (config-rows.js createBriefRow). The list
// holding them has the class `ab-rows`; its look is in web/pages/shared/abilities/ability-table.css.
import { buildConfigRow, buildStateFlag, coreState } from './ability-row-controls/ability-row-controls.js';
import { createBriefRow } from '../../../components/config-rows/config-rows.js';
import { unfold } from '../../../components/motion/motion.js';
import { createRichTextEditor } from '../../../components/rich-text-editor/rich-text-editor.js';
// Inline (lucide sticky-note and wrench): ability pages are built after the page's one icon pass.
const svg = paths => '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' + paths + '</svg>';
export const NOTE_ICON = svg('<path d="M16 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V8Z"/><path d="M15 3v4a2 2 0 0 0 2 2h4"/>');
export const WRENCH_ICON = svg('<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"/>');

export const SETTING_ICON = svg('<path d="M21 4h-7"/><path d="M10 4H3"/><path d="M21 12h-9"/><path d="M8 12H3"/><path d="M21 20h-5"/><path d="M12 20H3"/><path d="M14 2v4"/><path d="M8 10v4"/><path d="M16 18v4"/>');
export const KEY_ICON = svg('<path d="m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4"/><path d="m21 2-9.6 9.6"/><circle cx="7.5" cy="15.5" r="5.5"/>');
export const GLOBE_ICON = svg('<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>');
export const PLUG_ICON = svg('<path d="M12 22v-5"/><path d="M9 8V2"/><path d="M15 8V2"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/>');
export const BRANCH_ICON = svg('<path d="M6 3v12"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>');
export const INFO_ICON = svg('<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>');
export const CHAT_ICON = svg('<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>');

/** The row's icon, in the ability list's own tile (web/components/subpage-list). */
export function addTile(row, icon) {
  const tile = document.createElement('span');
  tile.className = 'list-tile spl-tile ab-row-icon';
  tile.setAttribute('aria-hidden', 'true');
  if (icon instanceof Node) tile.append(icon); else tile.innerHTML = icon;
  row.prepend(tile);
  return row;
}

/** A row with an icon, a name, one line of text and, at the right, `control`. */
export function listRow({ icon, name, desc = '', control = null }) {
  return addTile(buildConfigRow({ name, desc, control }), icon);
}

/** A row that opens to `content`, which is kept while the row is closed. */
export function blockRow({ icon, name, desc, content }) {
  const row = buildConfigRow({ name, desc });
  makeRowExpandable(row, { icon, load: () => [content] });
  return row;
}

/** Gives setting rows (web/components/config-rows) the icon; their hint shows in full by itself. */
export function dressSettings(rows, icon = SETTING_ICON) {
  for (const row of rows) if (!row.querySelector(':scope > .ab-row-icon')) addTile(row, icon);
}

// Every row opens the same way: a press anywhere but its control shows the whole of its
// text and, with `load`, a band under it holding what that returns (the skill text, then a
// tool's parameters). One row per list is open at a time.
export function makeRowExpandable(row, { icon, load = null }) {
  if (icon) addTile(row, icon);
  row.classList.add('ab-expandable');
  row.tabIndex = 0;
  row.setAttribute('aria-expanded', 'false');
  let band = null, open = false;
  row._closeRow = () => {
    const closing = band;
    band = null;
    open = false;
    row.classList.remove('list-row-open');
    row.setAttribute('aria-expanded', 'false');
    if (!closing) return;
    closing.hidden = true;
    void unfold(closing, false).then(() => closing.remove());
  };
  const toggle = () => {
    if (open) { row._closeRow(); return; }
    for (const other of row.parentElement?.querySelectorAll(':scope > .ab-expandable.list-row-open') || []) other._closeRow?.();
    open = true;
    row.classList.add('list-row-open');
    row.setAttribute('aria-expanded', 'true');
    if (!load) return;
    const mine = band = document.createElement('div');
    band.className = 'ab-row-band';
    band.textContent = 'Loading…';
    row.after(band);
    void unfold(band, true);
    Promise.resolve().then(load).then(sections => {
      if (band === mine) mine.replaceChildren(...sections);
    }, error => {
      if (band === mine) mine.textContent = (error && error.message) || 'Could not load the details. Close and reopen to retry.';
    });
  };
  row.addEventListener('click', event => {
    const slot = event.target.closest('.list-control, .cfr-field');
    // Beside a brief row's field, on its own line on a phone, is the row too.
    if (event.target.closest('button, a, input, select') || (slot && !(slot === event.target && row.classList.contains('cfr-brief')))) return;
    event.stopPropagation();
    toggle();
  });
  row.addEventListener('keydown', event => {
    if (event.target !== row || (event.key !== 'Enter' && event.key !== ' ')) return;
    event.preventDefault();
    toggle();
  });
}

// One labelled section of an open row's band.
export function rowSection(label, content) {
  const section = document.createElement('div');
  section.className = 'ab-row-section';
  const head = document.createElement('div');
  head.className = 'ab-row-label';
  head.textContent = label;
  section.append(head, content);
  return section;
}

// Skill and prompt text is read here and edited on the administrator Ability Configuration page: the shared editor, read-only.
export function readOnlyText(label, value, maxHeight = 280) {
  return createRichTextEditor({ value, label, readOnly: true, minHeight: 40, maxHeight }).element;
}

// A tool's definition exactly as the model receives it, as formatted JSON.
export function rawDefinition(definition) {
  const block = document.createElement('pre');
  block.className = 'ab-raw-definition';
  block.textContent = JSON.stringify(definition, null, 2);
  return block;
}

// A tool's parameters from its JSON schema: one line per property with its type,
// whether it is required and what it is for.
export function parameterList(parameters) {
  const properties = Object.entries((parameters && parameters.properties) || {});
  if (!properties.length) {
    const none = document.createElement('div');
    none.className = 'ab-row-empty';
    none.textContent = 'No parameters.';
    return none;
  }
  const required = new Set((parameters && parameters.required) || []);
  // A null choice is named, so an optional list does not end in a bare comma.
  const typeOf = spec => Array.isArray(spec.enum) ? 'one of ' + spec.enum.map(String).join(', ')
    : spec.type === 'array' && spec.items?.type ? spec.items.type + ' list'
    : [].concat(spec.type || 'any').join(' or ');
  const list = document.createElement('dl');
  list.className = 'ab-param-list';
  for (const [name, spec = {}] of properties) {
    const term = document.createElement('dt');
    const code = document.createElement('code');
    code.textContent = name;
    const type = document.createElement('span');
    type.className = 'ab-param-type';
    type.textContent = typeOf(spec) + (required.has(name) ? ' · required' : '');
    term.append(code, type);
    const detail = document.createElement('dd');
    detail.textContent = spec.description || '';
    list.append(term, detail);
  }
  return list;
}

export function buildSkillRow(skill, { canEdit, menu, loadContent }) {
const skillMode = skill.mode || 'on_request';
let skillCtrl;
if (skillMode === 'core') {
 // A core skill (skill.json) is always loaded: nothing to choose.
 skillCtrl = coreState('Core skill — always loaded, cannot be changed.');
} else {
// A flag naming the availability: grey Off, orange On request, green Loaded. It opens the
// availability menu, which repaints it through _showMode once a choice is saved.
const flags = { off: ['Off', 'off'], on_request: ['On request', 'request'], loaded: ['Loaded', 'loaded'] };
skillCtrl = buildStateFlag({ canEdit });
skillCtrl._showMode = mode => {
 skillCtrl._show(...(flags[mode] || flags.on_request));
 skillCtrl.setAttribute('aria-label', `Skill availability: ${(flags[mode] || flags.on_request)[0]}. Choose availability.`);
};
skillCtrl._showMode(skillMode);
menu._floatingMenuOwner = skillCtrl;
skillCtrl.addEventListener('click', event => {
 event.stopPropagation();
 menu.click();
});
}
    const { row: skillRow, hint } = createBriefRow(null, {
      title: skill.skill_id === 'core' ? 'Skill' : (skill.title || skill.skill_id),
      hint: skill.when_to_use || 'How-to for this ability',
      field: skillCtrl,
      className: 'ability-skill-row',
    });
    if (skill.when_to_use) hint.title = skill.when_to_use;
    makeRowExpandable(skillRow, { icon: NOTE_ICON, load: async () => {
      const d = await loadContent();
      return [rowSection('Skill', readOnlyText('Skill text', (d && d.content) || 'No skill text.'))];
    } });
return skillRow;
}
