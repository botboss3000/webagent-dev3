import test from 'node:test';
import assert from 'node:assert/strict';
import {COMPONENTS, collectLeaves, colourOf, countOverrides, createRevisionQueue, deletePatch, describeValue, makePair,
  mergePatch, nest, parseBox, patchFor, pickerHex, styleLeaves, styleNameProblem} from './appearance-model.js';

const userBase = {user: {max_width_pct: 80, surface: {fill: 'tint_strong', style: 'raised'}}};
const leaf = (leaves, id) => leaves.find(item => item.id === id);

test('every component the page lists has a title and a hint', () => {
  assert.deepEqual(COMPONENTS.map(c => c.id), ['theme', 'composer', 'controls', 'bubble.user', 'bubble.agent', 'header', 'frame',
    'widget.window', 'widget.launcher']);
  assert.ok(COMPONENTS.every(c => c.title && c.hint));
});

test('inherited, own and none are three different states', () => {
  const own = {user: {surface: {fill: makePair('#2563eb', '#1c1c1c'), ink: {$none: true}}}};
  const leaves = collectLeaves(userBase, own, userBase);
  assert.equal(leaf(leaves, 'user.max_width_pct').state, 'inherited');
  assert.equal(leaf(leaves, 'user.surface.fill').state, 'own');
  assert.equal(leaf(leaves, 'user.surface.ink').state, 'none');
  // The app's own null (paint nothing) is an inherited value, not an override.
  const quiet = collectLeaves({agent: {surface: {fill: null}}}, undefined, {agent: {surface: {fill: null}}});
  assert.equal(leaf(quiet, 'agent.surface.fill').state, 'inherited');
  assert.equal(leaf(quiet, 'agent.surface.fill').inherited, null);
  assert.equal(describeValue(null), 'none');
  assert.equal(describeValue(undefined), 'not set');
  assert.equal(describeValue(makePair('#fff', '#000')), 'light #fff / dark #000');
});

test('a surface offers every key the server accepts, even ones the app does not set', () => {
  const leaves = collectLeaves(userBase, undefined, userBase);
  const ids = leaves.filter(item => item.id.startsWith('user.surface.')).map(item => item.key);
  for (const key of ['style', 'fill', 'fill_alpha', 'border', 'elevation', 'ink', 'radius_px', 'margin_px', 'blur_px', 'saturate']) {
    assert.ok(ids.includes(key), key);
  }
  assert.equal(leaf(leaves, 'user.surface.fill_alpha').inherited, undefined);
  assert.deepEqual([leaf(leaves, 'user.surface.fill_alpha').spec.min, leaf(leaves, 'user.surface.fill_alpha').spec.max], [0, 1]);
  assert.equal(leaf(leaves, 'user.surface.elevation').spec.max, 4);
  assert.equal(leaf(leaves, 'user.surface.backdrop.blur_px').spec.max, 64);
  assert.equal(leaf(leaves, 'user.surface.fill').noneAllowed, true);
  assert.equal(leaf(leaves, 'user.max_width_pct').noneAllowed, false);
  assert.equal(leaf(leaves, 'user.max_width_pct').spec.max, 100);
});

test('leaf kinds follow the key and the app value', () => {
  const window = {window: {background: null, radius: null, theme: null, width: 440, movable: true}};
  const leaves = collectLeaves(window, undefined, window);
  assert.equal(leaf(leaves, 'window.background').spec.kind, 'colour');
  assert.equal(leaf(leaves, 'window.background').noneAllowed, true); // the app's value is null
  assert.equal(leaf(leaves, 'window.theme').spec.kind, 'select');
  assert.equal(leaf(leaves, 'window.radius').spec.kind, 'number');
  assert.equal(leaf(leaves, 'window.width').spec.kind, 'number');
  assert.equal(leaf(leaves, 'window.movable').spec.kind, 'toggle');
  const input = {controls: {input: {placeholder: 'Send a message', enter_behavior: 'auto', rows: 1}}};
  assert.equal(leaf(collectLeaves(input, undefined, input), 'controls.input.enter_behavior').spec.kind, 'select');
  assert.equal(leaf(collectLeaves(input, undefined, input), 'controls.input.placeholder').spec.kind, 'text');
});

test('a whole group set to none is one row', () => {
  const base = {controls: {more: {surface: {fill: 'tint'}}}};
  const leaves = collectLeaves(base, {controls: {more: {surface: {$none: true}}}}, base);
  const whole = leaf(leaves, 'controls.more.surface');
  assert.equal(whole.state, 'none');
  assert.equal(whole.spec.kind, 'whole');
  assert.equal(leaves.some(item => item.id.startsWith('controls.more.surface.')), false);
});

test('a Common override shows through on another layer', () => {
  const mobile = collectLeaves(userBase, undefined, {user: {...userBase.user, max_width_pct: 70}});
  const row = leaf(mobile, 'user.max_width_pct');
  assert.equal(row.state, 'inherited');
  assert.equal(row.inherited, 80);
  assert.equal(row.effective, 70);
});

test('setting writes the value, none writes {$none}, delete writes null and drops empty shells', () => {
  const overlay = {'bubble.user': {common: {user: {surface: {fill: makePair('#111111', '#eeeeee')}}}}, composer: {common: {surface: {padding_px: 4, height_px: 40}}}};
  const path = ['bubble.user', 'common', 'user', 'surface', 'fill'];
  assert.deepEqual(patchFor(overlay, path, {set: 'accent'}), {'bubble.user': {common: {user: {surface: {fill: 'accent'}}}}});
  assert.deepEqual(patchFor(overlay, path, {none: true}), {'bubble.user': {common: {user: {surface: {fill: {$none: true}}}}}});
  // The only key of its parents: the whole branch goes, so no `{surface: {}}` is left behind.
  assert.deepEqual(patchFor(overlay, path, {unset: true}), {'bubble.user': null});
  // A sibling keeps the parent.
  assert.deepEqual(patchFor(overlay, ['composer', 'common', 'surface', 'padding_px'], {unset: true}),
    {composer: {common: {surface: {padding_px: null}}}});
  // null is only ever a delete, never a stored value.
  assert.equal(JSON.stringify(patchFor(overlay, path, {set: 'accent'})).includes('null'), false);
});

test('mergePatch matches the server: null deletes, objects merge', () => {
  const before = {a: {b: 1, c: 2}, d: 3};
  assert.deepEqual(mergePatch(before, {a: {b: null}, e: {f: 1}}), {a: {c: 2}, d: 3, e: {f: 1}});
  assert.deepEqual(mergePatch(before, nest(['a', 'c'], 9)), {a: {b: 1, c: 9}, d: 3});
});

test('colours: tone, pair, literal and none are told apart; pickers take #rrggbb only', () => {
  assert.deepEqual(colourOf('tint'), {mode: 'tone', tone: 'tint'});
  assert.equal(colourOf(makePair('#fff', '#000')).mode, 'pair');
  assert.equal(colourOf('#4f46e5').mode, 'pair');
  assert.equal(colourOf({$none: true}).mode, 'none');
  assert.equal(colourOf(null).mode, 'unset');
  assert.equal(pickerHex('#abc'), '#aabbcc');
  assert.equal(pickerHex('#112233ff'), '#112233');
  assert.equal(pickerHex('rgb(1,2,3)'), null);
  // A pair is always both sides; the editor never builds a bare literal.
  assert.deepEqual(Object.keys(makePair('#ffffff', '#000000')).sort(), ['dark', 'light']);
});

test('margin text: one number or four, in range', () => {
  assert.equal(parseBox('12'), 12);
  assert.deepEqual(parseBox('0, 12 12 12'), [0, 12, 12, 12]);
  assert.throws(() => parseBox('1 2'), /one number or four/);
  assert.throws(() => parseBox('99'), /from 0 to 64/);
});

test('style names follow the server rule', () => {
  assert.equal(styleNameProblem('agent_glass', []), '');
  assert.match(styleNameProblem('Agent', []), /lowercase/);
  assert.match(styleNameProblem('agent_glass', ['agent_glass']), /already exists/);
  assert.match(styleNameProblem('x', Array.from({length: 16}, (_, i) => 's' + i)), /At most 16/);
  const rows = styleLeaves('agent_glass', {border: 'line', backdrop: {blur_px: 18}});
  assert.deepEqual(rows.map(r => [r.id, r.state]), [['styles.agent_glass.border', 'own'], ['styles.agent_glass.backdrop.blur_px', 'own'],
    ['styles.agent_glass.radius_px', 'inherited']]);
  assert.deepEqual(rows[1].fullPath, ['styles', 'agent_glass', 'backdrop', 'blur_px']);
});

test('override count per component', () => {
  const overlay = {composer: {common: {surface: {padding_px: 4, fill: makePair('#fff', '#000')}}, mobile: {surface: {height_px: 40}}}};
  assert.equal(countOverrides(overlay, 'composer'), 3);
  assert.equal(countOverrides(overlay, 'frame'), 0);
});

test('saves run one at a time, each with the revision the last one returned', async () => {
  const sent = [];
  const queue = createRevisionQueue({revision: 3, send: async body => {
    sent.push(body.expected_revision);
    await new Promise(resolve => setTimeout(resolve, body.slow ? 30 : 1));
    return {revision: body.expected_revision + 1};
  }});
  const first = queue.enqueue({slow: true});
  const second = queue.enqueue({});
  const third = queue.enqueue(() => ({late: true}));
  await Promise.all([first, second, third]);
  assert.deepEqual(sent, [3, 4, 5]);
  assert.equal(queue.revision, 6);
});

test('a failed save does not stop the next one; a 409 locks the queue until reset', async () => {
  let fail = null;
  let conflicts = 0;
  const queue = createRevisionQueue({revision: 1, onConflict: () => { conflicts += 1; },
    send: async () => { if (fail) throw fail; return {revision: queue.revision + 1}; }});
  fail = Object.assign(Error('refused: bad value'), {status: 400});
  await assert.rejects(queue.enqueue({}), /bad value/);
  assert.equal(queue.revision, 1, 'a refused save keeps the revision');
  fail = null;
  await queue.enqueue({});
  assert.equal(queue.revision, 2);
  fail = Object.assign(Error('stale'), {status: 409});
  await assert.rejects(queue.enqueue({}), /changed elsewhere/);
  assert.equal(queue.locked, true);
  fail = null;
  await assert.rejects(queue.enqueue({}), /changed elsewhere/, 'locked: refused without asking the server');
  assert.equal(conflicts, 1);
  queue.reset(9);
  assert.equal((await queue.enqueue({})).revision, 10);
});

test('onSaved runs inside the save, before the next save builds its body', async () => {
  let overlay = {};
  const queue = createRevisionQueue({revision: 0, onSaved: saved => { overlay = saved.overlay; },
    send: async body => ({revision: body.expected_revision + 1, overlay: mergePatch(overlay, body.patch)})});
  const bodies = [];
  await Promise.all([
    queue.enqueue(() => { const body = {patch: {a: 1}}; bodies.push(structuredClone(overlay)); return body; }),
    queue.enqueue(() => { const body = {patch: {b: 2}}; bodies.push(structuredClone(overlay)); return body; }),
  ]);
  assert.deepEqual(bodies, [{}, {a: 1}]);
  assert.deepEqual(overlay, {a: 1, b: 2});
});

test('a draft becomes one merge patch: sets, nones and removed groups', async () => {
  const {draftPatch, diffPaths, draftEffective, setAt} = await import('./appearance-model.js');
  const saved = {styles: {glass: {border: 'line', backdrop: {blur_px: 18}}}, composer: {common: {surface: {fill: 'tint'}}}};
  const draft = {composer: {common: {surface: {fill: 'accent', ink: {$none: true}}}}};
  assert.deepEqual(diffPaths(saved, draft).map(p => p.join('.')).sort(),
    ['composer.common.surface.fill', 'composer.common.surface.ink', 'styles.glass.backdrop.blur_px', 'styles.glass.border']);
  assert.deepEqual(draftPatch(saved, draft), {styles: {glass: null}, composer: {common: {surface: {fill: 'accent', ink: {$none: true}}}}});
  const copy = structuredClone(draft);
  setAt(copy, ['composer', 'common', 'surface', 'fill'], undefined);
  setAt(copy, ['composer', 'common', 'surface', 'ink'], undefined);
  assert.deepEqual(copy, {}, 'emptied parents go too');
  const inherited = {components: {composer: {common: {surface: {fill: 'tint', ink: 'auto'}}, mobile: {surface: {fill: 'elev', ink: 'auto'}}}}};
  const effective = draftEffective(inherited, {composer: {common: {surface: {ink: {$none: true}}}, mobile: {surface: {fill: 'accent'}}}});
  assert.deepEqual(effective.components.composer.common.surface, {fill: 'tint', ink: null});
  assert.deepEqual(effective.components.composer.mobile.surface, {fill: 'accent', ink: null});
});
