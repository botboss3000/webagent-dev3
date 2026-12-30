'use strict';

// The row model of the per-agent appearance editor (Agent → Identity → Appearance). Pure data
// functions, no DOM, so Node tests cover them. The editor reads and writes one document, the
// agent's `web` overlay (GET/PATCH/DELETE /api/v3/agents/{id}/chat-config/web):
//
//   overlay    {styles?, <component>: {<common|desktop|mobile|widget>: {<listed keys>…}}}
//   inherited  {components: {<name>: {<layer>: tree}}, styles}   the app's values, no overlay
//   effective  the same with the overlay applied
//
// A row ("leaf") is one value somewhere under a component layer. It has three states:
//   inherited  the overlay does not mention the key; the app's value (or the agent's Common
//              value) applies
//   own        the overlay holds a value
//   none       the overlay holds {"$none": true}: paint nothing for this key
// "Use app value" deletes the key (merge patch null). `null` is never stored: the server
// refuses it, and null in `inherited` means the app itself paints nothing.

import { FONT_KEYS } from './fonts.js';

export const NONE_KEY = '$none';
export const LAYERS = [['common', 'Common'], ['desktop', 'Desktop'], ['mobile', 'Mobile'], ['widget', 'Widget']];

/** The agent-overridable components, in the order the page lists them. */
export const COMPONENTS = [
  {id: 'theme', title: 'Theme', hint: 'Whole-chat colour and font.'},
  {id: 'composer', title: 'Message box', hint: 'The bar you type in: its surface and how it opens.'},
  {id: 'controls', title: 'Message box controls', hint: 'The text field and the buttons inside the message box.'},
  {id: 'bubble.user', title: 'Your messages', hint: 'The bubble around what the person types.'},
  {id: 'bubble.agent', title: 'Agent messages', hint: 'The bubble around the agent’s replies.'},
  {id: 'header', title: 'Header', hint: 'The buttons in the chat header.'},
  {id: 'frame', title: 'Chat frame', hint: 'The panel the chat sits in.'},
  {id: 'widget.window', title: 'Widget window', hint: 'The window of the website chat widget.'},
  {id: 'widget.launcher', title: 'Widget launcher', hint: 'The button that opens the website chat widget.'},
];

export const TONES = ['page', 'elev', 'tint', 'tint_2', 'tint_strong', 'accent', 'accent_soft', 'danger'];
const INK_WORDS = ['inherit', 'auto', 'theme'];
const BORDER_TONES = ['muted', 'accent', 'danger', 'success'];

const isPlain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
export const isNone = value => isPlain(value) && value[NONE_KEY] === true;
export const isPair = value => isPlain(value) && Object.keys(value).length === 2 && 'light' in value && 'dark' in value;
/** An object that holds more rows rather than being one value. */
const isGroup = value => isPlain(value) && !isNone(value) && !isPair(value) && Object.keys(value).length > 0;
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
export const getAt = (tree, path) => path.reduce((node, key) => (isPlain(node) ? node[key] : undefined), tree);

const num = (min, max, step = 1, unit = '') => ({kind: 'number', min, max, step, unit});
const pick = (...options) => ({kind: 'select', options: options.map(o => [o, o])});
/** What a surface key holds (the server validates the same ranges). */
export const SURFACE_KEYS = {
  style: {kind: 'style'},
  fill: {kind: 'colour', words: []},
  fill_alpha: num(0, 1, 0.05),
  border: pick('line', 'hairline', 'strong'),
  border_tone: {kind: 'colour', words: BORDER_TONES},
  elevation: num(0, 4),
  highlight: pick('top', 'inner'),
  bevel_px: num(0, 16, 1, 'px'),
  ink: {kind: 'colour', words: INK_WORDS},
  radius_px: {...num(0, 64, 1, 'px'), words: ['pill']},
  padding_px: num(0, 64, 1, 'px'),
  height_px: num(0, 200, 1, 'px'),
  margin_px: {kind: 'box', min: 0, max: 64},
};
const BACKDROP_KEYS = {blur_px: num(0, 64, 1, 'px'), saturate: num(0, 4, 0.1)};
/** A background image's keys: `src` is the link of an image added to the agent. */
export const IMAGE_KEYS = {
  src: {kind: 'text'},
  fit: pick('cover', 'contain', 'stretch', 'tile'),
  tile_px: num(8, 2000, 1, 'px'),
  position: pick('center', 'top', 'bottom', 'left', 'right', 'top-left', 'top-right', 'bottom-left', 'bottom-right'),
  opacity: num(0, 1, 0.05),
};
/** Non-surface keys with a known set of words or a colour. */
const WORD_KEYS = {
  enter_behavior: pick('newline', 'send', 'auto'),
  list_enter: pick('list', 'send'),
  theme: pick('light', 'dark'),
  mode: pick('button', 'pill'),
  shape: pick('circle', 'rounded-square', 'pill'),
  position: pick('left', 'right', 'top-left', 'top-right', 'bottom-left', 'bottom-right'),
  background: {kind: 'colour', words: []},
  accent: {kind: 'colour', words: []},
  radius: num(0, 64, 1, 'px'),
};

/** Words for a label: "fill_alpha" → "Fill alpha"; a unit suffix moves to the unit. */
export function titleOf(key) {
  const text = key.replace(/_(px|ms|pct)$/, '').replace(/[_-]+/g, ' ').trim();
  return text.charAt(0).toUpperCase() + text.slice(1);
}
const unitOf = key => ({px: 'px', ms: 'ms', pct: '%'}[(key.match(/_(px|ms|pct)$/) || [])[1]] || '');

/** The control a leaf needs, from where it sits (path under the layer) and what it inherits. */
export function specFor(path, inherited, own) {
  const key = path.at(-1);
  const parent = path.at(-2);
  if (parent === 'surface' && SURFACE_KEYS[key]) return SURFACE_KEYS[key];
  if (parent === 'backdrop' && BACKDROP_KEYS[key]) return BACKDROP_KEYS[key];
  if (parent === 'image' && IMAGE_KEYS[key]) return IMAGE_KEYS[key];
  if (parent === 'theme' && (key === 'colour' || key === 'ink' || key === 'brand')) return {kind: 'colour', words: []};
  if (parent === 'theme' && key === 'scale') return num(0.8, 1.4, 0.1);
  if (parent === 'strength') return num(0, 60, 1, '%');
  if (parent === 'font' && (key === 'family' || key === 'mono')) return pick(...FONT_KEYS);
  if (WORD_KEYS[key]) return WORD_KEYS[key];
  const sample = inherited ?? (isNone(own) ? undefined : own);
  if (typeof sample === 'boolean') return {kind: 'toggle'};
  if (typeof sample === 'number') {
    const unit = unitOf(key);
    const max = unit === '%' ? 100 : unit === 'ms' ? 10000 : 100000;
    return num(0, max, Number.isInteger(sample) ? 1 : 0.1, unit);
  }
  if (Array.isArray(sample)) return {kind: 'readonly'};
  return {kind: 'text'};
}

/** The surface keys an agent may set, drawn even where the app sets none of them. */
const surfaceExtras = () => Object.keys(SURFACE_KEYS).map(key => [key, undefined]);

/** Every leaf under one component layer: the app's keys plus the surface keys the server
 *  accepts, plus anything only the overlay holds. A group the overlay turned into {$none} is one
 *  leaf. `tree` is inherited, `own` the overlay's layer, `now` the effective layer. */
export function collectLeaves(tree, own, now = tree) {
  const out = [];
  const seen = new Set();
  const add = (path, inherited, ownValue, effective, whole = false) => {
    const id = path.join('.');
    if (seen.has(id)) return;
    seen.add(id);
    const spec = whole ? {kind: 'whole'} : specFor(path, inherited, ownValue);
    const state = ownValue === undefined ? 'inherited' : isNone(ownValue) ? 'none' : 'own';
    out.push({id, path, key: path.at(-1), group: path.slice(0, -1), spec, inherited, own: ownValue, effective, state,
      noneAllowed: path.includes('surface') || inherited === null,
      title: titleOf(path.at(-1))});
  };
  const walk = (node, ownNode, nowNode, path) => {
    const keys = new Set([...Object.keys(isPlain(node) ? node : {}), ...Object.keys(isPlain(ownNode) ? ownNode : {})]);
    if (path.at(-1) === 'surface') for (const [key] of surfaceExtras()) keys.add(key);
    if (path.at(-1) === 'surface') keys.add('backdrop');
    if (path.at(-1) === 'backdrop') for (const key of Object.keys(BACKDROP_KEYS)) keys.add(key);
    for (const key of keys) {
      const here = [...path, key];
      const inherited = isPlain(node) ? node[key] : undefined;
      const ownValue = isPlain(ownNode) ? ownNode[key] : undefined;
      const effective = isPlain(nowNode) ? nowNode[key] : undefined;
      if (isNone(ownValue) && (isGroup(inherited) || key === 'surface' || key === 'backdrop')) {
        add(here, inherited, ownValue, effective, true); // the whole group paints nothing
      } else if (isGroup(inherited) || (inherited === undefined && isGroup(ownValue)) || key === 'surface'
        || key === 'backdrop') {
        walk(isGroup(inherited) ? inherited : {}, isGroup(ownValue) ? ownValue : undefined, effective, here);
      } else {
        add(here, inherited, ownValue, effective);
      }
    }
  };
  walk(tree, own, now, []);
  return out;
}

/** How a value reads in the "App value" line. */
export function describeValue(value) {
  if (value === undefined) return 'not set';
  if (value === null || isNone(value)) return 'none';
  if (isPair(value)) return 'light ' + describeValue(value.light) + ' / dark ' + describeValue(value.dark);
  if (Array.isArray(value)) return value.join(' ');
  if (typeof value === 'boolean') return value ? 'on' : 'off';
  if (isPlain(value)) return JSON.stringify(value);
  return String(value);
}

/** A colour leaf as the editor draws it: a tone/word, a light-dark pair, none or unset. */
export function colourOf(value) {
  if (value === undefined || value === null) return {mode: 'unset'};
  if (isNone(value)) return {mode: 'none'};
  if (isPair(value)) return {mode: 'pair', light: value.light, dark: value.dark};
  if (typeof value === 'string' && /^#[0-9a-f]{3,8}$/i.test(value)) return {mode: 'pair', light: value, dark: value, literal: true};
  return {mode: 'tone', tone: value};
}
/** `#rgb` / `#rrggbb` / `#rrggbbaa` → the `#rrggbb` a colour picker takes; null for anything else. */
export function pickerHex(value) {
  if (typeof value !== 'string') return null;
  const hex = value.trim().toLowerCase();
  if (/^#[0-9a-f]{6}([0-9a-f]{2})?$/.test(hex)) return hex.slice(0, 7);
  if (/^#[0-9a-f]{3}$/.test(hex)) return '#' + [...hex.slice(1)].map(c => c + c).join('');
  return null;
}
/** The {light, dark} pair for two picker values. Never a bare literal. */
export const makePair = (light, dark) => ({light, dark});

/** "12" → 12; "0 12 12 12" or "0, 12, 12, 12" → [0,12,12,12]; anything else throws a plain message. */
export function parseBox(text, {min = 0, max = 64} = {}) {
  const parts = String(text).trim().split(/[\s,]+/).filter(Boolean).map(Number);
  const ok = (parts.length === 1 || parts.length === 4) && parts.every(n => Number.isFinite(n) && n >= min && n <= max);
  if (!ok) throw Error('Give one number or four (top right bottom left), each from ' + min + ' to ' + max + '.');
  return parts.length === 1 ? parts[0] : parts;
}
export const boxText = value => (Array.isArray(value) ? value.join(' ') : value == null ? '' : String(value));

// ---------------------------------------------------------------------------- patches

/** The merge patch that sets overlay[path] to value: {a: {b: value}}. */
export const nest = (path, value) => path.slice().reverse().reduce((inner, key) => ({[key]: inner}), value);

/** The merge patch that deletes overlay[path] so the key inherits again. A parent that would be
 *  left empty goes with it, so the overlay never keeps `{surface: {}}` shells (the server drops
 *  empty objects as well, so a style loses itself with its last key). */
export function deletePatch(overlay, path) {
  let cut = path.length;
  for (let depth = path.length - 1; depth >= 1; depth -= 1) {
    const parent = getAt(overlay, path.slice(0, depth));
    if (isPlain(parent) && Object.keys(parent).every(key => key === path[depth])) cut = depth; else break;
  }
  return nest(path.slice(0, cut), null);
}

/** The patch for one row action. action: {set: value} | {none: true} | {unset: true}. */
export function patchFor(overlay, path, action) {
  if (action.unset) return deletePatch(overlay, path);
  return nest(path, action.none ? {[NONE_KEY]: true} : action.set);
}

/** Apply a merge patch the way the server does (null deletes). For optimistic row state in tests. */
export function mergePatch(target, patch) {
  if (!isPlain(patch)) return patch;
  const base = isPlain(target) ? {...target} : {};
  for (const [key, value] of Object.entries(patch)) {
    if (value === null) delete base[key]; else base[key] = mergePatch(base[key], value);
  }
  return base;
}

// ---------------------------------------------------------------------------- saving

/** Saves go one at a time, each with the revision the last one returned (a revision fence), so
 *  two quick edits never race each other into a conflict with themselves. A 409 locks the queue
 *  (every later save is refused with the same message) until `reset` hands it a fresh revision. */
export function createRevisionQueue({send, revision, onSaved, onConflict,
  conflictMessage = 'This was changed elsewhere. Reload to see the latest.'}) {
  let current = revision;
  let tail = Promise.resolve();
  let locked = false;
  return {
    get revision() { return current; },
    get locked() { return locked; },
    reset(next) { current = next; locked = false; },
    /** body, or a function that builds it when its turn comes (from what the earlier saves returned). */
    enqueue(body) {
      const task = tail.then(async () => {
        if (locked) throw Error(conflictMessage);
        try {
          const saved = await send({...(typeof body === 'function' ? body() : body), expected_revision: current});
          current = saved.revision;
          onSaved?.(saved);
          return saved;
        } catch (error) {
          if (error?.status === 409) {
            locked = true;
            onConflict?.(error);
            throw Error(conflictMessage);
          }
          throw error;
        }
      });
      tail = task.catch(() => {});
      return task;
    },
  };
}

// ---------------------------------------------------------------------------- styles

const STYLE_NAME = /^[a-z][a-z0-9_]{0,39}$/;
export const MAX_STYLES = 16;
/** Why a new style name cannot be used, or '' when it can. */
export function styleNameProblem(name, existing) {
  if (!STYLE_NAME.test(name)) return 'Use lowercase letters, digits and underscores, starting with a letter (up to 40).';
  if (existing.includes(name)) return 'A style with this name already exists.';
  if (existing.length >= MAX_STYLES) return 'At most ' + MAX_STYLES + ' styles.';
  return '';
}
/** The keys the style editor offers (the server accepts any surface key but not `style`). */
export const STYLE_FIELDS = [
  ['border', SURFACE_KEYS.border],
  ['backdrop.blur_px', {...BACKDROP_KEYS.blur_px, title: 'Backdrop blur'}],
  ['radius_px', SURFACE_KEYS.radius_px],
];

/** The rows of one agent-defined style (overlay.styles[name]): its own keys, nothing inherited. */
export function styleLeaves(name, recipe) {
  return STYLE_FIELDS.map(([dotted, spec]) => {
    const path = dotted.split('.');
    const own = getAt(recipe, path);
    return {id: 'styles.' + name + '.' + dotted, path, fullPath: ['styles', name, ...path], key: path.at(-1), group: [],
      spec, inherited: undefined, own, effective: own, state: own === undefined ? 'inherited' : 'own', noneAllowed: false,
      title: spec.title || titleOf(path.at(-1))};
  });
}

/** Number of overrides (own or none leaves) under one component, for the heading. */
export function countOverrides(overlay, component) {
  const count = node => (isPlain(node) && !isNone(node) && !isPair(node)
    ? Object.values(node).reduce((sum, value) => sum + count(value), 0) : 1);
  return Object.values(overlay?.[component] || {}).reduce((sum, layer) => sum + count(layer), 0);
}

// ---------------------------------------------------------------------------- draft

/** Lays an overlay layer over a resolved tree the way the server does: objects merge key by key,
 *  {"$none": true} becomes null (paint nothing), anything else replaces. */
export function layOver(base, patch) {
  if (patch === undefined) return base;
  if (isNone(patch)) return null;
  if (!isPlain(patch) || isPair(patch) || !isPlain(base)) return structuredClone(patch);
  const out = {...base};
  for (const [key, value] of Object.entries(patch)) out[key] = layOver(base[key], value);
  return out;
}

/** The effective document for a draft overlay: per component and layer, the app's values, then
 *  the agent's Common layer, then (for Desktop, Mobile, Widget) that layer. */
export function draftEffective(inherited, overlay, savedEffective = {}) {
  const components = {};
  for (const [name, layers] of Object.entries(inherited?.components || {})) {
    components[name] = {};
    for (const [layer, tree] of Object.entries(layers || {})) {
      const common = layOver(tree, overlay?.[name]?.common);
      components[name][layer] = layer === 'common' ? common : layOver(common, overlay?.[name]?.[layer]);
    }
  }
  const styles = {...(savedEffective.styles || {}), ...(overlay?.styles || {})};
  return {components, styles};
}

/** Every leaf path where two overlays differ (a {$none} or a colour pair counts as one value). */
export function diffPaths(before, after, path = []) {
  const leafy = value => value !== undefined && (!isPlain(value) || isNone(value) || isPair(value));
  if (leafy(before) || leafy(after)) return same(before, after) ? [] : [path];
  const keys = new Set([...Object.keys(before || {}), ...Object.keys(after || {})]);
  return [...keys].flatMap(key => diffPaths(before?.[key], after?.[key], [...path, key]));
}

/** Writes `value` at `path` in `tree` (undefined deletes it, and parents it leaves empty). */
export function setAt(tree, path, value) {
  if (!path.length) return;
  const [key, ...rest] = path;
  if (!rest.length) { if (value === undefined) delete tree[key]; else tree[key] = structuredClone(value); return; }
  if (!isPlain(tree[key])) { if (value === undefined) return; tree[key] = {}; }
  setAt(tree[key], rest, value);
  if (!Object.keys(tree[key]).length) delete tree[key];
}

/** The one merge patch that turns `saved` into `draft`: each differing path set, or null to delete. */
export function draftPatch(saved, draft) {
  const patch = {};
  for (let path of diffPaths(saved, draft)) {
    const value = getAt(draft, path);
    // A removed group goes as one null at its top, no higher than a style name or a component layer.
    if (value === undefined) while (path.length > 2 && getAt(draft, path.slice(0, -1)) === undefined) path = path.slice(0, -1);
    let node = patch;
    path.slice(0, -1).forEach(key => { node = node[key] ||= {}; });
    node[path.at(-1)] = value === undefined ? null : value;
  }
  return patch;
}

/** A draft moved onto a newer saved document: the draft's own edits stay, everything else is as saved now. */
export const redraft = (before, draft, saved) => mergePatch(structuredClone(saved), draftPatch(before, draft));

export {same, isPlain};
