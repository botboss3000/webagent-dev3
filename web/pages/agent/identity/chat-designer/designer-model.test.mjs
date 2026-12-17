import test from 'node:test';
import assert from 'node:assert/strict';
import {componentOptions, partOptions, rowsOf, tick, setRowValue, resetRow, themeOptions, parseRadius, freeValue,
  colourChoice, partTemplates, partSlice, applyTemplate, clearPart, templateOf, partIsBlank, parseSpaces, chatTemplateOf,
  asPartSources} from './designer-model.js';
import {draftEffective} from '../../../../components/appearance-rows/appearance-model.js';

// The server sends each layer resolved: the app's Common values with that layout's on top.
const layer = tree => ({common: tree, desktop: tree, mobile: tree, widget: tree});
const INHERITED = {components: {
  'bubble.user': layer({user: {surface: {fill: 'tint_strong', style: 'raised'}, max_width_pct: 80, tail: false, text: {font: null, size_px: null}}}),
  composer: {...layer({surface: {border: 'hairline'}, motion: {duration_ms: 360}, idle: {rows: {1: {left: []}}}, buttons: {radius_px: null}}),
    widget: {surface: {border: 'hairline'}, motion: {duration_ms: 200}, buttons: {radius_px: null}}},
  controls: layer({controls: {send: {icon: 'arrow'}, input: {placeholder: 'Message', font_size_px: 15}}}),
  appearance: layer({appearance: {composer: {}, theme: {accent: null}}}),
  theme: layer({theme: {colour: null, font: {family: null, scale: 1}}}),
}};
const fill = () => componentOptions('bubble.user', INHERITED).find(option => option.path.join('.') === 'user.surface.fill');

test('every surface key is an option, with the app keys around it', () => {
  const paths = componentOptions('bubble.user', INHERITED).map(option => option.path.join('.'));
  for (const key of ['fill', 'style', 'border_width_px', 'border_style', 'shadows', 'backdrop.blur_px', 'outline.width_px', 'radius_px'])
    assert.ok(paths.includes('user.surface.' + key), key);
  assert.ok(paths.includes('user.max_width_pct'));
  assert.ok(paths.includes('user.text.size_px'));
  assert.equal(componentOptions('bubble.user', INHERITED).find(option => option.path.at(-1) === 'size_px').spec.kind, 'number');
});

test('row layouts are one slots option each; keys only a layout has come in', () => {
  const options = componentOptions('composer', INHERITED);
  const paths = options.map(option => option.path.join('.'));
  assert.equal(options.find(option => option.path.join('.') === 'idle.rows').spec.kind, 'slots');
  assert.ok(!paths.some(path => path.startsWith('idle.rows.')));
  assert.ok(paths.includes('motion.duration_ms'));
});

test('a template\'s keys become options, and padding takes two numbers', () => {
  const extra = {chips: {common: {chips: {surface: {fill: 'accent'}}}}, controls: {common: {controls: {send: {surface: {radius_px: 4}}}}}};
  const chips = componentOptions('chips', {components: {chips: layer({chips: {font: null}})}}, [extra]).map(option => option.path.join('.'));
  assert.ok(chips.includes('chips.surface.fill'));
  const send = componentOptions('controls', INHERITED, [extra]).map(option => option.path.join('.'));
  assert.ok(send.includes('controls.send.surface.radius_px'));
  assert.ok(send.includes('controls.input.surface.fill'), 'every control takes a surface');
  const padding = componentOptions('bubble.user', INHERITED).find(option => option.path.join('.') === 'user.surface.padding_px');
  assert.equal(padding.spec.kind, 'box');
  assert.deepEqual(parseSpaces('10 14', padding.spec), [10, 14]);
  assert.throws(() => parseSpaces('1 2 3', padding.spec));
});

test('the whole-chat template the draft matches', () => {
  const templates = [{id: 'night', overlay: {chips: {common: {chips: {font: 'inter'}}}}}];
  assert.equal(chatTemplateOf({}, templates), 'default');
  assert.equal(chatTemplateOf({chips: {common: {chips: {font: 'inter', surface: {}}}}}, templates), 'night');
  assert.equal(chatTemplateOf({chips: {common: {chips: {font: 'serif'}}}}, templates), 'custom');
  const sources = asPartSources([{id: 'night', name: 'Night', description: '', overlay: {}}], [{id: 'glass', patch: {}}]);
  assert.deepEqual(sources.map(source => source.id), ['template:night', 'glass']);
});

test('appearance groups come from the validator, and only shape differs per layout', () => {
  const options = componentOptions('appearance', INHERITED);
  const shift = options.find(option => option.path.join('.') === 'appearance.composer.tone.shift');
  const radius = options.find(option => option.path.join('.') === 'appearance.composer.shape.radius_px');
  assert.equal(shift.commonOnly, true);
  assert.equal(radius.commonOnly, false);
  assert.ok(options.some(option => option.path.join('.') === 'appearance.composer_controls.send.color'));
  assert.ok(options.some(option => option.path.join('.') === 'appearance.theme.states.hover.shift'));
});

test('a clicked control shows its own options and the shared ones', () => {
  const groups = partOptions('composer-control', INHERITED, 'send');
  assert.deepEqual(groups.map(group => group.title), ['Send button', 'Buttons', 'Appearance: Composer controls']);
  assert.ok(groups[0].options.every(option => option.path[1] === 'send'));
  assert.equal(partOptions('composer-control', INHERITED, '').length, 2);
});

test('the theme panel groups the appearance theme and the older theme block', () => {
  const titles = themeOptions(INHERITED).map(group => group.title);
  assert.deepEqual(titles, ['Colour', 'Font', 'Shape', 'States', 'More theme settings']);
});

test('one Common row until a layout is ticked; the ticked layout gets a row of its own on top', () => {
  const option = fill();
  const draft = {};
  const effective = () => draftEffective(INHERITED, draft);
  let rows = rowsOf(option, draft, effective());
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0].layers, ['desktop', 'mobile', 'widget']);
  const memory = new Map();
  memory.set(option.id, tick(option, rows, 0, 'mobile', true, draft, effective()));
  rows = rowsOf(option, draft, effective(), memory);
  assert.deepEqual(rows.map(row => [row.kind, row.layers]), [['split', ['mobile']], ['common', ['desktop', 'widget']]]);
  assert.equal(draft['bubble.user'].mobile.user.surface.fill, 'tint_strong');
  setRowValue(option, rows[0], 'accent', draft);
  setRowValue(option, rows[1], 'tint', draft);
  assert.equal(draft['bubble.user'].common.user.surface.fill, 'tint');
  assert.equal(draft['bubble.user'].mobile.user.surface.fill, 'accent');
});

test('a split row with the same value as another stays apart while remembered', () => {
  const option = fill();
  const draft = {};
  const memory = new Map();
  const effective = () => draftEffective(INHERITED, draft);
  memory.set(option.id, tick(option, rowsOf(option, draft, effective(), memory), 0, 'mobile', true, draft, effective()));
  memory.set(option.id, tick(option, rowsOf(option, draft, effective(), memory), 1, 'widget', true, draft, effective()));
  const rows = rowsOf(option, draft, effective(), memory);
  assert.deepEqual(rows.map(row => row.layers), [['widget'], ['mobile'], ['desktop']]);
  // Without the memory, equal values read back as one row.
  assert.deepEqual(rowsOf(option, draft, effective()).map(row => row.layers), [['mobile', 'widget'], ['desktop']]);
});

test('ticking a layout on a split row moves it in; unticking sends it back to Common', () => {
  const option = fill();
  const draft = {'bubble.user': {mobile: {user: {surface: {fill: 'accent'}}}}};
  const memory = new Map();
  const effective = () => draftEffective(INHERITED, draft);
  memory.set(option.id, tick(option, rowsOf(option, draft, effective(), memory), 0, 'desktop', true, draft, effective()));
  let rows = rowsOf(option, draft, effective(), memory);
  assert.deepEqual(rows.map(row => row.layers), [['mobile', 'desktop'], ['widget']]);
  assert.equal(draft['bubble.user'].desktop.user.surface.fill, 'accent');
  memory.set(option.id, tick(option, rows, 0, 'mobile', false, draft, effective()));
  rows = rowsOf(option, draft, effective(), memory);
  assert.deepEqual(rows.map(row => row.layers), [['desktop'], ['mobile', 'widget']]);
  assert.equal(draft['bubble.user'].mobile, undefined);
});

test('ticking Common on a split row gives every layout that value', () => {
  const option = fill();
  const draft = {'bubble.user': {mobile: {user: {surface: {fill: 'accent'}}}, desktop: {user: {surface: {fill: 'page'}}}}};
  const effective = () => draftEffective(INHERITED, draft);
  const rows = rowsOf(option, draft, effective());
  const index = rows.findIndex(row => row.layers.includes('mobile'));
  assert.deepEqual(tick(option, rows, index, 'common', true, draft, effective()), []);
  assert.deepEqual(draft, {'bubble.user': {common: {user: {surface: {fill: 'accent'}}}}});
});

test('resetting a row clears only the agent value', () => {
  const option = fill();
  const draft = {'bubble.user': {common: {user: {surface: {fill: 'accent'}}}}};
  resetRow(option, rowsOf(option, draft, draftEffective(INHERITED, draft))[0], draft);
  assert.deepEqual(draft, {});
});

test('values: radius words, free text and colours', () => {
  assert.equal(parseRadius('pill'), 'pill');
  assert.deepEqual(parseRadius('4 4 12 12'), [4, 4, 12, 12]);
  assert.throws(() => parseRadius('99'));
  assert.equal(freeValue('12'), 12);
  assert.equal(freeValue('false'), false);
  assert.equal(freeValue('Hi'), 'Hi');
  assert.deepEqual(colourChoice({light: '#fff', dark: '#000'}), {mode: 'pair', light: '#fff', dark: '#000'});
  assert.deepEqual(colourChoice({$none: true}), {mode: 'none'});
  assert.deepEqual(colourChoice('accent'), {mode: 'word', word: 'accent'});
});

const LOOKS = [
  {id: 'glass', label: 'Frosted glass', patch: {styles: {look_glass: {fill_alpha: 0.55}, unused: {border: 'line'}},
    composer: {common: {surface: {style: 'look_glass'}}},
    header: {common: {controls: {sidebar: {surface: {style: 'look_glass'}}}}},
    'bubble.user': {common: {user: {surface: {fill: 'accent_soft'}}}}}},
  {id: 'night', label: 'Night', patch: {'bubble.user': {common: {user: {surface: {fill: 'accent'}}}, mobile: {user: {max_width_pct: 90}}}}},
  {id: 'soft', label: 'Soft panels', patch: {appearance: {common: {appearance: {composer: {tone: {shift: 0.06}}, misc: {tone: {shift: 0.04}}}}}}},
];

test('a part offers the looks that paint it, cut to that part with the styles they name', () => {
  const composer = partTemplates('composer', LOOKS);
  assert.deepEqual(composer.map(template => template.id), ['glass', 'soft']);
  assert.deepEqual(composer[0].patch, {composer: {common: {surface: {style: 'look_glass'}}}, styles: {look_glass: {fill_alpha: 0.55}}});
  assert.deepEqual(composer[1].patch, {appearance: {common: {appearance: {composer: {tone: {shift: 0.06}}}}}});
  assert.deepEqual(partTemplates('bubble-user', LOOKS).map(template => template.id), ['glass', 'night']);
  assert.deepEqual(partTemplates('header-control', LOOKS, 'sidebar').map(template => template.id), ['glass']);
  assert.deepEqual(partTemplates('header-control', LOOKS, 'stop'), []);
  assert.deepEqual(partSlice(LOOKS[1].patch, 'composer'), {});
});

test('picking a template replaces only that part, and the part reads back as that template', () => {
  const templates = partTemplates('bubble-user', LOOKS);
  const draft = {'bubble.user': {common: {user: {tail: true}}}, composer: {common: {surface: {fill: 'tint'}}}};
  assert.equal(templateOf(draft, 'bubble-user', templates), 'custom');
  applyTemplate(draft, 'bubble-user', templates[1]);
  assert.deepEqual(draft, {'bubble.user': {common: {user: {surface: {fill: 'accent'}}}, mobile: {user: {max_width_pct: 90}}},
    composer: {common: {surface: {fill: 'tint'}}}});
  assert.equal(templateOf(draft, 'bubble-user', templates), 'night');
  draft['bubble.user'].common.user.surface.ink = 'auto';
  assert.equal(templateOf(draft, 'bubble-user', templates), 'custom');
  clearPart(draft, 'bubble-user');
  assert.ok(partIsBlank(draft, 'bubble-user'));
  assert.equal(templateOf(draft, 'bubble-user', templates), 'default');
  assert.deepEqual(draft, {composer: {common: {surface: {fill: 'tint'}}}});
  applyTemplate(draft, 'composer', partTemplates('composer', LOOKS)[0]);
  assert.equal(draft.styles.look_glass.fill_alpha, 0.55);
  assert.equal(templateOf(draft, 'composer', partTemplates('composer', LOOKS)), 'glass');
});
