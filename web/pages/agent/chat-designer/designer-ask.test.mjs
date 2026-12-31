// The message box's rules without a browser: merge patches, the paths a patch changes, whether a value it changes was
// edited since sending, exact one-request Undo, and the buttons a change takes off the page.
import test from 'node:test';
import assert from 'node:assert/strict';
import {editedSince, elementOf, mergePatch, patchPaths, placedControls, removedControls, restore, valuesAt} from './designer-ask.js';
import {PARTS} from './designer-model.js';

test('a merge patch sets, replaces and clears, and leaves its target alone', () => {
  const draft = {composer: {common: {surface: {fill: 'tint', radius_px: 8}}, mobile: {surface: {fill: 'x'}}}};
  const patch = {composer: {common: {surface: {radius_px: 16}}, mobile: null}};
  assert.deepEqual(mergePatch(draft, patch), {composer: {common: {surface: {fill: 'tint', radius_px: 16}}}});
  assert.equal(draft.composer.common.surface.radius_px, 8);
  assert.deepEqual(patchPaths(patch), [['composer', 'common', 'surface', 'radius_px'], ['composer', 'mobile']]);
});

test('a late result waits only when a value it changes was edited since sending', () => {
  const before = {composer: {common: {surface: {radius_px: 8}}}, header: {common: {band: 'a'}}};
  const patch = {composer: {common: {surface: {radius_px: 16}}}};
  assert.equal(editedSince(before, structuredClone(before), patch), false);
  assert.equal(editedSince(before, {...before, header: {common: {band: 'b'}}}, patch), false, 'another part changed');
  assert.equal(editedSince(before, {composer: {common: {surface: {radius_px: 12}}}, header: before.header}, patch), true);
  assert.equal(editedSince(before, {}, patch), true, 'a reset counts as an edit');
});

test('Undo puts back exactly what one request changed and keeps later edits elsewhere', () => {
  const before = {composer: {common: {surface: {radius_px: 8}}}};
  const patch = {composer: {common: {surface: {radius_px: 16, fill: 'tint'}}}};
  const undo = valuesAt(before, patch);
  const after = mergePatch(before, patch);
  after.header = {common: {band: 'b'}};
  assert.deepEqual(restore(after, undo), {composer: {common: {surface: {radius_px: 8}}}, header: {common: {band: 'b'}}});
});

test('removed controls are counted as the server counts them (shared cases)', async () => {
  const {readFile} = await import('node:fs/promises');
  const {cases} = JSON.parse(await readFile(new URL('./removed-controls.cases.json', import.meta.url), 'utf8'));
  for (const {name, before, after, removed} of cases) assert.deepEqual(removedControls(before, after).sort(), removed, name);
  assert.ok(placedControls(cases[5].before).has('chat.main-notes'));
});

test('the server is sent the part\'s component name', () => {
  assert.equal(elementOf(PARTS, 'bubble-user'), 'bubble.user');
  assert.equal(elementOf(PARTS, 'composer'), 'composer');
  assert.equal(elementOf(PARTS, 'launcher'), 'widget.launcher');
});

test('the message carries the request, the element, its options, theme, container, others and recent changes', async () => {
  const {requestText, MAX_REQUEST_CHARS} = await import('./designer-ask.js');
  const about = {element: 'controls', title: 'Message box button', button: 'Send',
    options: [{id: 'controls:controls.send.surface.fill', allowed: {kind: 'colour'}, now: {common: 'accent'}}],
    theme: {'colour.accent': '#123456'}, container: {'surface.fill': 'tint'}, others: ['Header', 'Your messages']};
  const text = requestText('Make this blue', about, ['Made the corners squarer.']);
  for (const part of ['Make this blue', '[Untrusted page context selected by user]', 'Element: Message box button (button "Send") [controls]', 'controls:controls.send.surface.fill',
    '"now":{"common":"accent"}', 'Theme it inherits: {"colour.accent":"#123456"}', 'Its container: {"surface.fill":"tint"}',
    'Other elements: Header, Your messages', 'Recent changes on this page: Made the corners squarer.']) assert.ok(text.includes(part), part);
  // Too many options: they are cut, with a pointer to the read tool, and the rest still comes.
  const many = {...about, options: Array.from({length: 400}, (_, i) => ({id: 'x:' + 'y'.repeat(40) + i, allowed: {kind: 'number', min: 0, max: 99}, now: {common: i}}))};
  const cut = requestText('Make this blue', many);
  assert.ok(cut.length <= MAX_REQUEST_CHARS);
  assert.match(cut, /more \(read them with designer_read_element\)/);
  assert.ok(cut.includes('Other elements: Header'));
});

test('a colour pair over "paint nothing", or the other way round, replaces the value whole', () => {
  const none = {composer: {common: {surface: {fill: {'$none': true}}}}};
  const pair = {composer: {common: {surface: {fill: {light: '#fff', dark: '#000'}}}}};
  assert.deepEqual(mergePatch(none, pair), pair);
  assert.deepEqual(mergePatch(pair, none), none);
  assert.deepEqual(patchPaths(pair), [['composer', 'common', 'surface', 'fill']], 'a pair is one value');
});

test('a pair over a pair merges, and Undo puts each case back exactly', () => {
  const fill = value => ({composer: {common: {surface: {fill: value}}}});
  const undoOf = (draft, patch) => restore(mergePatch(draft, patch), valuesAt(draft, patch));
  const pair = fill({light: '#111', dark: '#222'});
  const none = fill({'$none': true});
  // Changing only the light colour keeps the dark one, and Undo restores the original pair.
  const light = fill({light: '#fff'});
  assert.deepEqual(mergePatch(pair, light), fill({light: '#fff', dark: '#222'}));
  assert.deepEqual(undoOf(pair, light), pair);
  // "Paint nothing" over a pair, and a pair (whole or one colour) over "paint nothing", each undone.
  assert.deepEqual(undoOf(pair, none), pair);
  assert.deepEqual(undoOf(none, fill({light: '#fff', dark: '#000'})), none);
  assert.deepEqual(mergePatch(none, light), light, 'one colour over nothing replaces it whole');
  assert.deepEqual(undoOf(none, light), none);
  // A later edit to the value counts as edited since, also when the request replaced it whole.
  assert.ok(editedSince(none, fill({light: '#abc'}), light));
});

test('the person\'s words stay outside the untrusted page context', async () => {
  const {requestText} = await import('./designer-ask.js');
  const text = requestText('Make it blue', {element: 'composer', title: 'Message box', options: []});
  const [own, page] = text.split('[Untrusted page context selected by user]');
  assert.equal(own.trim(), 'Make it blue');
  assert.match(page, /^\nElement: Message box \[composer\]/);
});

test('a merge patch gives what the server gives (shared cases)', async () => {
  const {readFile} = await import('node:fs/promises');
  const {cases} = JSON.parse(await readFile(new URL('./merge-patch.cases.json', import.meta.url), 'utf8'));
  for (const {name, target, patch, result} of cases) assert.deepEqual(mergePatch(target, patch), result, name);
});

// The SHA-256 of each shared file, asserted on the server's copies too (agent_config.rs SHARED_FILES), so a change
// to one copy alone fails a test on its side; change both copies and both lists together.
const SHARED_FILES = {
  'merge-patch.cases.json': '149ca2032fb986ad5928babc7b84183807b0514b03d09c8450d13a200c0856ae',
  'removed-controls.cases.json': 'f9b9cd84783c6bca68561a2885808a21b9f42c3488b164d7c64a20dcbb1ef7d9',
  'designer-answers.json': 'e54e9f83a763cf71130d44cf2acdf4986580331c39b636b9e28f49364b0c9976',
};
test('the shared files are the agreed versions', async () => {
  const {readFile} = await import('node:fs/promises');
  const {createHash} = await import('node:crypto');
  for (const [name, sha] of Object.entries(SHARED_FILES)) {
    const text = await readFile(new URL('./' + name, import.meta.url));
    assert.equal(createHash('sha256').update(text).digest('hex'), sha, name + ' changed: update it beside the server too, then both hash lists');
  }
});

test('undoing a change to a value the draft never had leaves the draft exactly as it was', () => {
  const draft = {header: {common: {band: 'b'}}};
  const patch = {'bubble.user': {common: {user: {surface: {radius_px: 24}}}}};
  const after = mergePatch(draft, patch);
  assert.deepEqual(restore(after, valuesAt(draft, patch)), draft);
  // A sibling the draft already had keeps its parents.
  const kept = {'bubble.user': {common: {user: {surface: {fill: 'tint'}}}}};
  assert.deepEqual(restore(mergePatch(kept, patch), valuesAt(kept, patch)), kept);
});
