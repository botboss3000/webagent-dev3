// A specimen card for the Components page: every shared surface style painted by the appearance
// resolver, as a pill and on the composer, header and message bubble shapes, beside the coded
// default each part falls back to and the fill, border and elevation knobs a style can carry.
// A playground at the top turns those levers by hand and shows the config they make.

import { applySurface, loadSharedStyles, resolveSurface } from '../../../components/appearance/appearance.js';
import { BORDERS, ELEVATIONS, TONES, createSurfaceLevers } from '../../../components/control-popover-panel/control-popover-panel.js';
import { icon } from '../../../components/icon/icon.js';

// The coded defaults each chat part falls back to with no config; kept in step with
// composer.js (BAR_DEFAULT, CONTROL_DEFAULT), header.js (CONTROL_DEFAULT) and bubble.js.
const SHAPE_DEFAULTS = {
  composer: { style: 'plain', fill: 'page', ink: 'theme' },
  header: { style: 'plain', fill: 'page', ink: 'theme', radius_px: 'pill' },
  bubble: { style: 'plain', fill: null, ink: 'theme' },
};


// A small caption naming what one group of pills or shapes shows.
function caption(text) {
  const label = document.createElement('span');
  label.className = 'g-surface-label';
  label.textContent = text;
  return label;
}

// One of the three shapes a style is shown on, merged over that part's coded default.
function shape(kind, surface, pending) {
  const element = document.createElement('div');
  element.className = `g-surface-shape g-surface-${kind}`;
  if (kind === 'composer') {
    const placeholder = document.createElement('span');
    placeholder.className = 'g-surface-placeholder';
    placeholder.textContent = 'Message';
    element.append(placeholder);
    for (const name of ['plus', 'send']) {
      const button = document.createElement('span');
      button.className = 'g-surface-button';
      button.innerHTML = icon(name, 16);
      element.append(button);
    }
  } else if (kind === 'header') {
    element.innerHTML = icon('plus', 16);
  } else {
    element.textContent = 'A message';
  }
  pending.push([element, { ...SHAPE_DEFAULTS[kind], ...surface }]);
  return element;
}

// One labelled row: a style name beside the composer, header and bubble painted in that style.
function row(name, surface, pending) {
  const line = document.createElement('div');
  line.className = 'g-surface-row';
  const label = document.createElement('span');
  label.className = 'g-surface-name';
  label.textContent = name;
  const shapes = document.createElement('div');
  shapes.className = 'g-surface-shapes';
  for (const kind of ['composer', 'header', 'bubble']) shapes.append(shape(kind, surface, pending));
  line.append(label, shapes);
  return line;
}

// A pill painted with one surface spec; `knob` marks the fill, border and elevation pills.
function pill(text, surface, pending, knob = false) {
  const element = document.createElement('span');
  element.className = knob ? 'g-surface-pill g-surface-knob' : 'g-surface-pill';
  element.textContent = text;
  pending.push([element, surface]);
  return element;
}

// The interactive playground: the shared surface levers (control-popover-panel), painted live
// on the three shapes, with the matching config JSON underneath.
function playground(styles) {
  const group = document.createElement('div');
  group.className = 'g-surface-group g-surface-play';
  group.append(caption('Playground: move a lever and watch the shapes change'));

  const shapes = document.createElement('div');
  shapes.className = 'g-surface-shapes g-surface-play-shapes';
  const elements = [];
  for (const kind of ['composer', 'header', 'bubble']) shapes.append(shape(kind, {}, elements));

  const json = document.createElement('pre');
  json.className = 'g-surface-json';

  // Repaints the three shapes and the JSON from the spec the levers describe.
  const paint = (spec) => {
    for (const [element, defaults] of elements) {
      applySurface(element, resolveSurface({ ...defaults, ...spec }, styles));
    }
    json.textContent = JSON.stringify(spec, (key, value) => (value === null ? undefined : value), 2);
  };
  const levers = createSurfaceLevers({ styles, onChange: paint });

  group.append(levers.element, shapes, json);
  paint(levers.spec());
  return group;
}

// Fills the card once the shared recipes are read: the playground, recipe pills, shape rows, then the knobs.
async function fill(body) {
  const styles = await loadSharedStyles();
  const names = Object.keys(styles);
  const pending = [];
  const stage = document.createElement('div');
  stage.className = 'g-surface-stage';

  const recipes = document.createElement('div');
  recipes.className = 'g-surface-group';
  recipes.append(caption('Shared recipes, painted on a pill'));
  const recipePills = document.createElement('div');
  recipePills.className = 'g-surface-shapes';
  if (!names.length) {
    const note = document.createElement('p');
    note.className = 'card-note';
    note.textContent = 'No shared styles could be read.';
    recipePills.append(note);
  }
  for (const name of names) recipePills.append(pill(name, { style: name }, pending));
  recipes.append(recipePills);

  const matrix = document.createElement('div');
  matrix.className = 'g-surface-group';
  matrix.append(caption('Each style on the composer bar, a header control and a message bubble'));
  const rows = document.createElement('div');
  rows.className = 'g-surface-matrix';
  rows.append(row('unconfigured', {}, pending));
  for (const name of names) rows.append(row(name, { style: name }, pending));
  matrix.append(rows);

  const knobs = document.createElement('div');
  knobs.className = 'g-surface-group';
  knobs.append(caption('Fill tones, borders and elevation, on top of a style'));
  const knobPills = document.createElement('div');
  knobPills.className = 'g-surface-shapes';
  for (const tone of TONES) knobPills.append(pill(tone, { style: 'flat', fill: tone, ink: 'auto' }, pending, true));
  for (const border of BORDERS) knobPills.append(pill(border, { style: 'flat', fill: 'page', border, ink: 'auto' }, pending, true));
  for (const level of ELEVATIONS) {
    knobPills.append(pill(`elevation ${level}`, { style: 'flat', fill: 'page', elevation: level, ink: 'auto' }, pending, true));
  }
  knobs.append(knobPills);

  stage.append(playground(styles), recipes, matrix, knobs);
  body.replaceChildren(stage);
  // Painted after it is attached, so `auto` ink can read the theme colours behind the fill.
  for (const [element, surface] of pending) applySurface(element, resolveSurface(surface, styles));
}

/* The card the Components page puts first in its chat controls category. */
export function surfaceStylesCard() {
  const article = document.createElement('article');
  article.className = 'card gallery-card';
  article.dataset.component = 'surface-styles';
  const head = document.createElement('div');
  head.className = 'card-head';
  const title = document.createElement('h2');
  title.className = 'card-title';
  title.textContent = 'Surface styles';
  const file = document.createElement('span');
  file.className = 'badge badge-count';
  file.textContent = 'config/web/styles.json';
  head.append(title, file);
  const summary = document.createElement('p');
  summary.className = 'card-hint';
  summary.textContent = 'Start from a recipe and move the fill, blur, border and elevation levers to watch the composer, header and bubble change, then compare every shared recipe and the coded defaults.';
  const body = document.createElement('div');
  body.className = 'gallery-body';
  article.append(head, summary, body);
  void fill(body);
  return article;
}
