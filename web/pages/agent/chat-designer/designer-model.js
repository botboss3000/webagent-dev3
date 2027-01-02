'use strict';

// The chat designer's model (no DOM): which part of the chat a click picked, every option that
// part has, and how one option's value is shared or split between the layouts.
//
// An option is one value in the agent's `web` overlay (docs/web-chat-config.md): a component, a
// path under its layer, and the control it needs. The overlay holds it once in the Common layer
// and, where a layout differs, again in that layout's layer (desktop, mobile, widget). The
// designer shows that as rows: one row for Common and the layouts that follow it, and one row for
// each layout (or set of layouts) with a value of its own.

import {getAt, IMAGE_KEYS, isNone, isPair, setAt, specFor, TONES, layOver} from '../../../components/appearance/appearance-model.js';
import {FONT_KEYS} from '../../../components/appearance/fonts.js';
import {BUTTON_ICONS, MOTIONS} from '../../../chat/widget/launcher-look.js';

export const PROFILES = ['desktop', 'mobile', 'widget'];
export const PROFILE_TITLES = {common: 'Common', desktop: 'Desktop', mobile: 'Mobile', widget: 'Widget'};

const isPlain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const num = (min, max, step = 1, unit = '') => ({kind: 'number', min, max, step, unit});
const pick = (...options) => ({kind: 'select', options: options.map(option => [String(option), String(option)])});
const colour = (words = []) => ({kind: 'colour', words});

/** A background image: the picture (picked or uploaded), then how it is laid. */
const IMAGE = {...IMAGE_KEYS, src: {kind: 'image'}};
/** Every key a surface block takes (the server's SURFACE_KEYS), with its control. */
export const SURFACE = {
  style: {kind: 'style'},
  fill: colour(),
  fill_alpha: num(0, 1, 0.05),
  image: IMAGE,
  border: pick('hairline', 'line', 'strong'),
  border_tone: colour(['muted', 'accent', 'danger', 'success']),
  border_width_px: num(0, 16, 0.5, 'px'),
  border_style: pick('solid', 'dashed', 'dotted', 'double'),
  elevation: num(0, 4),
  highlight: pick('top', 'inner'),
  bevel_px: num(0, 16, 1, 'px'),
  backdrop: {blur_px: num(0, 64, 1, 'px'), saturate: num(0, 4, 0.1)},
  ink: colour(['inherit', 'auto', 'theme']),
  radius_px: {kind: 'radius'},
  padding_px: {kind: 'box', min: 0, max: 64, counts: [1, 2], placeholder: '10, or 10 14 (top and bottom, sides)'},
  height_px: num(0, 200, 1, 'px'),
  margin_px: {kind: 'box', min: 0, max: 64, counts: [1, 4], placeholder: '8, or 0 8 8 8 (top right bottom left)'},
  shadows: {kind: 'json', hint: 'Up to 4 shadows: [{"x_px":0,"y_px":2,"blur_px":8,"spread_px":0,"colour":"page","inset":false}]'},
  outline: {width_px: num(0, 16, 1, 'px'), offset_px: num(-32, 32, 1, 'px'), style: pick('solid', 'dashed', 'dotted', 'double'), colour: colour()},
};
/** The surface keys the website widget's button, badge and messages paint (the server's LAUNCHER_SURFACE_KEYS). */
export const LAUNCHER_SURFACE = Object.fromEntries(['fill', 'fill_alpha', 'ink', 'border_width_px', 'border_style', 'border_tone',
  'radius_px', 'padding_px', 'shadows', 'outline'].map(key => [key, SURFACE[key]]));
/** What one picture layer of the widget's button takes (launcher `art`), in the order the designer shows it. */
export const ART_FIELDS = [
  {path: ['src'], title: 'Picture', spec: {kind: 'image'}},
  {path: ['size_pct'], title: 'Size', spec: num(5, 300, 1, '%'), app: 100},
  {path: ['x_pct'], title: 'Across', spec: num(-150, 150, 1, '%'), app: 0},
  {path: ['y_pct'], title: 'Down', spec: num(-150, 150, 1, '%'), app: 0},
  {path: ['opacity'], title: 'Strength', spec: num(0, 1, 0.05), app: 1},
  {path: ['origin_pct'], title: 'Turning point', spec: {kind: 'box', min: -100, max: 200, counts: [2], placeholder: '50 50 (across, down)'}},
  {path: ['idle'], title: 'Moves by itself', spec: pick(...MOTIONS.idle)},
  {path: ['idle_ms'], title: 'One round takes', spec: num(200, 20000, 100, 'ms')},
  {path: ['pointer'], title: 'Follows the pointer', spec: pick(...MOTIONS.pointer)},
  {path: ['pointer_amount'], title: 'Follows by (px or degrees)', spec: num(-180, 180, 1), app: 0},
  {path: ['news'], title: 'When a message comes', spec: pick(...MOTIONS.news)},
  {path: ['news_delay_ms'], title: 'After', spec: num(0, 5000, 50, 'ms'), app: 0},
  {path: ['near', 'x_pct'], title: 'Near: across', spec: num(-150, 150, 1, '%'), app: 0},
  {path: ['near', 'y_pct'], title: 'Near: down', spec: num(-150, 150, 1, '%'), app: 0},
  {path: ['near', 'turn_deg'], title: 'Near: turn', spec: num(-360, 360, 1, '°'), app: 0},
  {path: ['near', 'open_deg'], title: 'Near: swing open', spec: num(-180, 180, 1, '°'), app: 0},
  {path: ['near', 'scale_pct'], title: 'Near: size', spec: num(10, 400, 1, '%'), app: 100},
  {path: ['near', 'opacity'], title: 'Near: strength', spec: num(0, 1, 0.05)},
];
// The button's own settings, by key: what each takes (web_config.rs LAUNCHER_NUMBERS) and its name here.
const LAUNCHER = {size_px: num(36, 120, 1, 'px'), icon_size_px: num(10, 96, 1, 'px'), offset_x_px: num(0, 200, 1, 'px'), offset_y_px: num(0, 200, 1, 'px'),
  label_size_px: num(8, 32, 1, 'px'), label_weight: num(100, 900, 100), label_gap_px: num(0, 40, 1, 'px'),
  hover: pick('grow', 'lift', 'tilt', 'none'), entrance: pick('none', 'pop', 'slide', 'fade'), place: pick('above', 'beside'), art: {kind: 'art'},
  icon: pick('bot', 'avatar', ...BUTTON_ICONS, 'none')};
const LAUNCHER_TITLES = {art: 'Pictures', offset_x_px: 'Distance from the side', offset_y_px: 'Distance from the bottom or top', hover: 'Under the pointer',
  entrance: 'First appears', place: 'Where messages show', glow: 'Soft glow', label_gap_px: 'Gap beside the label'};
/** Plain-words names for keys whose own name reads badly. */
const TITLES = {fill: 'Fill colour', fill_alpha: 'Fill opacity', ink: 'Text colour', bevel_px: 'Bevel', border_tone: 'Border colour',
  radius_px: 'Corner radius', blur_px: 'Blur', saturate: 'Saturation', elevation: 'Shadow depth', size_px: 'Size',
  colour: 'Colour', color: 'Colour', shift: 'Shade', base: 'Base colour', accent: 'Accent colour', border_shift: 'Border shade',
  inner_scale: 'Inner corner scale', accent_mix: 'Accent mix', max_width_pct: 'Maximum width', edge_px: 'Edge gap',
  gap_px: 'Gap', letter_spacing_em: 'Letter spacing', line_height: 'Line height', image: 'Background image',
  subtitle: 'Own line under the name', dot: 'Status dot'};
/** A background image's own names: the same keys mean something else elsewhere. */
const IMAGE_TITLES = {src: 'Image', fit: 'Fit', tile_px: 'Tile width', position: 'Position', opacity: 'Image strength'};
const DETAILS_TITLES = {size_px: 'Avatar size', corners: 'Avatar corners'};
export function titleOf(key) {
  if (TITLES[key]) return TITLES[key];
  const text = String(key).replace(/_(px|ms|pct|em)$/, '').replace(/[_-]+/g, ' ').trim();
  return text.charAt(0).toUpperCase() + text.slice(1);
}

// The appearance block's groups (chat-shell.json `appearance`), which the app file leaves empty:
// their keys come from the server's validator. Outside the Common layer only `shape` may differ.
const SHAPE = {radius_px: num(0, 64, 1, 'px'), elevation: num(0, 4), blur_px: num(0, 64, 1, 'px'),
  border_width_px: num(0, 16, 0.5, 'px'), saturate: num(0, 4, 0.1), fill_alpha: num(0, 1, 0.05),
  border: pick('none', 'hairline', 'line', 'strong'), border_tone: colour(['derived', 'ink'])};
const FONT = {family: {kind: 'select', options: FONT_KEYS.map(key => [key, key])}, size_px: num(8, 40, 1, 'px')};
const GROUP = {tone: {shift: num(-0.3, 0.3, 0.01)}, color: colour(), ink: colour(['inherit', 'auto', 'theme']), shape: SHAPE, font: FONT};
export const APPEARANCE = {
  theme: {base: colour(), accent: colour(), border_shift: num(0, 0.3, 0.01), font: FONT,
    shape: {...SHAPE, inner_scale: num(0, 1, 0.05)},
    states: {hover: {shift: num(-0.3, 0.3, 0.01)}, pressed: {shift: num(-0.3, 0.3, 0.01)},
      active: {accent_mix: num(0, 1, 0.05)}, disabled: {opacity: num(0, 1, 0.05)}}},
  composer: GROUP,
  composer_controls: {...GROUP, send: {color: colour(), ink: colour(['inherit', 'auto', 'theme'])}},
  misc: {...GROUP, image: IMAGE, shadows: SURFACE.shadows},
  messages: {agent: GROUP, user: GROUP},
};

// Which control sits in which row and slot: one option each, edited as a grid of slots.
const SLOTS = new Set(['composer.idle.rows', 'composer.compact.rows', 'composer.primary.rows', 'header.rows']);
// Places that take a surface even where the app file sets none, so any part can be painted from nothing.
const ALWAYS_SURFACE = {chips: [['chips']], controls: [['controls', '*']], header: [['controls', '*'], ['band'], ['divider']],
  composer: [[]], frame: [[]], 'bubble.user': [['user']], 'bubble.agent': [['agent']]};

// Words the app's files name for a key (chat-header.json and chat-footer.json instructions).
export function wordsFor(component, path) {
  const key = path.at(-1);
  const parent = path.at(-2);
  if (key === 'align') {
    if (component === 'header' && parent === 'title') return pick('start', 'center');
    if (path.includes('above') || path.includes('below')) return pick('start', 'center', 'end');
    if (parent === 'left' || parent === 'right') return pick('top', 'middle', 'bottom');
  }
  if (key === 'wrap') return pick('wrap', 'scroll');
  if (key === 'bar_shape') return pick('pill', 'box', 'docked', 'line');
  if (key === 'field_style') return pick('plain', 'filled', 'underline');
  if (key === 'list_enter') return pick('list', 'send');
  if (key === 'corners') return pick('circle', 'rounded', 'square');
  if (key === 'subtitle') return {kind: 'text', placeholder: parent === 'agent-details' ? 'The agent\u2019s description' : ''};
  if (key === 'content') return pick('text');
  if (key === 'style' && parent === 'buttons') return component === 'header' ? pick('plain', 'chip', 'outline') : pick('plain', 'chip', 'outline', 'solid');
  if (key === 'icon' && path.includes('send')) return pick('triangle', 'plane');
  if (key === 'icon' && path.includes('stop')) return pick('square', 'octagon');
  if (component === 'widget.launcher' && LAUNCHER[key] && parent !== 'image' && (key !== 'icon' || parent === 'launcher')) return LAUNCHER[key];
  if (key === 'open_motion') return pick('none', 'pop', 'rise', 'bounce', 'spin', 'unfold', 'stamp', 'blur', 'wipe');
  return null;
}

/** The control for a key the app file gives no usable sample for. */
function guessSpec(path, sample, component = '') {
  const key = path.at(-1);
  const words = wordsFor(component, path);
  if (words) return words;
  const spec = specFor(path, sample, undefined);
  if (spec.kind !== 'text' || typeof sample === 'string') return spec;
  if (key === 'font' || key === 'mono' || key === 'family') return {kind: 'select', options: FONT_KEYS.map(k => [k, k])};
  if (key === 'colour' || key === 'color') return colour();
  if (key === 'weight') return num(100, 900, 100);
  if (key === 'line_height') return num(0.8, 3, 0.05);
  if (key === 'letter_spacing_em') return num(-0.2, 0.5, 0.01, 'em');
  if (/_pct$/.test(key)) return num(0, 100, 1, '%');
  if (/_px$/.test(key)) return num(0, 400, 1, 'px');
  if (/_ms$/.test(key)) return num(0, 10000, 10, 'ms');
  if (key === 'uppercase' || key === 'tail' || key === 'dot' || key === 'enabled') return {kind: 'toggle'};
  if (key === 'align') return pick('start', 'center', 'end');
  return {kind: 'text', free: sample === null};
}

/** Every option under a component's layers: the union of the app's keys across the layers, each
 *  surface block with every surface key, and the appearance groups from the validator. */
export function componentOptions(component, inherited, extras = []) {
  const layers = inherited?.components?.[component] || {};
  // Keys any template or look uses come in too; the app's own values win as samples.
  let union = {};
  for (const extra of extras) for (const layer of ['common', ...PROFILES])
    if (isPlain(extra?.[component]?.[layer])) union = layOver(union, extra[component][layer]);
  for (const layer of ['common', ...PROFILES]) if (isPlain(layers[layer])) union = layOver(union, layers[layer]);
  const ensure = (prefix, keys) => {
    const [head, ...rest] = prefix;
    const at = (tree, path) => {
      if (!path.length) { for (const [key, value] of Object.entries(keys)) if (tree[key] === undefined) tree[key] = value; return; }
      const [key, ...more] = path;
      if (key === '*') { for (const id of Object.keys(tree)) if (isPlain(tree[id])) at(tree[id], more); return; }
      if (!isPlain(tree[key])) tree[key] = {};
      at(tree[key], more);
    };
    at(union, head === undefined ? [] : [head, ...rest]);
  };
  union = structuredClone(union);
  for (const prefix of ALWAYS_SURFACE[component] || []) ensure(prefix, {surface: {}});
  const out = [];
  const add = (path, spec, sample) => out.push({id: component + ':' + path.join('.'), component, path, spec,
    // Set on Identity → Website chat widget; here only the window's edges change it.
    elsewhere: component === 'widget.window' && ['width', 'width_unit', 'height', 'height_unit', 'resizable'].includes(path.at(-1)),
    title: (path.at(-2) === 'image' && IMAGE_TITLES[path.at(-1)]) || (path.at(-2) === 'agent-details' && DETAILS_TITLES[path.at(-1)]) || (component === 'widget.launcher' && LAUNCHER_TITLES[path.at(-1)]) || titleOf(path.at(-1)), group: path.slice(0, -1), sample,
    commonOnly: component === 'appearance' && !path.includes('shape'),
    noneAllowed: path.includes('surface') || sample === null});
  const walkSchema = (schema, path) => {
    for (const [key, spec] of Object.entries(schema)) {
      const here = [...path, key];
      if (spec && !spec.kind) walkSchema(spec, here);
      else add(here, spec, getAt(union, here));
    }
  };
  const walk = (node, path) => {
    for (const [key, value] of Object.entries(isPlain(node) ? node : {})) {
      const here = [...path, key];
      if (SLOTS.has(component + '.' + here.join('.'))) { add(here, {kind: 'slots'}, value); continue; }
      if (key === 'surface') { walkSchema(component === 'widget.launcher' ? LAUNCHER_SURFACE : SURFACE, here); continue; }
      if (key === 'image') { walkSchema(IMAGE, here); continue; } // the picture behind the widget's button icon
      if (component === 'appearance' && key === 'appearance' && path.length === 0) { walkSchema(APPEARANCE, here); continue; }
      if (isPlain(value) && !isPair(value) && !isNone(value) && Object.keys(value).length) walk(value, here);
      else add(here, guessSpec(here, value, component), value);
    }
  };
  walk(union, []);
  return out;
}

// ---------------------------------------------------------------------------- parts

/** The parts a click can pick, each with the components (and paths) it shows; a path's settings can be split over named
 *  groups, each with the keys it takes (the last group takes the rest). */
export const PARTS = {
  frame: {title: 'Chat Card',
    take: [['frame', []], ['appearance', ['appearance', 'misc', 'shape']]]},
  window: {title: 'Widget Window', take: [['widget.window', []]]},
  launcher: {title: 'Widget Launcher', take: [
    ['widget.launcher', ['launcher'], 'Button', ['mode', 'shape', 'position', 'icon', 'art', 'image', 'size_px', 'icon_size_px', 'label', 'hover', 'entrance']],
    ['widget.launcher', ['launcher'], 'Colours & Border', ['surface', 'accent', 'glow']],
    ['widget.launcher', ['launcher'], 'Label Text', ['font', 'label_size_px', 'label_weight', 'label_gap_px']],
    ['widget.launcher', ['launcher'], 'Messages By The Button', ['bubble']],
    ['widget.launcher', ['launcher'], 'Count Of New Messages', ['badge']],
    ['widget.launcher', ['launcher'], 'Corner Buttons', ['corners', 'corner_buttons']],
    ['widget.launcher', [], 'Place & Wording']]},
  header: {title: 'Header',
    take: [['header', ['band']], ['header', ['divider']], ['header', ['title']], ['header', ['buttons']], ['header', ['rows']],
      ['header', ['rows_may_drop']]]},
  'header-control': {title: 'Header Button',
    take: [['header', ['controls', '{id}']], ['header', ['buttons']]]},
  'bubble-agent': {title: 'Agent Messages',
    take: [['bubble.agent', []], ['appearance', ['appearance', 'messages', 'agent']]]},
  'bubble-user': {title: 'Your Messages',
    take: [['bubble.user', []], ['appearance', ['appearance', 'messages', 'user']]]},
  composer: {title: 'Message Box',
    take: [['composer', ['surface']], ['composer', ['bar_shape']], ['composer', ['divider']], ['composer', ['motion']],
      ['appearance', ['appearance', 'composer']], ['composer', ['idle']], ['composer', ['compact']], ['composer', ['primary']], ['composer', []]]},
  field: {title: 'Message Field', take: [['controls', ['controls', 'input']]]},
  'composer-control': {title: 'Message Box Button',
    take: [['controls', ['controls', '{id}']], ['composer', ['buttons']], ['appearance', ['appearance', 'composer_controls']]]},
  chips: {title: 'Chips & Progress', take: [['chips', []]]},
  panels: {title: 'Panels & Pop-ups',
    take: [['appearance', ['appearance', 'misc']]]},
  // The panel the Chat options button opens: its button, how it opens, and the look every panel has.
  options: {title: 'Chat Options',
    take: [...['icon', 'context_ring', 'phone_surface'].map(key => ['controls', ['controls', 'chat-options', key], 'Button & Panel']),
      ['appearance', ['appearance', 'misc']]]},
  // With no look of its own: only which actions a session's row offers.
  sessions: {title: 'Session list', take: []},
};
/** What stands in the header but is no button: its own settings and the title's type, without the buttons' look. */
const HEADER_TEXT = {'agent-details': [['header', ['controls', '{id}'], 'Agent details',
  ['avatar', 'name', 'description', 'subtitle', 'dot', 'size_px', 'corners', 'surface']], ['header', ['title'], 'Name\u2019s text']]};
const takeOf = (part, sub) => (part === 'header-control' && HEADER_TEXT[sub]) || PARTS[part]?.take || [];
/** What the part is called, with the control it stands for. */
export const partName = (part, sub = '') => (part === 'header-control' && HEADER_TEXT[sub] ? titleOf(sub)
  : PARTS[part].title + (sub && part.endsWith('control') ? ': ' + titleOf(sub) : ''));
const startsWith = (path, prefix) => prefix.every((key, index) => path[index] === key);

/** The options a part shows: `sub` names the clicked control for the {id} parts. Options come in
 *  groups (one per path prefix), each with a title. */
export function partOptions(part, inherited, sub = '', extras = []) {
  const groups = [];
  const seen = new Set();
  const cache = new Map();
  for (const [component, rawPrefix, title, keys] of takeOf(part, sub)) {
    const prefix = rawPrefix.map(key => (key === '{id}' ? sub : key));
    if (prefix.includes('')) continue;
    if (!cache.has(component)) cache.set(component, componentOptions(component, inherited, extras));
    // The surface first, then text, then the rest, each in the app file's order.
    const weight = option => (keys ? keys.indexOf(option.path[prefix.length]) : option.path.includes('surface') ? 0 : option.path.some(key => key === 'text' || key === 'font') ? 1 : 2);
    const options = cache.get(component).filter(option => startsWith(option.path, prefix) && !seen.has(option.id)
      && (!keys || keys.includes(option.path[prefix.length])))
      .map((option, index) => [option, index]).sort((a, b) => weight(a[0]) - weight(b[0]) || a[1] - b[1]).map(([option]) => option);
    options.forEach(option => seen.add(option.id));
    const last = groups.at(-1);
    if (options.length && title && last?.title === title) { last.options.push(...options); continue; }
    if (options.length) groups.push({title: title || groupTitle(component, prefix, sub), component, prefix, options});
  }
  return groups;
}
// ---------------------------------------------------------------------------- part templates

const LAYERS = ['common', ...PROFILES];
const prefixesOf = (part, sub) => takeOf(part, sub).map(([component, raw]) => [component, raw.map(key => (key === '{id}' ? sub : key))])
  .filter(([, prefix]) => !prefix.includes(''));
const styleNames = (tree, out = new Set()) => {
  for (const [key, value] of Object.entries(isPlain(tree) ? tree : {})) {
    if (key === 'style' && typeof value === 'string') out.add(value);
    else if (isPlain(value)) styleNames(value, out);
  }
  return out;
};

/** The slice of a whole-look patch that paints one part: its values under the part's paths, in
 *  every layer, and the look's own styles those values name. Empty when the look leaves the part. */
export function partSlice(patch, part, sub = '') {
  const slice = {};
  for (const [component, prefix] of prefixesOf(part, sub))
    for (const layer of LAYERS) {
      const value = getAt(patch?.[component]?.[layer], prefix);
      if (value !== undefined && !(isPlain(value) && !Object.keys(value).length)) setAt(slice, [component, layer, ...prefix], value);
    }
  if (!Object.keys(slice).length) return slice;
  for (const name of styleNames(slice)) if (patch?.styles?.[name]) setAt(slice, ['styles', name], patch.styles[name]);
  return slice;
}

/** The templates one part offers: each look in config/web/looks.json that paints it, cut to that part. */
export function partTemplates(part, looks, sub = '') {
  return (looks || []).map(look => ({id: look.id, label: look.label || titleOf(look.id), description: look.description || '',
    patch: partSlice(look.patch, part, sub)})).filter(template => Object.keys(template.patch).length);
}

/** True when the draft holds nothing of the agent's own under the part's paths. */
export function partIsBlank(draft, part, sub = '') {
  return prefixesOf(part, sub).every(([component, prefix]) => LAYERS.every(layer => getAt(draft, [component, layer, ...prefix]) === undefined));
}

/** Drops the agent's own values for a part, in every layer, so it shows the app's look again. */
export function clearPart(draft, part, sub = '') {
  for (const [component, prefix] of prefixesOf(part, sub))
    for (const layer of LAYERS) setAt(draft, [component, layer, ...prefix], undefined);
  return draft;
}

/** Replaces a part's values with a template's (the rest of the draft stays as it is). */
export function applyTemplate(draft, part, template, sub = '') {
  clearPart(draft, part, sub);
  for (const path of leafPaths(template.patch)) setAt(draft, path, getAt(template.patch, path));
  return draft;
}

/** Which template the part shows now: 'default' when blank, a template id when the part's values
 *  are exactly that template's, otherwise 'custom'. */
export function templateOf(draft, part, templates, sub = '') {
  if (partIsBlank(draft, part, sub)) return 'default';
  const own = {};
  for (const [component, prefix] of prefixesOf(part, sub))
    for (const layer of LAYERS) {
      const value = getAt(draft, [component, layer, ...prefix]);
      if (value !== undefined) setAt(own, [component, layer, ...prefix], value);
    }
  for (const template of templates) {
    const {styles, ...values} = template.patch;
    const stylesMatch = Object.entries(styles || {}).every(([name, recipe]) => same(getAt(draft, ['styles', name]), recipe));
    if (stylesMatch && same(sortKeys(own), sortKeys(values))) return template.id;
  }
  return 'custom';
}
/** Which whole-chat template the draft is: 'default' when it holds nothing of the agent's own,
 *  a template id when it is exactly that template's overlay, otherwise 'custom'. */
export function chatTemplateOf(draft, templates) {
  const own = sortKeys(pruned(draft));
  if (!Object.keys(own || {}).length) return 'default';
  return templates.find(template => same(own, sortKeys(pruned(template.overlay))))?.id || 'custom';
}
const pruned = tree => {
  if (!isPlain(tree) || isPair(tree) || isNone(tree)) return tree;
  const out = {};
  for (const [key, value] of Object.entries(tree)) {
    const next = pruned(value);
    if (next === undefined || (isPlain(next) && !Object.keys(next).length)) continue;
    out[key] = next;
  }
  return out;
};
/** The look templates and the whole-chat templates as part templates: {id, label, description, patch}. */
export const asPartSources = (chatTemplates, looks) => [
  ...chatTemplates.map(template => ({id: 'template:' + template.id, label: template.name, description: template.description, patch: template.overlay})),
  ...(looks || [])];
const leafPaths = (tree, path = []) => (isPlain(tree) && !isPair(tree) && !isNone(tree) && Object.keys(tree).length
  ? Object.entries(tree).flatMap(([key, value]) => leafPaths(value, [...path, key])) : [path]);
const sortKeys = value => (isPlain(value) ? Object.fromEntries(Object.keys(value).sort().map(key => [key, sortKeys(value[key])])) : value);

const STAGE_TITLES = {idle: 'Layout when idle', compact: 'Layout while typing', primary: 'Layout when open',
  rows: 'Header Rows'};
function groupTitle(component, prefix, sub) {
  if (component === 'composer' && !prefix.length) return 'More Message Box Settings';
  if (STAGE_TITLES[prefix.at(-1)] && prefix.length === 1) return STAGE_TITLES[prefix[0]];
  if (component === 'appearance') return 'Appearance: ' + titleOf(prefix.slice(1).join(' ') || 'all');
  if (prefix[0] === 'controls' && prefix[1]) return titleOf(prefix[1]) + ' button';
  if (prefix.length) return titleOf(prefix.at(-1));
  return {frame: 'Card & Surround', 'widget.window': 'Window', 'widget.launcher': 'Launcher', 'bubble.agent': 'Bubble',
    'bubble.user': 'Bubble', chips: 'Chips'}[component] || titleOf(component);
}

/** The theme panel's options: the appearance theme (every component inherits it) and the older
 *  theme block (colour, ink, brand, font and strengths). */
export function themeOptions(inherited, extras = []) {
  const appearance = componentOptions('appearance', inherited, extras).filter(option => startsWith(option.path, ['appearance', 'theme']));
  const theme = componentOptions('theme', inherited, extras);
  const byStart = start => appearance.filter(option => option.path[2] === start);
  return [
    {title: 'Colour', prefix: ['appearance', 'theme'], options: [...byStart('base'), ...byStart('accent'), ...byStart('border_shift')]},
    {title: 'Font', prefix: ['appearance', 'theme', 'font'], options: byStart('font')},
    {title: 'Shape', prefix: ['appearance', 'theme', 'shape'], options: byStart('shape')},
    {title: 'States', prefix: ['appearance', 'theme', 'states'], options: byStart('states')},
    {title: 'More theme settings', prefix: ['theme'], more: true, options: theme},
  ].filter(group => group.options.length);
}

/** Where each part sits in the mock chat, most specific first: [part, selector, the sub id]. */
const TARGETS = [
  ['field', '[data-composer-control="input"]', () => 'input'],
  ['chips', '[data-composer-control="run-activity"], [data-composer-control="progress"], .chat-progress, .composer-zone-above', () => ''],
  ['composer-control', '[data-composer-control]', element => element.dataset.composerControl],
  ['composer', '.composer-surface, .composer-zones', () => ''],
  ['panels', '.chat-panel-card, .chat-action, .v2-activity-group, #chat-action-panel, .chat-footer-notices', () => ''],
  ['composer', 'footer.composer', () => ''],
  ['header-control', '.chat-panel-head [data-chat-control]', element => element.dataset.chatControl],
  ['header', '.chat-panel-head', () => ''],
  ['bubble-user', '.bubble-user', () => ''],
  ['bubble-agent', '.bubble-agent', () => ''],
  ['launcher', '[data-designer-launcher]', () => ''],
  ['frame', '.chat-surface, [data-designer-frame]', () => ''],
];
// The header and the message box float over the transcript, and parts of them let presses
// through to it. A press that lands on such a part's own element picks it; one that falls through
// to the transcript or the card is matched by where it lands on a floating part.
const FLOATING = ['composer-control', 'chips', 'composer', 'header-control', 'header'];
const BEHIND = new Set(['frame', 'window', 'bubble-agent', 'bubble-user', 'panels']);
const inside = (element, x, y) => {
  const box = element.getBoundingClientRect();
  return box.width > 0 && box.height > 0 && x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
};
/** The part at a point in `root`: the pressed element's, unless a floating part lies over it. */
export function partAt(root, x, y, target) {
  const hit = partOf(target);
  if (hit && !BEHIND.has(hit.part)) return hit;
  for (const name of FLOATING) {
    const [part, selector, sub] = TARGETS.find(entry => entry[0] === name);
    const element = [...root.querySelectorAll(selector)].find(item => inside(item, x, y));
    if (element) return {part, sub: sub(element) || '', element};
  }
  return hit;
}

/** Which part a click inside the mock chat picked: {part, sub, element} or null. */
export function partOf(target) {
  if (!target?.closest) return null;
  for (const [part, selector, sub] of TARGETS) {
    const element = target.closest(selector);
    if (element) return {part, sub: sub(element) || '', element};
  }
  return null;
}

// ---------------------------------------------------------------------------- layout rows

/** The overlay path of an option in one layer. */
export const layerPath = (option, layer) => [option.component, layer, ...option.path];
const ownAt = (draft, option, layer) => getAt(draft, layerPath(option, layer));
const effectiveAt = (effective, option, layer) => getAt(effective, ['components', option.component, layer, ...option.path]);

/**
 * The option's rows. `memory` is the page's record of rows the person split (option id → arrays
 * of layouts), so a split row stays even while its value equals another row's. Layouts with a
 * value of their own that memory does not hold are grouped by value. Split rows come first; the
 * last row is Common, with the layouts that still follow it.
 */
export function rowsOf(option, draft, effective, memory = new Map()) {
  if (option.commonOnly) return [{kind: 'common', layers: [...PROFILES], value: valueOf('common'), own: ownAt(draft, option, 'common') !== undefined}];
  function valueOf(layer) {
    const own = ownAt(draft, option, layer);
    return own !== undefined ? own : effectiveAt(effective, option, layer);
  }
  const remembered = (memory.get(option.id) || []).map(group => group.filter(layer => PROFILES.includes(layer))).filter(group => group.length);
  const taken = new Set(remembered.flat());
  const loose = new Map();
  for (const layer of PROFILES) {
    const own = ownAt(draft, option, layer);
    if (own === undefined || taken.has(layer)) continue;
    const key = JSON.stringify(own);
    if (!loose.has(key)) loose.set(key, []);
    loose.get(key).push(layer);
  }
  const groups = [...remembered, ...loose.values()];
  const split = new Set(groups.flat());
  const rows = groups.map(layers => ({kind: 'split', layers, value: valueOf(layers[0]),
    own: layers.some(layer => ownAt(draft, option, layer) !== undefined)}));
  rows.push({kind: 'common', layers: PROFILES.filter(layer => !split.has(layer)), value: valueOf('common'),
    own: ownAt(draft, option, 'common') !== undefined});
  return rows;
}

/** The groups the rows hold now, for the memory after an edit. */
const groupsOf = rows => rows.filter(row => row.kind === 'split').map(row => [...row.layers]);

/** Writes a row's value: Common writes the Common layer, a split row each of its layouts. */
export function setRowValue(option, row, value, draft) {
  const layers = row.kind === 'common' ? ['common'] : row.layers;
  for (const layer of layers) setAt(draft, layerPath(option, layer), value);
}

/**
 * A tick changed on a row. Returns the new memory groups for the option.
 * - Common on a split row: every layout takes that row's value in Common, and the splits go.
 * - A layout on the Common row: that layout gets a row of its own, starting with its value now.
 * - A layout on a split row, ticked: it moves into that row (its value becomes the row's).
 * - A layout on a split row, unticked: it follows Common again (its own value goes).
 */
export function tick(option, rows, rowIndex, layer, checked, draft, effective) {
  const row = rows[rowIndex];
  let groups = groupsOf(rows);
  if (layer === 'common') {
    if (row.kind === 'common' || !checked) return groups;
    const value = row.value;
    for (const profile of PROFILES) setAt(draft, layerPath(option, profile), undefined);
    setAt(draft, layerPath(option, 'common'), value);
    return [];
  }
  if (row.kind === 'common') {
    if (!checked) return groups;
    const current = getAt(draft, layerPath(option, layer)) ?? effectiveAt(effective, option, layer);
    groups = groups.map(group => group.filter(item => item !== layer)).filter(group => group.length);
    groups.unshift([layer]);
    setAt(draft, layerPath(option, layer), current);
    return groups;
  }
  if (checked) {
    groups = groups.map((group, index) => (index === rowIndex ? group : group.filter(item => item !== layer))).filter(group => group.length);
    const target = groups.find(group => group.includes(row.layers[0]));
    if (target && !target.includes(layer)) target.push(layer);
    setAt(draft, layerPath(option, layer), row.value);
    return groups;
  }
  setAt(draft, layerPath(option, layer), undefined);
  return groups.map(group => group.filter(item => item !== layer)).filter(group => group.length);
}

/** Clears the agent's own value on a row (the app's value shows again; a split row stays). */
export function resetRow(option, row, draft) {
  setRowValue(option, row, undefined, draft);
}

// ---------------------------------------------------------------------------- values

/** A colour as the editor shows it: none, unset, a tone or word, or a light/dark pair. */
export function colourChoice(value) {
  if (value === undefined || value === null) return {mode: 'unset'};
  if (isNone(value)) return {mode: 'none'};
  if (isPair(value)) return {mode: 'pair', light: value.light, dark: value.dark};
  if (typeof value === 'string' && /^#/.test(value)) return {mode: 'pair', light: value, dark: value};
  return {mode: 'word', word: value};
}
export const COLOUR_TONES = TONES;

/** "12" → 12, "pill" → "pill", "4 4 12 12" → [4, 4, 12, 12]; throws a plain message otherwise. */
export function parseRadius(text) {
  const trimmed = String(text).trim();
  if (trimmed === 'pill') return 'pill';
  const parts = trimmed.split(/[\s,]+/).filter(Boolean).map(Number);
  if ((parts.length === 1 || parts.length === 4) && parts.every(n => Number.isFinite(n) && n >= 0 && n <= 64)) return parts.length === 1 ? parts[0] : parts;
  throw Error('Give one number from 0 to 64, four (top-left top-right bottom-right bottom-left), or pill.');
}
/** Free text for a key the app leaves open: true/false and numbers keep their type. */
export function freeValue(text) {
  const trimmed = String(text).trim();
  if (trimmed === 'true' || trimmed === 'false') return trimmed === 'true';
  if (trimmed !== '' && Number.isFinite(Number(trimmed))) return Number(trimmed);
  return trimmed;
}
/** "a, b, c" → ["a", "b", "c"]. */
/** One number, or as many as the spec's counts allow (padding takes two, margin four). */
export function parseSpaces(text, {min = 0, max = 64, counts = [1, 4]} = {}) {
  const parts = String(text).trim().split(/[\s,]+/).filter(Boolean).map(Number);
  const ok = counts.includes(parts.length) && parts.every(n => Number.isFinite(n) && n >= min && n <= max);
  if (!ok) throw Error('Give ' + counts.join(' or ') + ' numbers, each from ' + min + ' to ' + max + '.');
  return parts.length === 1 ? parts[0] : parts;
}
export const parseList = text => String(text).split(',').map(item => item.trim()).filter(Boolean);

/** How many options in a set the agent changed anywhere (for the part's count). */
export function changedCount(options, draft) {
  return options.filter(option => ['common', ...PROFILES].some(layer => ownAt(draft, option, layer) !== undefined)).length;
}
export {same};

// ---------------------------------------------------------------------------- footer and header layout

/** The footer's stages (chat-footer.json): idle while the field is empty, compact while one line fits,
 *  primary once the text needs more. */
export const STAGES = [['idle', 'Idle'], ['compact', 'Compact'], ['primary', 'Primary']];
/** The controls each bar can hold, in the order the add list shows them. */
export const LAYOUT_IDS = {
  composer: ['input', 'send', 'stop', 'mic', 'attach', 'mode', 'models', 'chat-options', 'run-activity', 'progress', 'tasks', 'artifacts',
    'actions', 'main-notes', 'sub-agents', 'builds', 'issues', 'new-session'],
  header: ['agent-details', 'session-title', 'session-button', 'share', 'request-help', 'people', 'new-session', 'sidebar', 'window-grip', 'window-minimize', 'window-dock',
    'window-close'],
};
export const CONTROL_TITLES = {input: 'Message Field', send: 'Send', stop: 'Stop', mic: 'Mic', attach: 'Attach', mode: 'Mode', browser: 'Browser',
  models: 'Models', 'chat-options': 'Chat Options', 'run-activity': 'Run activity', progress: 'Progress', details: 'Details', 'context-summary': 'Context',
  'chat-configurator': 'Chat Designer', tasks: 'Tasks', artifacts: 'Artifacts', actions: 'Actions', 'main-notes': 'Main Notes',
  'sub-agents': 'Sub-agents', builds: 'Builds', issues: 'Issues', 'new-session': 'New session', 'agent-details': 'Agent details', 'agent-avatar': 'Avatar', 'agent-name': 'Agent name', 'session-title': 'Session title',
  'session-button': 'Session button', share: 'Share', 'request-help': 'Request help', people: 'People', sidebar: 'Sidebar', 'window-grip': 'Move', 'window-minimize': 'Minimize', 'window-dock': 'Dock',
  'window-close': 'Close'};
/** Header buttons that can be moved but not removed (chat-header.json `rows_keep`). */
export const HEADER_KEPT = ['share', 'request-help', 'people'];
export const ZONE_TITLES = {above: 'Above', bar: 'Composer', left: 'Left side', right: 'Right side', below: 'Below'};
const CELLS = ['left', 'center', 'right'];
const ROWS = ['1', '2', '3'];
const ids = value => (Array.isArray(value) ? value.filter(item => typeof item === 'string') : []);

/** The cells of one footer stage (`tree` is the stage as a layout resolves it) or of the header
 *  (`tree` is the header's layer): each {key, zone, row, cell, ids}. Bands and side columns show
 *  their filled rows and one more, up to three; the bar always shows three rows of three cells.
 *  Kept header buttons the agent's rows leave out sit where the server puts them back: row 2, right. */
export function layoutCells(component, tree) {
  const cells = [];
  const bar = row => {
    const at = component === 'header' ? (Array.isArray(tree?.rows) ? tree.rows[Number(row) - 1] : undefined) : tree?.rows?.[row];
    for (const cell of CELLS) cells.push({key: 'bar:' + row + ':' + cell, zone: 'bar', row, cell, ids: ids(at?.[cell])});
  };
  if (component === 'header') {
    ROWS.forEach(bar);
    const placed = new Set(cells.flatMap(cell => cell.ids));
    cells.find(cell => cell.key === 'bar:2:right').ids.push(...HEADER_KEPT.filter(id => !placed.has(id)));
    return cells;
  }
  const extra = (zone, read) => {
    const filled = ROWS.filter(row => read(row).length);
    const last = filled.length ? Number(filled.at(-1)) : 0;
    for (const row of ROWS.slice(0, Math.min(3, last + 1))) cells.push({key: zone + ':' + row, zone, row, cell: '', ids: read(row)});
  };
  extra('above', row => ids(tree?.above?.rows?.[row]?.controls));
  extra('left', row => ids(tree?.left?.rows?.[row]));
  ROWS.forEach(bar);
  extra('right', row => ids(tree?.right?.rows?.[row]));
  extra('below', row => ids(tree?.below?.rows?.[row]?.controls));
  return cells;
}

/** Where a cell's list sits in a layer: the header keeps its rows as one list, the footer a path per cell. */
export function cellPath(component, stage, cell) {
  if (component === 'header') return ['rows'];
  if (cell.zone === 'bar') return [stage, 'rows', cell.row, cell.cell];
  if (cell.zone === 'above' || cell.zone === 'below') return [stage, cell.zone, 'rows', cell.row, 'controls'];
  return [stage, cell.zone, 'rows', cell.row];
}

/** The layer a layout edit goes to: the viewed layout's own when the person asked for that, when the
 *  draft already holds that layout's own value there, or when the app gives that layout a value of its
 *  own there; Common otherwise (and `writeLayout` keeps the other layouts' own values). */
export function layoutLayer(draft, inherited, component, view, path, only = false) {
  if (only) return view;
  if (getAt(draft, [component, view, ...path]) !== undefined) return view;
  const layers = inherited?.components?.[component] || {};
  return same(getAt(layers[view], path), getAt(layers.common, path)) ? 'common' : view;
}

/** The changes that put `id` in the cell `to` (at `index`, else last), taking it out of any other cell. */
export function placeControl(cells, id, to, index = -1) {
  const changes = new Map();
  for (const cell of cells) {
    if (cell.key === to) continue;
    if (cell.ids.includes(id)) changes.set(cell.key, cell.ids.filter(item => item !== id));
  }
  const target = cells.find(cell => cell.key === to);
  if (!target) return changes;
  const list = target.ids.filter(item => item !== id);
  list.splice(index < 0 || index > list.length ? list.length : index, 0, id);
  changes.set(to, list);
  return changes;
}
/** The changes that take `id` out of every cell. */
export function removeControl(cells, id) {
  const changes = new Map();
  for (const cell of cells) if (cell.ids.includes(id)) changes.set(cell.key, cell.ids.filter(item => item !== id));
  return changes;
}
/** The change that moves `id` one place earlier (-1) or later (+1) in its cell. */
export function shiftControl(cells, key, id, delta) {
  const cell = cells.find(item => item.key === key);
  const list = [...(cell?.ids || [])];
  const at = list.indexOf(id);
  const to = at + delta;
  if (at < 0 || to < 0 || to >= list.length) return new Map();
  [list[at], list[to]] = [list[to], list[at]];
  return new Map([[key, list]]);
}

/**
 * Writes layout changes (cell key → list of ids) into the draft for the viewed layout. The footer
 * writes each cell's own list in the layer `layoutLayer` picks; the header's rows are one list, so
 * its whole three rows are written (each row keeps any surface it had).
 */
export function writeLayout(draft, effective, inherited, {component, view, stage, only = false}, cells, changes) {
  if (!changes.size) return draft;
  if (component === 'header') {
    const now = getAt(effective, ['components', 'header', view, 'rows']);
    const rows = ROWS.map((row, index) => structuredClone((Array.isArray(now) ? now[index] : undefined) || {}));
    for (const [key, list] of changes) {
      const cell = cells.find(item => item.key === key);
      if (cell) rows[Number(cell.row) - 1][cell.cell] = list;
    }
    for (const row of rows) for (const cell of CELLS) if (!Array.isArray(row[cell])) row[cell] = [];
    const layer = layoutLayer(draft, inherited, 'header', view, ['rows'], only);
    if (layer === 'common') keepOwn(draft, effective, inherited, 'header', ['rows']);
    setAt(draft, ['header', layer, 'rows'], rows);
    return draft;
  }
  for (const [key, list] of changes) {
    const cell = cells.find(item => item.key === key);
    if (!cell) continue;
    const path = cellPath(component, stage, cell);
    const layer = layoutLayer(draft, inherited, component, view, path, only);
    if (layer === 'common') keepOwn(draft, effective, inherited, component, path);
    setAt(draft, [component, layer, ...path], list);
  }
  return draft;
}
/** Before an edit goes to Common: each layout the app gives its own value at `path` (and the draft
 *  does not) keeps the value it shows now, in its own layer, so the Common edit does not wipe it out. */
export function keepOwn(draft, effective, inherited, component, path) {
  for (const profile of PROFILES)
    if (getAt(draft, [component, profile, ...path]) === undefined && layoutLayer(draft, inherited, component, profile, path) === profile) {
      const now = getAt(effective, ['components', component, profile, ...path]);
      if (now !== undefined) setAt(draft, [component, profile, ...path], now);
    }
}

/** The path, in a stage, of a zone row's or side column's own setting (align, wrap, fold). */
export function zoneSettingPath(stage, cell, key) {
  if (cell.zone === 'above' || cell.zone === 'below') return [stage, cell.zone, 'rows', cell.row, key];
  return [stage, cell.zone, key];
}
