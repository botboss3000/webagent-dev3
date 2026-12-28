import test from 'node:test';
import assert from 'node:assert/strict';
import {createAbilityDraft} from './draft.js';

function server() {
  const state = {revision: 5, ladder: {revision: 2, order: ['operator', 'member', 'visitor'], levels: {
    operator: {id: 'operator', revision: 1, name: 'Operator', ability_exposure: {}, tool_exposure: {}, skill_exposure: {}, tool_permissions: {}, runtime: {}},
    member: {id: 'member', revision: 1, name: 'Member', ability_exposure: {}, tool_exposure: {}, skill_exposure: {}, tool_permissions: {}, runtime: {}},
    visitor: {id: 'visitor', revision: 1, name: 'Visitor', ability_exposure: {}, tool_exposure: {}, skill_exposure: {}, tool_permissions: {}, runtime: {}}}}, puts: [], fail: null, agentRevision: 1, tool_modes: {}};
  const abilities = () => [{id: 'web', visibility: 'loaded', skill_visibility: 'loaded', general_skills: [{skill_id: 'core', mode: 'loaded'}, {skill_id: 'guide', mode: 'loaded'}], selectable_skills: ['guide'], tools: [{name: 'fetch', mode: 'loaded'}]}];
  const request = async (path, method = 'GET', body) => {
    if (method === 'GET') return structuredClone({revision: state.revision, tool_modes: state.tool_modes, abilities: abilities(), capability_levels: state.ladder, permissions: {revision: state.agentRevision, ability_permissions: {}, tool_permissions: {gone: 'deny'}}});
    state.puts.push([path, structuredClone(body)]);
    if (state.fail && path.includes(state.fail)) throw Object.assign(Error('changed'), {status: 409});
    if (path.includes('/capability-levels/')) {
      if (body.expected_revision !== state.ladder.revision) throw Object.assign(Error('levels revision'), {status: 409});
      const {levels, order} = state.ladder;
      if (body.level.revision !== levels[body.level.id].revision) throw Object.assign(Error('level revision'), {status: 409});
      levels[body.level.id] = {...structuredClone(body.level), revision: body.level.revision + 1};
      // As the server does: a tool switched off here is switched off below too, which is a new revision there.
      for (const id of order.slice(order.indexOf(body.level.id) + 1)) {
        if (body.level.tool_exposure.fetch !== 'off' || levels[id].tool_exposure.fetch === 'off') continue;
        levels[id].tool_exposure.fetch = 'off'; levels[id].revision += 1;
      }
      state.ladder.revision += 1; state.agentRevision += 1;
      return structuredClone({capability_levels: state.ladder, kept_lower: [{level: 'visitor', key: 'x'}]});
    }
    if (path.endsWith('/ability-permissions')) {
      assert.equal(body.expected_revision, state.agentRevision);
      return {revision: state.agentRevision += 1};
    }
    if (body.expected_revision !== state.revision) throw Object.assign(Error('settings revision'), {status: 409});
    state.revision += 1;
    if (path.endsWith('/tools/fetch/mode')) state.tool_modes.fetch = body.visibility;
    return {revision: state.revision};
  };
  /** Another person's save of one level value. */
  const elsewhere = (id, map, key, value) => { state.ladder.levels[id][map][key] = value; state.ladder.levels[id].revision += 1; state.ladder.revision += 1; };
  return {state, request, elsewhere};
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
  await draft.request('/agents/a/mcp/connections/web', 'PUT', {expected_revision: 5, connection: {}});
  assert.equal(state.puts.length, 1);
});

test('a level saved first changes the one below it, and that one still saves its own change', async () => {
  const {state, request} = server();
  state.ladder.levels.visitor.tool_exposure = {fetch: 'loaded', old: 'off'};
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  const visitor = structuredClone(state.ladder.levels.visitor);
  delete visitor.tool_exposure.old; visitor.skill_exposure.web = 'off';
  await draft.request('/agents/a/capability-levels/visitor', 'PUT', {level: visitor});
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'tool_exposure', 'fetch', 'off')});
  await draft.request('/agents/a/ability-permissions', 'PUT', {ability_permissions: {}, tool_permissions: {}});
  await draft.save();
  assert.deepEqual(state.ladder.levels.visitor.tool_exposure, {fetch: 'off'}, 'the value from above stays, the removed one is gone');
  assert.deepEqual(state.ladder.levels.visitor.skill_exposure, {web: 'off'});
  assert.deepEqual(draft.changes(), []);
});

test('the last removed value of a level stays removed after the levels are read again', async () => {
  const {state, request} = server();
  state.ladder.levels.visitor.tool_exposure = {old: 'off'};
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/capability-levels/visitor', 'PUT', {level: {...structuredClone(state.ladder.levels.visitor), tool_exposure: {}}});
  state.ladder.levels.visitor.revision += 1; state.ladder.revision += 1; // Saved elsewhere.
  await draft.request('/agents/a/abilities');
  assert.deepEqual(draft.changes().map(item => item.label), ['Visitor: old → default']);
  await draft.save();
  assert.deepEqual(state.ladder.levels.visitor.tool_exposure, {});
});

test('an ability\'s own settings wait too, each with its undo, and one set back is no change', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request), was = {depth: 3, note: 'a', deep: false}, path = '/agents/a/abilities/web/settings';
  const set = settings => draft.request(path, 'PUT', {expected_revision: 5, settings, shown: {from: was, to: settings}});
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/abilities/web/visibility', 'PUT', {visibility: 'off'});
  await set({...was, depth: 5});
  await set({...was, depth: 5, deep: true});
  assert.deepEqual(state.puts, []);
  assert.deepEqual(draft.changes().map(item => item.label), ['web → off', 'web: depth → 5', 'web: deep → on']);
  assert.deepEqual([...draft.marks()], ['ability/web', 'setting/web/depth', 'setting/web/deep']);
  assert.deepEqual([...draft.marks('member')], []);
  draft.changes()[1].undo();
  assert.deepEqual(draft.changes().map(item => item.label), ['web → off', 'web: deep → on']);
  await set({...was});
  assert.deepEqual(draft.changes().map(item => item.label), ['web → off']);
  await set({...was, note: 'b'});
  await draft.save();
  assert.deepEqual(state.puts.map(([sent, body]) => [sent.split('/').at(-1), body.expected_revision, body.settings]), [['visibility', 5, undefined], ['settings', 6, {depth: 3, note: 'b', deep: false}]]);
  assert.equal(state.puts[1][1].shown, undefined, 'only the setting itself is sent');
  assert.deepEqual(draft.changes(), []);
});

test('a level\'s setting chosen back to what it showed is no change', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request), key = ['ability_exposure', 'web'];
  await draft.request('/agents/a/abilities');
  const set = (value, from) => draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', ...key, value), shown: {path: key, from, to: value}});
  await set('off', 'on_request');
  assert.deepEqual([...draft.marks('member')], ['ability/web']);
  assert.equal(draft.before('member', key), 'on_request');
  await set('on_request', 'off');
  assert.deepEqual(draft.changes(), []);
  assert.deepEqual([...draft.marks('member')], []);
  assert.equal(draft.before('member', key), undefined);
});

test('the same tool switched off on two levels is sent once, and the rest follows', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  for (const id of ['member', 'visitor']) await draft.request('/agents/a/capability-levels/' + id, 'PUT', {level: levelWith(state, id, 'tool_exposure', 'fetch', 'off')});
  await draft.request('/agents/a/abilities/web/visibility', 'PUT', {visibility: 'off'});
  await draft.save();
  assert.deepEqual(state.puts.map(([path]) => path), ['/agents/a/capability-levels/member', '/agents/a/abilities/web/visibility']);
  assert.deepEqual(draft.changes(), []);
});

test('a page drawn before the last save can still draft and save', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  const old = levelWith(state, 'member', 'ability_exposure', 'web', 'off');
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: old});
  await draft.save();
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: {...structuredClone(old), skill_exposure: {web: 'off'}}});
  assert.deepEqual(draft.changes().map(item => item.label), ['Member: web → off']);
  await draft.save();
  assert.deepEqual(state.ladder.levels.member.skill_exposure, {web: 'off'});
});

test('a change made while Save runs is refused, not lost', async () => {
  const {state, request} = server();
  let during = null;
  const draft = createAbilityDraft(async (...args) => { const answer = await request(...args); if (args[1] === 'PUT') { await during?.(); during = null; } return answer; });
  await draft.request('/agents/a/abilities');
  const first = structuredClone(state.ladder.levels.member);
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'ability_exposure', 'web', 'off')});
  during = () => assert.rejects(draft.request('/agents/a/capability-levels/member', 'PUT', {level: first}), /Save is still running/);
  await draft.save();
  assert.equal(during, null);
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: first});
  assert.equal(draft.changes().length, 1, 'accepted again afterwards');
});

test('a value someone else changed meanwhile is held back, and the rest is saved', async () => {
  const {state, request, elsewhere} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  const mine = levelWith(state, 'member', 'tool_permissions', 'fetch', 'allow'); mine.skill_exposure.web = 'off';
  await draft.request('/agents/a/capability-levels/member', 'PUT', {expected_revision: 2, level: mine});
  await draft.request('/agents/a/abilities/web/tools/fetch/mode', 'PUT', {expected_revision: 5, visibility: 'on_request'});
  elsewhere('member', 'tool_permissions', 'fetch', 'deny');
  state.tool_modes.fetch = 'off'; state.revision += 1;
  await draft.save();
  assert.equal(state.ladder.levels.member.tool_permissions.fetch, 'deny', 'not overwritten');
  assert.equal(state.tool_modes.fetch, 'off', 'not overwritten');
  assert.equal(state.ladder.levels.member.skill_exposure.web, 'off', 'the rest went through');
  assert.deepEqual(draft.changes().map(item => item.label), [
    'fetch → on request (changed by someone else meanwhile, now: off)',
    'Member: fetch → allow (changed by someone else meanwhile, now: off)']);
  await draft.save();
  assert.equal(state.ladder.levels.member.tool_permissions.fetch, 'deny', 'Save again does not send it either');
  // Undo drops one; choosing the other again, now knowing the present value, sends it.
  draft.changes()[0].undo();
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'tool_permissions', 'fetch', 'allow')});
  assert.deepEqual(draft.changes().map(item => item.label), ['Member: fetch → allow']);
  await draft.save();
  assert.equal(state.ladder.levels.member.tool_permissions.fetch, 'allow');
  assert.deepEqual(draft.changes(), []);
});

test('a re-read before Save holds back a value someone else changed', async () => {
  const {state, request, elsewhere} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  const old = levelWith(state, 'member', 'ability_exposure', 'web', 'loaded');
  await draft.request('/agents/a/capability-levels/member', 'PUT', {expected_revision: 2, level: old});
  elsewhere('member', 'ability_exposure', 'web', 'off');
  assert.equal((await draft.request('/agents/a/abilities')).capability_levels.levels.member.ability_exposure.web, 'off', 'the page shows the present value');
  assert.equal(draft.changes()[0].held, true);
  await assert.rejects(draft.request('/agents/a/capability-levels/member', 'PUT', {expected_revision: 2, level: old}), /since the page was drawn/);
});

test('a value this page\'s own Save changed below goes through', async () => {
  const {state, request} = server();
  state.ladder.levels.visitor.tool_exposure.fetch = 'loaded';
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/capability-levels/visitor', 'PUT', {level: levelWith(state, 'visitor', 'tool_exposure', 'fetch', 'on_request')});
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'tool_exposure', 'fetch', 'off')});
  await draft.save();
  assert.equal(state.ladder.levels.visitor.tool_exposure.fetch, 'on_request');
  assert.deepEqual(draft.changes(), []);
});

test('another person\'s change to another item stays, and this one goes through', async () => {
  const {state, request, elsewhere} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'ability_exposure', 'web', 'off')});
  elsewhere('member', 'tool_permissions', 'other', 'deny');
  await draft.save();
  assert.equal(state.ladder.levels.member.ability_exposure.web, 'off');
  assert.equal(state.ladder.levels.member.tool_permissions.other, 'deny');
  assert.deepEqual(draft.changes(), []);
});

test('waiting skill changes show at their level and below; the plain names of selectable skills stay as they are', async () => {
  const {state, request} = server();
  const draft = createAbilityDraft(request);
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/capability-levels/member', 'PUT', {level: levelWith(state, 'member', 'skill_exposure', 'web:guide', 'off')});
  await draft.request('/agents/a/abilities/web/skill-visibility', 'PUT', {visibility: 'on_request'});
  const modes = async level => (await draft.request('/agents/a/abilities/effective?level_id=' + level)).abilities[0].general_skills.map(item => item.mode);
  assert.deepEqual(await modes('visitor'), ['loaded', 'off']);
  assert.deepEqual(await modes('operator'), ['on_request', 'loaded']);
});

test('the search switch waits for Save, can be undone, and goes when someone else set it meanwhile', async () => {
  const puts = []; let findable = false;
  const draft = createAbilityDraft(async (path, method = 'GET', body) => {
    if (method === 'GET') return {revision: 1, abilities: [], tool_modes: {}, skill_visibility: {}, capability_levels: {revision: 1, order: [], levels: {}}, outside_agents: {enabled: true, findable}};
    puts.push([path, body]); findable = body.findable; return body;
  });
  const read = async () => (await draft.request('/agents/a/abilities')).outside_agents.findable;
  const press = value => draft.request('/models/agents/a/findable', 'PUT', {findable: value});
  assert.equal(await read(), false);
  await press(true);
  assert.equal(await read(), true);
  assert.deepEqual(puts, []);
  assert.deepEqual(draft.changes().map(change => change.label), ['Can be found by name → on']);
  draft.changes()[0].undo();
  assert.equal(await read(), false);
  await press(true);
  await press(false);
  assert.equal(draft.changes().length, 0);
  await press(true);
  await draft.save();
  assert.deepEqual(puts, [['/models/agents/a/findable', {findable: true}]]);
  assert.equal(draft.changes().length, 0);
  await press(false);
  findable = false;
  await read();
});

test('a new prompt slot waits for Save, and one taken meanwhile is held back', async () => {
  const state = server(), slots = [{slot_name: 'system', content: 'One'}], sent = [];
  const draft = createAbilityDraft(async (path, method = 'GET', body) => {
    if (path.endsWith('/slots')) return structuredClone({slots});
    if (!path.includes('/slots/')) return state.request(path, method, body);
    const name = decodeURIComponent(path.split('/').at(-1));
    if (slots.some(slot => slot.slot_name === name)) throw Object.assign(Error('revision'), {status: 409});
    slots.push({slot_name: name, content: body.content}); sent.push([name, body]);
    return {slot: slots.at(-1)};
  });
  await draft.request('/agents/a/abilities');
  await draft.request('/agents/a/slots/bed%20plan', 'PUT', {content: 'Two', expected_revision: 0});
  assert.deepEqual(sent, []);
  assert.deepEqual((await draft.request('/agents/a/slots')).slots.at(-1), {slot_name: 'bed plan', content: 'Two', drafted: true});
  assert.deepEqual(draft.changes().map(({label}) => label), ['New prompt slot: bed plan']);
  await draft.save();
  assert.deepEqual(sent, [['bed plan', {content: 'Two', expected_revision: 0}]]);
  assert.equal(draft.changes().length, 0);
  assert.equal((await draft.request('/agents/a/slots')).slots.at(-1).drafted, undefined);
  await draft.request('/agents/a/slots/misc', 'PUT', {content: 'Three', expected_revision: 0});
  slots.push({slot_name: 'misc', content: 'Theirs'});
  await draft.save();
  assert.equal(slots.at(-1).content, 'Theirs');
  assert.equal(draft.changes()[0].held, true);
  draft.changes()[0].undo();
  assert.equal(draft.changes().length, 0);
});
