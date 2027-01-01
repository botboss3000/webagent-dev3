// Embedding Options, "Layout & Size": whether a website shows the chat as a floating window or as a
// side panel, and how big each is. The values are part of the agent's `web` look overlay
// (chat-widget.json's widget.layout and widget.window, widget layer), so saving them does not sign
// widget visitors out. Only the chosen layout's rows show. The rows edit a draft that waits for the
// page's save pill.
import {createChoiceRow, createNumberRow, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {getAt, mergePatch, nest} from '../../../components/appearance/appearance-model.js';
import {numberText} from '../../../components/config-controls/number-text.js';
import {createRowDraft} from '../../shared/settings-look/row-draft.js';

/** The page's settings: key → where the value sits under a component's widget layer. A size covers two keys. */
const SETTINGS = {
  layout: ['widget.layout', ['layout']],
  side: ['widget.layout', ['panel', 'side']],
  make_room: ['widget.layout', ['panel', 'make_room']],
  start_open: ['widget.layout', ['panel', 'start_open']],
  resizable: ['widget.window', ['window', 'resizable']],
};
const SIZES = {
  panel_width: ['widget.layout', ['panel', 'width']],
  window_width: ['widget.window', ['window', 'width']],
  window_height: ['widget.window', ['window', 'height']],
};
/** What each size may be in either unit, and the value choosing that unit starts from. */
const share = start => ({min: 10, max: 100, start});
const RANGES = {
  panel_width: {px: {min: 300, max: 2000, start: 400}, '%': share(30)},
  window_width: {px: {min: 300, max: 2000, start: 440}, '%': share(30)},
  window_height: {px: {min: 320, max: 2000, start: 620}, '%': share(70)},
};
const TITLES = {panel_width: 'Panel width', window_width: 'Window width', window_height: 'Window height'};
/** The rows only one layout uses. The others, like `resizable`, always show. */
const ONLY = {panel: ['panel_width', 'side', 'make_room', 'start_open'], floating: ['window_width', 'window_height']};
const unitPath = path => [...path.slice(0, -1), path.at(-1) + '_unit'];

/** The values as the agent's website chat has them now. */
export function layoutValues(effective) {
  const at = ([component, path]) => getAt(effective?.components?.[component]?.widget, path);
  return {...Object.fromEntries(Object.entries(SETTINGS).map(([key, where]) => [key, at(where)])),
    ...Object.fromEntries(Object.entries(SIZES).map(([key, [component, path]]) => [key, {width: at([component, path]), unit: at([component, unitPath(path)]) || 'px'}]))};
}

/** The look patch for what changed between two sets of values; a size always goes with its unit. */
export function layoutPatch(before, after) {
  let patch = {};
  const add = (component, path, value) => { patch = mergePatch(patch, {[component]: {widget: nest(path, value)}}); };
  for (const [key, [component, path]] of Object.entries(SETTINGS)) if (after[key] !== before[key]) add(component, path, after[key]);
  for (const [key, [component, path]] of Object.entries(SIZES)) {
    if (after[key].width === before[key].width && after[key].unit === before[key].unit) continue;
    add(component, path, after[key].width);
    add(component, unitPath(path), after[key].unit);
  }
  return patch;
}

/**
 * The layout rows in `made` (a settings card: {list, say}). Resolves to the part the page's save
 * pill drives ({changes, reset, collect, problems, save}), or null when the look cannot load.
 */
export async function createWidgetLayout(made, request, {agentId, changed}) {
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/web';
  let first;
  try { first = layoutValues((await request(path)).effective); }
  catch (error) { made.say('Layout settings unavailable: ' + error.message, true); return null; }
  const rows = {};
  const draft = createRowDraft(first, () => { fit(); changed(); });
  const {list} = made;
  const add = (create, key, options) => { rows[key] = draft.add(create, list, key, options); };
  const size = (key, hint) => add(createNumberRow, key, {title: TITLES[key], hint, units: ['px', '%'], ranges: RANGES[key]});
  add(createChoiceRow, 'layout', {title: 'Layout', options: [
    {value: 'floating', title: 'Floating window', hint: 'Over the page, opened with the chat button.'},
    {value: 'panel', title: 'Side panel', hint: 'Full height at the edge. Phones still get the floating window.'}]});
  size('panel_width', 'Pixels, or a share of the visitor’s browser window.');
  add(createSelectRow, 'side', {title: 'Panel side', options: [['right', 'Right'], ['left', 'Left']]});
  add(createSelectRow, 'make_room', {title: 'When the panel opens', hint: 'It slides over where the page would get too narrow.',
    options: [['push', 'Push the page over'], ['over', 'Slide over the page']]});
  add(createToggleRow, 'start_open', {title: 'Panel starts open', hint: 'On a first visit, where there is room beside the page.'});
  size('window_width');
  size('window_height');
  add(createToggleRow, 'resizable', {title: 'Visitors can resize', hint: 'Their size is remembered on that website.'});
  // Hides the other layout's rows. They keep their values; a size one of them refused goes back to its
  // last good one, so nothing out of sight holds up Save.
  function fit() {
    const layout = draft.now.layout === 'panel' ? 'panel' : 'floating';
    for (const [name, keys] of Object.entries(ONLY)) for (const key of keys) {
      const {row, control, setValue} = rows[key];
      row.hidden = name !== layout;
      if (!row.hidden || control.getAttribute('aria-invalid') !== 'true') continue;
      setValue(draft.now[key]);
      control.removeAttribute('aria-invalid');
    }
  }
  fit();
  return {
    changes: draft.changes,
    reset: draft.reset,
    collect: draft.collect,
    problems: () => draft.refused().map(key => {
      const {unit} = draft.now[key];
      const {min, max} = RANGES[key][unit];
      return TITLES[key] + ' must be ' + numberText(min) + ' to ' + numberText(max) + (unit === '%' ? '%.' : ' px.');
    }),
    async save() {
      const patch = layoutPatch(draft.saved, draft.now);
      if (!Object.keys(patch).length) return;
      // Only these settings are written, so the look's latest revision is the right one to write on.
      const latest = await request(path);
      draft.take(layoutValues((await request(path, 'PATCH', {patch, expected_revision: latest.revision})).effective));
      fit();
    },
  };
}
