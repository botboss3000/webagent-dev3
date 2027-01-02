'use strict';

// Which control sits where, for the Chat Designer's Content mode (no DOM). A place is one list in
// the agent's `web` overlay (a header or message-box cell, the Chat options rows, the buttons under
// a message and their More menu, a session row's menu and swipe); the launcher's four corners hold
// one control each. A control has one place in its group, or is in the warehouse. Who has a control
// is the `controls` document's lowest level (docs/web-chat-config.md, Controls per member level).

import {draftEffective, getAt, layOver, setAt} from '../../../components/appearance/appearance-model.js';
import {HEADER_KEPT, PROFILES, STAGES, cellPath, layoutCells, layoutLayer, keepOwn, writeLayout} from './designer-model.js';

const STAGE_IDS = STAGES.map(([id]) => id);
const CORNERS = [['top_left', 'Top left'], ['top_right', 'Top right'], ['bottom_left', 'Bottom left'], ['bottom_right', 'Bottom right']];
const CORNER_ICONS = {sessions: 'list', new_session: 'plus', element_pickup: 'crosshair', open_all: 'maximize-2', close_all: 'x'};
/** What a corner button says on hover and to a screen reader. */
const CORNER_TIPS = {sessions: 'Show sessions', new_session: 'New session', element_pickup: 'Point at an element', open_all: 'Open all', close_all: 'Close all'};
const LISTS = [
  {key: 'options', group: 'chat', area: 'options', title: 'Chat Options', component: 'controls', path: ['controls', 'chat-options', 'items']},
  {key: 'mine', group: 'mine', area: 'mine', title: 'Buttons under your messages', component: 'gutters', path: ['gutters', 'user', 'order']},
  {key: 'mine-more', group: 'mine', area: 'mine', title: 'Its More menu', component: 'gutters', path: ['gutters', 'user', 'more']},
  {key: 'replies', group: 'replies', area: 'replies', title: 'Buttons under agent messages', component: 'gutters', path: ['gutters', 'agent', 'order']},
  {key: 'replies-more', group: 'replies', area: 'replies', title: 'Its More menu', component: 'gutters', path: ['gutters', 'agent', 'more']},
  {key: 'menu', group: 'menu', area: 'sessions', title: 'Right-click or long-press menu', component: 'sessions', path: ['menu', 'order']},
  {key: 'swipe', group: 'swipe', area: 'sessions', title: 'Swipe buttons', component: 'sessions', path: ['swipe', 'order'], max: 3},
];
/** Rows only a More menu can draw, and buttons only the row can. */
const MORE_ONLY = new Set(['context', 'cost', 'model', 'message_id', 'refresh', 'report']);
/** Chat controls no list lays out as a Chat options row, and rows with no button. */
const NO_ROW = new Set(['input', 'send', 'stop', 'mic', 'run-activity', 'progress', 'chat-options', 'sidebar', 'session-title', 'session-button',
  'agent-details', 'agent-name', 'agent-avatar', 'new-session', 'window-grip', 'window-minimize', 'window-close', 'window-dock', ...HEADER_KEPT]);
const NO_BUTTON = new Set(['context-summary', 'chat-configurator', 'details']);
const HEADER_ONLY = new Set(['sidebar', 'session-title', 'session-button', 'agent-details', 'agent-name', 'agent-avatar', 'window-grip', 'window-minimize', 'window-close', 'window-dock', ...HEADER_KEPT]);
/** The agent's details as two controls, from before `agent-details` held them in one. A header saved with them keeps
 *  them until one is taken out; they are never offered again, and adding the one control takes them out. */
export const OLD_DETAILS = ['agent-avatar', 'agent-name'];
const COMPOSER_ONLY = new Set(['input', 'send', 'stop', 'mic', 'run-activity', 'progress', 'chat-options']);
/** Controls that must stay placed: without them the chat, or the way between chats, is gone. */
const KEPT = new Set(['input', 'send', 'stop', 'run-activity', ...HEADER_KEPT]);

/** The resolved values with a setup's arrangement under the agent's own (the server's `layered`). */
export function withArrange(inherited, arrange) {
  const components = {};
  for (const [name, layers] of Object.entries(inherited?.components || {})) {
    components[name] = {};
    for (const [layer, tree] of Object.entries(layers || {})) {
      const common = layOver(tree, arrange?.[name]?.common);
      components[name][layer] = layer === 'common' ? common : layOver(common, arrange?.[name]?.[layer]);
    }
  }
  return {...inherited, components};
}

/** Every place of one layout and message-box stage: {key, group, area, title, ids, max}. */
export function places(effective, view, stage) {
  const tree = component => effective.components?.[component]?.[view];
  const cells = component => layoutCells(component, component === 'header' ? tree('header') : getAt(tree('composer'), [stage]))
    .map(cell => ({...cell, key: component + '/' + cell.key, cell, component, group: 'chat', area: component}));
  const lists = LISTS.filter(list => tree(list.component)).map(list => {
    const ids = getAt(tree(list.component), list.path);
    return {...list, ids: Array.isArray(ids) ? ids.flatMap(id => (id === 'details' ? DETAILS : [id])) : []};
  });
  const corners = getAt(tree('widget.launcher'), ['launcher', 'corner_buttons']) || {};
  const launcher = CORNERS.map(([key, title]) => ({key: 'launcher/' + key, corner: key, group: 'launcher', area: 'launcher', title, max: 1,
    ids: corners.enabled !== false && corners[key]?.enabled !== false && corners[key]?.type ? [corners[key].type] : []}));
  return [...cells('header'), ...cells('composer'), ...lists, ...launcher];
}
const DETAILS = ['sub-agents', 'tasks', 'issues', 'builds', 'artifacts', 'actions', 'main-notes'];

/** Whether `place` can hold the group's control `id`. */
export function accepts(place, id, group = place.group) {
  if (group !== place.group) return false;
  if (group === 'mine' || group === 'replies') return MORE_ONLY.has(id) === place.key.endsWith('-more');
  if (group !== 'chat') return true;
  if (place.key === 'options') return !NO_ROW.has(id);
  if (NO_BUTTON.has(id)) return false;
  if (place.component === 'header') return !COMPOSER_ONLY.has(id);
  return !HEADER_ONLY.has(id) && (id !== 'input' || place.cell.zone === 'bar');
}
/** Whether the control may go to the warehouse. The app's own layouts keep a way to the session list. */
export function removable(all, id, group, view) {
  if (group !== 'chat') return true;
  if (KEPT.has(id)) return false;
  if (view === 'widget' || (id !== 'session-title' && id !== 'session-button')) return true;
  const other = id === 'session-title' ? 'session-button' : 'session-title';
  return all.some(place => place.group === 'chat' && place.ids.includes(other));
}

/** What the group has that no place holds, in the catalogue's order. */
export function warehouse(all, catalogue, group) {
  const used = new Set(all.filter(place => place.group === group).flatMap(place => place.ids));
  return Object.keys(catalogue.controls?.[group] || {}).filter(id => id !== 'progress' && !OLD_DETAILS.includes(id) && !used.has(id));
}

/** Puts `id` in place `to` at `index` (else last), out of any other place of its group; `to` null is
 *  the warehouse. A control that leaves the message box leaves its three stages, and one that enters
 *  it enters each stage's same place. `only` writes to the viewed layout alone. Returns false when the place is full or can't hold it. */
export function move(draft, state, {view, stage, only = false}, id, group, to, index = -1) {
  if (to && group === 'chat' && id === 'agent-details') for (const old of OLD_DETAILS) move(draft, state, {view, stage, only}, old, group, null);
  state = {...state, only};
  const all = places(state.effective, view, stage);
  const target = to && all.find(place => place.key === to);
  if (to && (!target || !accepts(target, id, group))) return false;
  const inside = target?.ids.includes(id);
  if (target?.max && !inside && target.ids.length >= target.max && group !== 'launcher') return false;
  if (!to && !removable(all, id, group, view)) return false;
  const next = place => place.ids.filter(item => item !== id);
  const staysInBox = target?.component === 'composer' && all.some(place => place.component === 'composer' && place.ids.includes(id));
  for (const place of all) {
    if (place.group !== group || place === target || !place.ids.includes(id) || place.component === 'composer') continue;
    write(draft, state, view, stage, place, next(place));
  }
  for (const each of staysInBox ? [stage] : STAGE_IDS) {
    if (group !== 'chat') break;
    for (const place of places(state.effective, view, each)) {
      if (place.component !== 'composer') continue;
      const here = place.key === target?.key;
      if (!here && place.ids.includes(id)) write(draft, state, view, each, place, next(place));
      if (here) write(draft, state, view, each, place, insert(next(place), id, each === stage ? index : -1));
    }
  }
  if (target && target.component !== 'composer') write(draft, state, view, stage, target, group === 'launcher' ? [id] : insert(next(target), id, index));
  return true;
}
const insert = (list, id, index) => { list.splice(index < 0 || index > list.length ? list.length : index, 0, id); return list; };

function write(draft, {effective, inherited, only}, view, stage, place, ids) {
  if (place.corner) {
    const path = ['launcher', 'corner_buttons', place.corner];
    const layer = layoutLayer(draft, inherited, 'widget.launcher', view, path);
    setAt(draft, ['widget.launcher', layer, ...path, 'enabled'], ids.length > 0);
    if (!ids.length) return;
    setAt(draft, ['widget.launcher', layer, ...path, 'type'], ids[0]);
    setAt(draft, ['widget.launcher', layer, ...path, 'icon'], CORNER_ICONS[ids[0]] || 'circle');
    setAt(draft, ['widget.launcher', layer, ...path, 'tooltip'], CORNER_TIPS[ids[0]] || '');
    return;
  }
  if (place.component === 'header' || place.component === 'composer') {
    writeLayout(draft, effective, inherited, {component: place.component, view, stage, only}, [place.cell], new Map([[place.cell.key, ids]]));
    // The header's rows are one list: the next write of this move must see this one. A copy, because
    // an untouched layout is the app's own object, which has to stay as the app has it.
    if (place.component === 'header') {
      const rows = getAt(draft, ['header', layoutLayer(draft, inherited, 'header', view, ['rows'], only), 'rows']);
      effective.components.header = {...effective.components.header, [view]: {...effective.components.header[view], rows}};
    }
    return;
  }
  const layer = layoutLayer(draft, inherited, place.component, view, place.path, only);
  if (layer === 'common') keepOwn(draft, effective, inherited, place.component, place.path);
  setAt(draft, [place.component, layer, ...place.path], ids);
}

/** Whether one layout's header has control `id`. */
export const inHeader = (effective, view, id) => places(effective, view, 'idle').some(place => place.area === 'header' && place.ids.includes(id));
/** Puts the agent's details in the header of each layout of `views`, at the left after the button that opens or moves the
 *  chat, or takes them out. `resolve()` gives the draft's values as they are after the layout before. */
export function setDetails(draft, state, resolve, on, views = PROFILES) {
  for (const view of views) {
    const at = {view, stage: 'idle'}, now = {...state, effective: resolve()};
    const has = id => inHeader(now.effective, view, id);
    if (!on) { for (const id of ['agent-details', ...OLD_DETAILS]) if (has(id)) move(draft, {...state, effective: resolve()}, at, id, 'chat', null); continue; }
    if (has('agent-details')) continue;
    const left = places(now.effective, view, 'idle').find(place => place.key === 'header/bar:1:left');
    move(draft, now, at, 'agent-details', 'chat', left.key, left.ids.filter(id => ['sidebar', 'window-grip'].includes(id)).length);
  }
}

const hasLine = subtitle => typeof subtitle === 'string' && subtitle.trim() !== '';
/** `overlay` with the avatar and name it places side by side as the one agent-details control, looking the same. An
 *  overlay that places them apart, or styles them in a way the one control can't, comes back as it is. */
export function joinDetails(overlay) {
  const layers = ['common', ...PROFILES].filter(layer => overlay?.header?.[layer]);
  const cells = layers.flatMap(layer => (Array.isArray(overlay.header[layer].rows) ? overlay.header[layer].rows : [])
    .flatMap(row => ['left', 'center', 'right'].map(cell => row?.[cell]).filter(Array.isArray)));
  const held = cells.filter(ids => ids.some(id => OLD_DETAILS.includes(id)));
  const avatar = held.some(ids => ids.includes('agent-avatar'));
  const same = held.length && held.every(ids => (avatar ? ids[ids.indexOf('agent-avatar') + 1] === 'agent-name' && ids.includes('agent-avatar') : true)
    && ids.filter(id => OLD_DETAILS.includes(id)).length === (avatar ? 2 : 1));
  const styled = layers.flatMap(layer => OLD_DETAILS.map(id => [id, overlay.header[layer].controls?.[id]])).filter(([, own]) => own);
  const fits = styled.every(([id, own]) => Object.keys(own).every(key => (id === 'agent-name' ? ['subtitle', 'dot'] : ['corners', 'size_px', 'surface']).includes(key)));
  if (!same || !fits || cells.some(ids => ids.includes('agent-details'))) return overlay;
  const next = structuredClone(overlay);
  // What a layout has of its own goes over what all have.
  const all = overlay.header.common?.controls?.['agent-name'] || {}, allLine = hasLine(all.subtitle);
  for (const layer of layers) {
    const at = next.header[layer];
    for (const row of Array.isArray(at.rows) ? at.rows : []) for (const cell of ['left', 'center', 'right'])
      if (Array.isArray(row?.[cell])) row[cell] = row[cell].flatMap(id => (id === 'agent-name' ? ['agent-details'] : id === 'agent-avatar' ? [] : [id]));
    const {'agent-avatar': mark, 'agent-name': name, ...rest} = at.controls || {};
    const own = {...(avatar ? mark : {}), ...name};
    if (own.dot === false && (layer === 'common' || all.dot !== true)) delete own.dot; // as with none
    // The name alone, or with a line of its own: the agent's description doesn't come in by itself.
    if (layer !== 'common' && own.subtitle !== undefined && hasLine(own.subtitle) !== allLine) own.description = !allLine;
    if (Object.keys(own).length) rest['agent-details'] = own;
    if (at.controls) { at.controls = rest; if (!Object.keys(rest).length) delete at.controls; }
  }
  if (!avatar) setAt(next, ['header', 'common', 'controls', 'agent-details', 'avatar'], false);
  if (!allLine) setAt(next, ['header', 'common', 'controls', 'agent-details', 'description'], false);
  return next;
}

/** Moves the control one step in its place. */
export function step(draft, state, at, id, group, delta) {
  const place = places(state.effective, at.view, at.stage).find(item => item.group === group && item.ids.includes(id));
  const index = place ? place.ids.indexOf(id) + delta : -1;
  if (index < 0 || index >= place.ids.length) return false;
  return move(draft, state, at, id, group, place.key, index);
}

// ---------------------------------------------------------------- a style and its arrangement

const ARRANGEMENT = [['header', ['rows']], ...STAGE_IDS.map(stage => ['composer', [stage]]), ['controls', ['controls', 'chat-options', 'items']],
  ['gutters', ['gutters']], ['sessions', ['menu']], ['sessions', ['swipe']], ['widget.launcher', ['launcher', 'corner_buttons']]];
// What Identity → Website chat widget sets (widget-layout.js): the website chat's layout and size. A chat style, or going
// back to the app's look, leaves it alone, like the arrangement. So are the session shelf's views, which a controls preset leaves too.
const WIDGET_LAYOUT = [['sessions', ['views']], ['widget.layout', ['layout']], ['widget.layout', ['panel']],
  ...['width', 'width_unit', 'height', 'height_unit', 'resizable'].map(key => ['widget.window', ['window', key]])];
/** What the agent's details show: which parts, and a line in place of the description. Theirs, not a style's look. */
const DETAILS_SHOWN = ['avatar', 'name', 'description', 'subtitle'].map(key => ['header', ['controls', 'agent-details', key]]);
const without = (overlay, places) => {
  const next = structuredClone(overlay || {});
  for (const [component, path] of places) for (const layer of ['common', ...PROFILES]) setAt(next, [component, layer, ...path], undefined);
  return next;
};
/** `overlay` with the values `from` holds at `places`, and none of its own there. */
const withPlaces = (overlay, from, places) => {
  const next = without(overlay, places);
  for (const [component, path] of places) for (const layer of ['common', ...PROFILES]) {
    const own = getAt(from, [component, layer, ...path]);
    if (own !== undefined) setAt(next, [component, layer, ...path], own);
  }
  return next;
};
/** `overlay` with the website chat's layout and size as `from` has them (none when `from` is empty). */
export const withWidgetLayout = (overlay, from = {}) => withPlaces(overlay, from, WIDGET_LAYOUT);
/** The overlay without where its controls sit and without the website chat's layout and size: what a chat style changes. */
export const lookOnly = overlay => without(overlay, [...ARRANGEMENT, ...WIDGET_LAYOUT, ...DETAILS_SHOWN]);
/** The overlay with the controls back where the app puts them, and everything else as it is. */
export const dropArrangement = overlay => without(overlay, ARRANGEMENT);
/** `overlay`'s look with the arrangement, layout and size `from` holds. */
export const keepArrangement = (overlay, from) => withPlaces(overlay, from, [...ARRANGEMENT, ...WIDGET_LAYOUT]);
// A control sits once in the header, the message box or Chat options, so those three go together.
const ARRANGED = [['header', 'composer', 'controls'], ['gutters'], ['sessions'], ['widget.launcher']]
  .map(names => ARRANGEMENT.filter(([component]) => names.includes(component)));
const sorted = value => (value && typeof value === 'object' && !Array.isArray(value)
  ? Object.fromEntries(Object.keys(value).sort().map(key => [key, sorted(value[key])])) : value);
// The header's rows as they compare: without the agent's details, which no style has, and without the buttons the app puts
// back in the second row by itself.
const bareRows = rows => [0, 1, 2].map(index => {
  const {left = [], center = [], right = [], ...rest} = rows[index] || {}, rid = list => list.filter(id => id !== 'agent-details');
  return {...rest, left: rid(left), center: rid(center), right: rid(right).filter(id => index !== 1 || !HEADER_KEPT.includes(id))};
});
/** The overlay for comparing its arrangement: with no rows of its own where they are then the app's. */
const bare = (overlay, inherited) => {
  const next = structuredClone(joinDetails(overlay) || {});
  for (const layer of ['common', ...PROFILES]) {
    const rows = next.header?.[layer]?.rows, app = inherited?.components?.header?.[layer]?.rows;
    if (!Array.isArray(rows)) continue;
    const mine = bareRows(rows);
    setAt(next, ['header', layer, 'rows'], Array.isArray(app) && JSON.stringify(sorted(mine)) === JSON.stringify(sorted(bareRows(app))) ? undefined : mine);
  }
  return next;
};
/** `next` with the agent's details in each header that `from` shows them in: no style brings them or takes them out. */
export function keepDetails(next, from, inherited) {
  const shown = PROFILES.filter(view => inHeader(draftEffective(inherited, from), view, 'agent-details'));
  if (shown.length) setDetails(next, {inherited}, () => draftEffective(inherited, next), true, shown);
  return next;
}
/** The overlay with no agent's details placed, to compare its header with a style's. */
export const withoutDetails = overlay => {
  const next = structuredClone(overlay || {});
  for (const layer of ['common', ...PROFILES]) for (const row of next.header?.[layer]?.rows || [])
    for (const cell of ['left', 'center', 'right']) if (row[cell]) row[cell] = row[cell].filter(id => id !== 'agent-details');
  return next;
};
/** A chat style picked for `from`: the whole style, with its own header and message-box layout. An arrangement the
 * agent made itself (one that none of `styles` has) stays, and so do the website chat's layout and size. So do the agent's
 * details in the header: no style brings them or takes them out (`inherited`, the app's values, says where they go). */
export function pickStyle(overlay, from, styles = [], inherited = null) {
  const [mine, looks] = [bare(from, inherited), styles.map(style => bare(style, inherited))];
  let next = withWidgetLayout(overlay, from);
  for (const places of ARRANGED) if (arrangedHere(mine, looks, places)) next = withPlaces(next, from, places);
  return inherited ? keepDetails(withPlaces(next, from, DETAILS_SHOWN), from, inherited) : next;
}
const placedAs = (tree, places) => JSON.stringify(sorted(withPlaces({}, tree, places)));
const arrangedHere = (from, styles, places) => {
  const mine = placedAs(from, places);
  return mine !== placedAs({}, places) && !styles.some(style => placedAs(style, places) === mine);
};
/** Whether the agent arranged any controls itself, in a way none of `styles` does. */
export const ownArrangement = (from, styles = []) => ARRANGED.some(places => arrangedHere(bare(from), styles.map(style => bare(style)), places));

// ---------------------------------------------------------------- levels

const TOP = 'operator';
/** The control's lowest level: the agent's own choice, else its setup's. */
export const whoHas = (catalogue, record, key) => {
  const [group, id] = key.split('.');
  return record.who?.[key] || catalogue.controls?.[group]?.[id]?.who?.[record.setup] || TOP;
};
export const isFixed = (catalogue, key) => { const [group, id] = key.split('.'); return catalogue.controls?.[group]?.[id]?.fixed === true; };
/** Whether `level` (one of `order`, highest first) has the control. A deleted level counts as operators only. */
export function levelHas(catalogue, record, order, level, key) {
  if (level === TOP || isFixed(catalogue, key)) return true;
  const lowest = order.indexOf(whoHas(catalogue, record, key));
  return lowest >= 0 && order.indexOf(level) <= lowest;
}
/** Shows the control to `level` (and so to every level above), or hides it from it and every level below. */
export function setLevel(record, order, level, key, shown) {
  const at = order.indexOf(level);
  record.who = {...record.who, [key]: shown ? level : order[at - 1] || TOP};
}
