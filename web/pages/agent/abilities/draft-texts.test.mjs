// The Abilities draft's edits outside the abilities: a saved prompt's text, the chat modes' texts and the
// duplicate tool results switch (tool-results.js), each listed with its undo and sent with Save.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createAbilityDraft} from './draft.js';

// tool-results.js loads the shared config rows, whose grab handle styles itself on load.
globalThis.document ??= {getElementById: () => null, querySelector: () => null, querySelectorAll: () => [], createElement: () => ({style: {}, setAttribute() {}, append() {}}), head: {append() {}}, addEventListener() {}, documentElement: {style: {}}};
const {createToolResults} = await import('./tool-results.js');

function server() {
  const state = {puts: [], slots: [{slot_name: 'identity', content: 'Be brief', revision: 3}],
    identity: {revision: 7, execution_modes: [{id: 'ask', label: 'Ask', prompt: 'Answer', turn_label: '', turn_guidance: '', builtin: true, permission_policy: {}}],
      tool_result_deduplication: {enabled: false}}};
  const request = async (path, method = 'GET', body) => {
    if (method === 'GET') {
      if (path.endsWith('/abilities')) return {revision: 1, abilities: [], capability_levels: {revision: 1, order: ['operator'], levels: {operator: {id: 'operator', revision: 1}}}, permissions: {revision: 1}};
      if (path.endsWith('/slots')) return {slots: structuredClone(state.slots)};
      if (path.endsWith('/identity')) return structuredClone(state.identity);
      throw Error('unexpected ' + path);
    }
    state.puts.push([path, structuredClone(body)]);
    if (path.includes('/slots/')) return {slot: {slot_name: 'identity', content: body.content, revision: body.expected_revision + 1}};
    if (path.endsWith('/identity')) { Object.assign(state.identity, body, {revision: state.identity.revision + 1}); return structuredClone(state.identity); }
    throw Error('unexpected ' + path);
  };
  return {state, request};
}

test('a saved prompt text edit waits in the draft, can be undone, and saves with its revision', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/slots');
  await draft.request('/agents/a/slots/identity', 'PUT', {content: 'Be very brief', expected_revision: 3});
  assert.deepEqual(draft.changes().map(change => change.label), ['Main instructions: text changed']);
  assert.ok(draft.marks().has('slot/identity'));
  assert.equal((await draft.request('/agents/a/slots')).slots[0].content, 'Be very brief', 'the page reads the drafted text back');
  assert.equal(state.puts.length, 0, 'nothing is sent before Save');
  await draft.request('/agents/a/slots/identity', 'PUT', {content: 'Be brief', expected_revision: 3});
  assert.equal(draft.changes().length, 0, 'typing the saved text again drops the change');
  await draft.request('/agents/a/slots/identity', 'PUT', {content: 'Be very brief', expected_revision: 3});
  await draft.save();
  assert.deepEqual(state.puts, [['/agents/a/slots/identity', {content: 'Be very brief', expected_revision: 3}]]);
  assert.equal(draft.changes().length, 0);
});

test('a chat mode text edit is sent as the whole list on the identity, on a fresh read', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  draft.takeModes('/models/agents/a/identity', state.identity);
  draft.writeMode('ask', 'prompt', 'Answer briefly');
  assert.deepEqual(draft.changes().map(change => change.label), ['Ask mode: instructions changed']);
  assert.ok(draft.marks().has('mode/ask'));
  assert.equal(draft.modes()[0].prompt, 'Answer briefly');
  assert.equal(draft.modeSaved('ask', 'prompt'), 'Answer');
  await draft.save();
  const [path, body] = state.puts.at(-1);
  assert.equal(path, '/models/agents/a/identity');
  assert.equal(body.revision, 7);
  assert.equal(body.execution_modes[0].prompt, 'Answer briefly');
  assert.equal(body.execution_modes[0].permission_policy, undefined, 'the server-made policy is not sent back');
  assert.equal(draft.changes().length, 0);
});

test('a mode text someone else changed meanwhile is held back, not sent', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  draft.takeModes('/models/agents/a/identity', state.identity);
  draft.writeMode('ask', 'prompt', 'Mine');
  state.identity.execution_modes[0].prompt = 'Theirs';
  await draft.save();
  assert.equal(state.puts.length, 0);
  const [change] = draft.changes();
  assert.equal(change.held, true);
  assert.match(change.label, /changed by someone else meanwhile/);
});

test('the duplicate tool results switch joins the draft and saves only its own identity field', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  const results = createToolResults(request, '/models/agents/a/identity', state.identity);
  assert.equal(results.known, true);
  draft.takeResults(results);
  let told = 0;
  draft.onChange(() => { told += 1; });
  results.set(true);
  assert.equal(told, 1);
  assert.deepEqual(draft.changes().map(change => change.label), ['Duplicate tool results → on']);
  await draft.request('/agents/a/abilities');
  assert.ok(draft.marks().has('results/duplicates'));
  await draft.save();
  assert.deepEqual(state.puts, [['/models/agents/a/identity', {revision: 7, tool_result_deduplication: {enabled: true}}]]);
  assert.equal(results.changes().length, 0);
  assert.equal(createToolResults(request, 'x', null), null, 'no identity, no switch');
  assert.equal(createToolResults(request, 'x', {}).known, false, 'an older server without the switch');
});
