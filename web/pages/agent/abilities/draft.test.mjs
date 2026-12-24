import test from 'node:test';
import assert from 'node:assert/strict';
import {createAbilityDraft} from './draft.js';

function server() {
  const state = {revision: 5, ladder: {revision: 2, order: ['operator', 'member', 'visitor'], levels: {
    operator: {id: 'operator', name: 'Operator', ability_exposure: {}, tool_exposure: {}, skill_exposure: {}, tool_permissions: {}, runtime: {}},
    member: {id: 'member', name: 'Member', ability_exposure: {}, tool_exposure: {}, skill_exposure: {}, tool_permissions: {}, runtime: {}},
    visitor: {id: 'visitor', name: 'Visitor', ability_exposure: {}, tool_exposure: {}, skill_exposure: {}, tool_permissions: {}, runtime: {}}}}, puts: [], fail: null};
  const abilities = () => [{id: 'web', visibility: 'loaded', skill_visibility: 'loaded', general_skills: [], tools: [{name: 'fetch', mode: 'loaded'}]}];
  const request = async (path, method = 'GET', body) => {
    if (method === 'GET') return structuredClone({revision: state.revision, abilities: abilities(), capability_levels: state.ladder, permissions: {revision: 1}});
    state.puts.push([path, structuredClone(body)]);
    if (state.fail && path.includes(state.fail)) throw Object.assign(Error('changed'), {status: 409});
    if (path.includes('/capability-levels/')) {
      assert.equal(body.expected_revision, state.ladder.revision);
      state.ladder.levels[body.level.id] = structuredClone(body.level); state.ladder.revision += 1;
      return structuredClone({capability_levels: state.ladder, kept_lower: [{level: 'visitor', key: 'x'}]});
    }
    assert.equal(body.expected_revision, state.revision);
    state.revision += 1;
    return {revision: state.revision};
  };
  return {state, request};
}
const levelWith = (state, id, map, key, value) => { const level = structuredClone(state.ladder.levels[id]); level[map][key] = value; return level; };

test('changes over several levels wait, survive another level\'s view, and save in order', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/capability-levels/visitor', 'PUT', {expected_revision: 2, level: levelWith(state, 'visitor', 'tool_exposure', 'fetch', 'on_request')});
  await draft.request('/agents/a/capability-levels/member', 'PUT', {expected_revision: 2, level: levelWith(state, 'member', 'ability_exposure', 'web', 'off')});
  await draft.request('/agents/a/abilities/web/tools/fetch/mode', 'PUT', {expected_revision: 5, visibility: 'on_request'});
  assert.deepEqual(state.puts, []);
  assert.deepEqual(draft.changes().map(item => item.label), ['Visitor: fetch → on request', 'Member: web → off', 'fetch → on request']);
  const seen = async level => (await draft.request('/agents/a/abilities/effective?level_id=' + level)).abilities[0];
  assert.equal((await seen('member')).visibility, 'off');
  assert.equal((await seen('visitor')).visibility, 'off', 'off above is off below');
  assert.equal((await seen('visitor')).tools[0].mode, 'on_request');
  assert.equal((await seen('operator')).visibility, 'loaded');
  assert.equal((await seen('operator')).tools[0].mode, 'on_request');
  assert.deepEqual(await draft.save(), ['Visitor']);
  assert.deepEqual(state.puts.map(([path]) => path), ['/agents/a/capability-levels/member', '/agents/a/capability-levels/visitor', '/agents/a/abilities/web/tools/fetch/mode']);
  assert.deepEqual(draft.changes(), []);
});

test('undo, reset and a refusal', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'ability_exposure', 'web', 'off')});
  draft.changes()[0].undo();
  assert.deepEqual(draft.changes(), []);
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'ability_exposure', 'web', 'off')});
  await draft.request('/agents/a/abilities/web/visibility', 'PUT', {visibility: 'off'});
  state.fail = '/abilities/web/visibility';
  await assert.rejects(draft.save(), /changed/);
  assert.deepEqual(draft.changes().map(item => item.label), ['web → off'], 'what was saved has left the draft');
  draft.reset();
  assert.deepEqual(draft.changes(), []);
});

test('other requests go straight through', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/abilities/web/settings', 'PUT', {expected_revision: 5, settings: {}});
  assert.equal(state.puts.length, 1);
});
