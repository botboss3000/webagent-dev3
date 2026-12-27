'use strict';

// The Ask tab's settings matcher (docs/designer-agent.md "The settings matcher"): plain rules, in the page, that turn
// one typed request about the clicked element into one setting change, with no model, no session and no server call.
//
// - Input: the request, the element's option groups (designer-model.js partOptions, the same list Options shows) and
//   each option's value now (the draft over the inherited values), for more/less.
// - Output: {kind: 'sure', change}, {kind: 'unsure', changes} (the 2 or 3 best) or {kind: 'hand_over', reason}.
// - Whole requests only: two changes in one sentence, a comparison, a mood or a picture is handed over, never half done.
// - A label that two sections share (Corner radius under Bubble and under Appearance) is sure only when the request
//   names the section.

import {PARTS, titleOf} from './designer-model.js';
import {TONES} from '../../../../components/appearance-rows/appearance-model.js';
import {FONT_KEYS} from '../../../../components/appearance/fonts.js';

/** The elements the matcher may answer alone; every other element hands every request over. An element joins once
 *  its fresh sample set passes the scoring test (designer-matcher.test.mjs). */
// Elements whose fresh sample set passed (at most 1 wrong applied change in 40). 'window' and 'composer-control'
// failed the first scoring run (2 and 3 wrong), so they hand everything over until a new fresh set passes.
export const MATCHER_ELEMENTS = new Set(['frame', 'launcher', 'header', 'header-control', 'bubble-agent',
  'bubble-user', 'composer', 'field', 'chips', 'panels']);

const STYLE_NAMES = ['flat', 'raised', 'floating', 'glass', 'glass_strong'];

/** Colour names the matcher knows, as one hex each. Every "dark X" is darker than "X", every "light X" lighter
 *  (asserted in designer-matcher.test.mjs). A typed hex stays exactly as typed. */
export const COLOUR_NAMES = {
  red: '#e53935', 'dark red': '#8b0000', 'light red': '#ff8a80',
  orange: '#fb8c00', 'dark orange': '#c25e00', 'light orange': '#ffcc80',
  yellow: '#fdd835', 'dark yellow': '#c6a700', 'light yellow': '#fff59d',
  green: '#43a047', 'dark green': '#1b5e20', 'light green': '#a5d6a7',
  teal: '#00897b', 'dark teal': '#00564d', 'light teal': '#80cbc4',
  blue: '#1e88e5', 'dark blue': '#0d47a1', 'light blue': '#90caf9',
  navy: '#1a237e', purple: '#8e24aa', 'dark purple': '#4a148c', 'light purple': '#ce93d8',
  violet: '#7e57c2', pink: '#d81b60', 'dark pink': '#880e4f', 'light pink': '#f8bbd0',
  brown: '#6d4c41', 'dark brown': '#3e2723', 'light brown': '#a1887f',
  grey: '#9e9e9e', gray: '#9e9e9e', 'dark grey': '#444444', 'dark gray': '#444444', darkgrey: '#444444', darkgray: '#444444',
  'light grey': '#e0e0e0', 'light gray': '#e0e0e0', black: '#000000', white: '#ffffff', cyan: '#00bcd4', magenta: '#d500f9',
  gold: '#ffc107', silver: '#c0c0c0', beige: '#f5f5dc', cream: '#fffdd0', mint: '#98ff98', coral: '#ff7f50',
  lavender: '#b39ddb', maroon: '#800000', olive: '#808000', turquoise: '#40e0d0', indigo: '#3f51b5',
};

// Whole requests only: these hand over at once.
const PICTURE = /\b(picture|photo|logo|drawing|draw|illustration|wallpaper|pattern|upload|image of|gradient|emoji|svg)\b/;
const MOOD = /\b(cozy|cosy|modern|playful|professional|elegant|friendly|calm|vibrant|warm|cool|fun|classy|minimal|minimalist|sleek|cute|clean|fancy|feel|vibe|mood|look nicer|nicer|prettier|pretty|ugly|better|stylish|retro|futuristic|corporate|festive|christmas|halloween|dark mode|brand|branding)\b/;
const COMPARE = /\b(like|than|same as|match|matches|matching|similar|as \w+ as|instead of)\b/;
const JOINED = /\b(and|also|plus|then|but)\b|[,;&+]/;
const NEGATION = /\b(don'?t|do not|never|not|isn'?t|doesn'?t|undo|reset|default|back to|revert|why|what|how)\b/;

const MORE = /\b(bigger|larger|more|increase|raise|rounder|thicker|wider|taller|heavier|bolder|stronger|deeper|grow|longer|higher)\b/;
const LESS = /\b(smaller|less|decrease|lower|sharper|squarer|thinner|narrower|shorter|weaker|shallower|reduce|shrink|tighter)\b/;
const ON = /\b(show|on|enable|enabled|turn on|add|with|visible|yes|allow)\b/;
const OFF = /\b(hide|off|disable|disabled|turn off|remove|no|without|hidden|stop)\b/;

// Words a person uses for an option, by the option's key (the last part of its path). Each entry: [pattern, key test].
const CONCEPTS = [
  [/\b(corners?|round(ed|er|ness)?|radius|curv\w*|sharp(er)?|squarer|square corners|pill)\b/, key => key === 'radius_px' || key === 'radius'],
  [/\bfill\b/, key => key === 'fill'],
  [/\b(background|bg)\b/, key => key === 'fill' || key === 'background' || key === 'color'],
  [/\b(text colou?r|font colou?r|ink|text to be|lettering)\b/, key => key === 'ink'],
  [/\bborder colou?r|colou?r of the border|border to be\b/, key => key === 'border_tone'],
  [/\b(shadow|elevation|depth)\b/, key => key === 'elevation'],
  [/\b(font|typeface|lettering)\b/, key => key === 'family' || key === 'font' || key === 'mono'],
  [/\b(padding|roomier|room inside)\b/, key => key === 'padding_px'],
  [/\b(opacity|opaque)\b/, key => key === 'fill_alpha'], // "transparent" is the opposite of opacity: handed over
  [/\b(blur|blurr\w*|frosted)\b/, key => key === 'blur_px'],
  [/\b(bold|bolder|weight|heavier)\b/, key => key === 'weight' || key === 'label_weight'],
  [/\b(caps|capitals|uppercase|upper case)\b/, key => key === 'uppercase'],
  [/\b(align\w*|cent(er|re)d?)\b/, key => key === 'align'],
  [/\b(border width|border thickness|thicker border|thinner border)\b/, key => key === 'border_width_px'],
  [/\b(dashed|dotted)\b|\b(solid|double) (border|line|outline)\b/, (key, option) => key === 'border_style' || (key === 'style' && option.path.includes('outline'))],
  [/\b(bigger|smaller|larger)\b/, key => key === 'size_px', 8], // "bigger icon" may mean Icon size: never sure alone
  [/\b(text size|font size|bigger text|smaller text|larger text)\b/, (key, option) => key === 'size_px' && option.path.some(part => part === 'text' || part === 'font')],
];

const GENERIC = new Set(['surface', 'appearance', 'misc', 'shape', 'the', 'and', 'of', 'more', 'settings', 'message', 'box']);
const words = text => String(text).toLowerCase().replace(/[›>:]/g, ' ').split(/[^a-z0-9]+/).filter(Boolean);
const has = (text, phrase) => new RegExp('(^|[^a-z0-9])' + phrase.replace(/[^a-z0-9]+/g, '[^a-z0-9]*') + '($|[^a-z0-9])').test(text);
const kindOf = option => option.spec?.kind;
const keyOf = option => option.path.at(-1);

/** A colour written in the request: a typed hex (kept as typed), a known name, or a tone or word the option takes. */
function colourIn(text, option, raw = text) {
  const hex = raw.match(/#(?:[0-9a-f]{3}|[0-9a-f]{6})\b/i);
  if (hex) return {light: hex[0], dark: hex[0]};
  const named = Object.keys(COLOUR_NAMES).sort((a, b) => b.length - a.length).find(name => has(text, name));
  if (named) return {light: COLOUR_NAMES[named], dark: COLOUR_NAMES[named]};
  // A tone or word the option takes ("accent", "danger", "muted"), only when no colour is named, and never one the
  // option's own name says ("accent" of Accent colour or Accent line is the option, not its value).
  const own = new Set(words([option.title, ...option.group.map(titleOf)].join(' ')));
  return [...TONES, ...(option.spec.words || [])].sort((a, b) => b.length - a.length)
    .filter(item => !words(item).some(word => own.has(word)))
    .find(item => has(text, item) || has(text, titleOf(item).toLowerCase()));
}

/** A number with its unit, read for the option (px, %, em, ms, s); undefined when none or out of range. */
function numberIn(text, option) {
  const found = [...text.matchAll(/(-?\d+(?:\.\d+)?)\s*(px|%|percent|rem|em|ms|seconds?|s)?(?![a-z0-9])/g)];
  if (found.length !== 1) return undefined;
  let value = Number(found[0][1]);
  const unit = found[0][2] || '';
  const spec = option.spec;
  const key = keyOf(option);
  if (unit === '%' || unit === 'percent') { if (spec.max <= 1) value /= 100; else if (!/_pct$/.test(key)) return undefined; }
  else if (unit === 'rem' || unit === 'em') { if (!/_em$/.test(key)) value *= 16; }
  else if (/^s/.test(unit)) { if (!/_ms$/.test(key)) return undefined; value *= 1000; }
  else if (unit === 'ms' && !/_ms$/.test(key)) return undefined;
  else if (unit === 'px' && spec.unit && spec.unit !== 'px') return undefined;
  else if (!unit && spec.max <= 1 && value > 1 && value <= 100) value /= 100;
  if (spec.min !== undefined && (value < spec.min || value > spec.max)) return undefined;
  return value;
}

/** One step up or down from the value now; undefined when there is no number now or nothing changes. */
function stepped(option, now, up) {
  // Directions that read both ways stay with the Designer: a distance from the side or from the bottom or top
  // ("lower" may mean either), and a shade (up is lighter).
  if (/^(offset_x_px|offset_y_px|shift|border_shift)$/.test(keyOf(option))) return undefined;
  const spec = option.spec.kind === 'radius' ? {min: 0, max: 64, step: 1, unit: 'px'} : option.spec;
  if (typeof now !== 'number' || !Number.isFinite(now)) return undefined;
  const step = spec.step || 1;
  const delta = spec.unit === 'px' ? Math.max(2, Math.round(Math.abs(now) * 0.5)) : Math.max(step, Math.round(((spec.max - spec.min) * 0.15) / step) * step);
  let value = up ? now + delta : now - delta;
  value = Math.min(spec.max, Math.max(spec.min, Math.round(value / step) * step));
  value = Number(value.toFixed(4));
  return value === now ? undefined : value;
}

/** The value the request gives this option, or undefined. */
function valueFor(text, option, now, raw = text) {
  const kind = kindOf(option);
  const direction = MORE.test(text) && !LESS.test(text) ? 'up' : LESS.test(text) && !MORE.test(text) ? 'down' : '';
  if (kind === 'colour') return colourIn(text, option, raw);
  if (kind === 'toggle') return OFF.test(text) ? (ON.test(text.replace(/\bturn off\b/g, ' ')) ? undefined : false) : /\d/.test(text) ? undefined : true;
  if (kind === 'select' || kind === 'style') {
    const keys = kind === 'style' ? STYLE_NAMES : option.spec.options.map(([value]) => value);
    const found = keys.filter(value => has(text, String(value)) || has(text, titleOf(value).toLowerCase()));
    // The longest name wins ("glass strong" over "glass"); two unrelated names are no answer.
    found.sort((a, b) => String(b).length - String(a).length);
    if (!found.length || found.slice(1).some(other => !String(found[0]).includes(String(other)))) return undefined;
    return found[0];
  }
  if (kind === 'radius' && /\b(pill|capsule|fully round(ed)?)\b/.test(text)) return 'pill';
  if (kind === 'radius' || keyOf(option) === 'radius_px') {
    if (/\bsquare( corners)?\b|\bno (rounded )?corners\b|\bno rounding\b/.test(text)) return 0;
  }
  if (kind === 'number' || kind === 'radius' || kind === 'box') {
    const spec = kind === 'number' ? option.spec : {min: option.spec.min ?? 0, max: option.spec.max ?? 64, step: 1, unit: 'px'};
    const typed = numberIn(text, {...option, spec});
    if (typed !== undefined) return typed;
    if (direction && !/\d/.test(text)) return stepped({...option, spec}, Array.isArray(now) ? undefined : now, direction === 'up');
  }
  return undefined;
}

/** How strongly the request names this option (0: not at all). `labels` counts each label in the element, so a
 *  sub-heading counts against an option only where it is what tells two same-named options apart. */
function nameScore(text, option, group, labels, own) {
  let score = 0;
  const key = keyOf(option);
  const label = words(option.title).filter(word => !GENERIC.has(word));
  if (label.length && label.every(word => hasWord(text, word))) score = 7 + 3 * label.length;
  else score = Math.max(0, ...CONCEPTS.filter(([pattern, test]) => pattern.test(text) && test(key, option)).map(([, , weight = 10]) => weight));
  if (!score) return 0;
  // Where it sits: words of its sub-heading (Outline, Badge, Accent line) and of its section that the request names.
  const under = option.group.slice((group.prefix || []).length).filter(part => !GENERIC.has(part) && !/^(user|agent|common)$/.test(part));
  const shared = labels.get(option.title.toLowerCase()) > 1;
  for (const part of under) {
    if (words(titleOf(part)).some(word => !GENERIC.has(word) && (hasWord(text, word) || (ALIKE[word] || []).some(other => hasWord(text, other))))) score += 3;
    else if (shared) score -= 6;
  }
  if (sectionNamed(text, group.title, own)) score += 4;
  return score;
}

// Headings that mean the same to a person: "text size" names Font › Size as much as Text › Size.
const ALIKE = {font: ['text'], text: ['font']};
const hasWord = (text, word) => has(text, word) || has(text, word.replace(/our$/, 'or')) || has(text, word.replace(/s$/, '')) || has(text, word + 's');
// The element's own name ("card" of Chat card, "send" of the Send button) names no section.
const sectionWords = (section, own = new Set()) => words(section).filter(word => !GENERIC.has(word) && word.length > 2 && !own.has(word.replace(/s$/, '')));
const sectionNamed = (text, section, own) => sectionWords(section, own).some(word => hasWord(text, word));

/** The whole request is one change the rules can read, or the reason it is not. */
function refusal(text) {
  if (!text) return 'empty';
  if (PICTURE.test(text)) return 'picture';
  if (MOOD.test(text)) return 'mood';
  if (COMPARE.test(text.replace(/\b(i'?d|i would|would) like\b/g, ' ').replace(/\bthan (now|it is|before|that)\b/g, ' '))) return 'comparison';
  if (NEGATION.test(text) || /\?$/.test(text)) return 'not one change';
  // The matcher writes the Common layer only: a request for one layout goes to the Designer.
  if (/\b(mobile|phones?|desktop|tablets?|laptops?|(small|wide|big|narrow) screens?)\b/.test(text)) return 'one layout';
  // Transparency is the opposite of the fill-opacity setting: such a request goes to the Designer.
  if (/\b(transparent|transparency|translucent|see[- ]?through)\b/.test(text)) return 'transparency';
  // "dark grey": one colour; "black and white", "top and bottom" and the like are two of something: hand over.
  if (JOINED.test(text.replace(/\b\d+(\.\d+)?\s*,\s*\d/g, ' '))) return 'two changes';
  return '';
}

/**
 * Matches one request against the clicked element's options.
 * @param {string} request  what the person typed
 * @param {object} element
 * @param {string} element.part   the clicked part (designer-model PARTS id)
 * @param {Array} element.groups  partOptions(part, …): [{title, options}]
 * @param {(option: object) => *} element.now  the option's value now in the Common layer (draft over inherited)
 */
export function matchRequest(request, {part, sub = '', groups, now = () => undefined}) {
  const text = String(request || '').toLowerCase().replace(/\s+/g, ' ').trim().replace(/[.!]+$/, '');
  if (!MATCHER_ELEMENTS.has(part)) return {kind: 'hand_over', reason: 'element'};
  const reason = refusal(text);
  if (reason) return {kind: 'hand_over', reason};
  const own = new Set(words((PARTS[part]?.title || '') + ' ' + (sub ? titleOf(sub) : '')).map(word => word.replace(/s$/, '')));
  const candidates = [];
  const labels = new Map();
  for (const group of groups || []) for (const option of group.options) labels.set(option.title.toLowerCase(), (labels.get(option.title.toLowerCase()) || 0) + 1);
  // The element's own name is no value: "message box" is not the bar shape "box".
  const values = text.replace(/\bmessage (box|field)\b/g, ' ');
  for (const group of groups || []) {
    for (const option of group.options) {
      if (option.elsewhere || ['slots', 'image', 'art', 'json', 'text', 'readonly'].includes(kindOf(option))) continue;
      const value = valueFor(values, option, now(option), String(request));
      if (value === undefined) continue;
      let score = nameScore(text, option, group, labels, own);
      const byValue = !score;
      // Named by its value alone: a choice word ("dashed", "glass") a little, a bare colour less (Fill first).
      if (!score && ['select', 'style'].includes(kindOf(option))) score = 4 + (sectionNamed(text, group.title, own) ? 4 : 0);
      if (!score && kindOf(option) === 'colour') score = ['fill', 'color'].includes(keyOf(option)) ? 2 : 1;
      if (score <= 0) continue;
      candidates.push({option, section: group.title, value, score, byValue});
    }
  }
  // A choice word only one option takes names that option as well as its label would.
  // A choice named only by its value is sure only in a short request with no placement or motion verb: "enter makes a
  // new line" is not Border "line", "slide up from the bottom" is not Position "bottom".
  const plain = words(text).length <= 4 && !/\b(move|moves|moving|slide|slides|sliding|put|place|placed|drag|from|to the)\b/.test(text);
  const headings = new Set([...own, ...(groups || []).flatMap(group => [...words(group.title),
    ...group.options.flatMap(option => [...words(option.title), ...option.group.flatMap(part => words(titleOf(part)))])])]);
  // A value word that is also a word of an option's title or sub-heading ("line", "outline", "box") gets no boost. Such
  // a candidate still counts as a rival at its boosted score, so withholding its boost never makes another candidate
  // sure that was not sure before.
  const sections = new Set([...own, ...(groups || []).flatMap(group => words(group.title))]);
  for (const item of candidates) {
    item.rival = item.score;
    if (!plain || !item.byValue || ['family', 'font', 'mono'].includes(keyOf(item.option)) || !['select', 'style'].includes(kindOf(item.option))
      || candidates.some(other => other !== item && JSON.stringify(other.value) === JSON.stringify(item.value))) continue;
    if (!sections.has(String(item.value).replace(/s$/, ''))) item.rival += 6;
    if (!words(String(item.value)).some(word => headings.has(word) || headings.has(word.replace(/s$/, '')))) item.score += 6;
  }
  if (!candidates.length) return {kind: 'hand_over', reason: 'no candidate'};
  // A colour and a number both named strongly ("blue with 12px corners"): two changes in one sentence.
  const strong = new Set(candidates.filter(item => item.score >= 10).map(item => typeof item.value));
  if (strong.has('object') && strong.has('number')) return {kind: 'hand_over', reason: 'two changes'};
  candidates.sort((a, b) => b.score - a.score);
  const [top, next] = candidates;
  const label = item => item.option.title.toLowerCase();
  // The same label under another section: only sure when the request names this section.
  const twin = candidates.some(item => item !== top && label(item) === label(top) && item.section !== top.section);
  // Never sure alone when the request holds a tone word (accent, muted, ...) or one of the option's own value words: it may name the setting or its value,
  // and a tone or a colour beside one may mean either. Nor when a colour goes to an option whose own name holds a
  // tone ("Accent colour", "Accent line"). These show chips or hand over (audit of release 470193d9).
  const toneWords = new Set(TONES.flatMap(words));
  // Also any candidate option's own value words (inherit, auto, theme, muted, ...): beside a colour it may mean either.
  const ownWords = new Set(candidates.flatMap(item => (item.option.spec.words || []).flatMap(words)));
  // A request that names a colour (a name or a hex) never applies a setting that is not a colour alone.
  const namesColour = /#(?:[0-9a-f]{3}|[0-9a-f]{6})\b/i.test(text) || Object.keys(COLOUR_NAMES).some(name => has(text, name));
  const offColour = namesColour && typeof top.value !== 'object';
  const toned = offColour || words(text).some(word => toneWords.has(word) || ownWords.has(word))
    || (typeof top.value === 'object' && [top.option.title, ...top.option.group.map(titleOf)].some(name => words(name).some(word => toneWords.has(word))));
  const rival = Math.max(0, ...candidates.filter(item => item !== top).map(item => Math.max(item.score, item.rival ?? item.score)));
  const clear = !toned && top.score >= 10 && rival <= top.score - 3 && (!twin || sectionNamed(text, top.section, own));
  const changes = candidates.slice(0, 3).map(item => changeOf(item, candidates));
  return clear ? {kind: 'sure', change: changes[0], scores: candidates.slice(0, 3).map(item => item.score)}
    : {kind: 'unsure', changes, scores: candidates.slice(0, 3).map(item => item.score)};
}

/** A candidate as a change: the merge patch over the draft, the option's plain name and what it is set to. */
function changeOf({option, section, value}, candidates) {
  const patch = {};
  let node = patch;
  for (const key of [option.component, 'common', ...option.path.slice(0, -1)]) node = node[key] = {};
  node[option.path.at(-1)] = value;
  const shared = candidates.filter(item => item.option.title === option.title).length > 1;
  const name = option.title + (shared ? ' (' + section + ')' : '');
  const shown = typeof value === 'object' ? value.light : typeof value === 'boolean' ? (value ? 'on' : 'off') : typeof value === 'string' ? titleOf(value) : String(value);
  return {id: option.id, option, value, patch, name, summary: name + ': ' + shown + '.'};
}
