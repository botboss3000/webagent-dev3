// The plans as both pages show them: real levels from the server, words from plans.json, and the mock Pro
// that steps aside once a real one exists.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { CONTENT as content, LEVELS, MOCK as mock } from './plan-fixture.mjs';
import { arrangePlans } from './plan-data.js';
import { LIMITS, cardLines, modelsLine, planFor } from './plan-words.js';

const [free, plus] = LEVELS;
const level = (id, over = {}) => ({ id, name: id, limits: { ...plus.limits, ...over } });

const read = async (name) => JSON.parse(await readFile(new URL('../../../config/' + name, import.meta.url)));
const shipped = await Promise.all(['web/plans.json', 'web/plans-mock.json', 'access/policy.json'].map(read)).catch((error) => { if (error.code === 'ENOENT') return null; throw error; });
test('the sample data is what the app ships', { skip: !shipped && 'no config/ here' }, () => {
  const [words, pro, policy] = shipped;
  assert.deepEqual([words, pro], [{ _instructions: words._instructions, ...content }, { _instructions: pro._instructions, ...mock }]);
  for (const { id, limits } of LEVELS) {
    assert.equal(limits.agents, policy.storage.tiers[id].max_published_agents);
    assert.equal(limits.storage_mb, policy.storage.tiers[id].user_storage_mb);
    for (const [name, most] of Object.entries(policy.tiers[id].owner_limits)) if (name in limits) assert.equal(limits[name], most, `${id} ${name}`);
  }
});

test('the mock Pro stands after the real levels until the server has a Pro of its own', () => {
  const { plans, credit } = arrangePlans(content, [free, plus], mock);
  assert.deepEqual(plans.map((plan) => [plan.name, Boolean(plan.mock)]), [['Free', false], ['Plus', false], ['Pro', true]]);
  assert.equal(plans[1].limits.agent_users, plus.limits.agent_users, 'real limits stay as the server gives them');
  assert.deepEqual(credit.amounts, [5, 20]);
  const words = { ...content, plans: { ...content.plans, pro: { for: 'Real.', price: { month: 1, year: 1 } } } };
  const real = arrangePlans(words, [free, plus, level('pro', { agent_users: 900 })], mock).plans;
  assert.deepEqual(real.map((plan) => plan.id), ['free', 'plus', 'pro']);
  assert.equal(real[2].mock, undefined);
  assert.equal(real[2].limits.agent_users, 900);
});

test('without the mock file only what the server has is shown', () => {
  const { plans, credit } = arrangePlans(content, [free, plus]);
  assert.deepEqual(plans.map((plan) => plan.id), ['free', 'plus']);
  assert.deepEqual(credit, content.credit, 'top-ups are not mock data');
});

test('a level without words is left out', () => {
  assert.deepEqual(arrangePlans(content, [free, level('trial'), plus]).plans.map((plan) => plan.id), ['free', 'plus']);
});

test('the mock Pro has every limit the server answers, none below Plus', () => {
  const pro = mock.plan.limits;
  for (const [, rows] of LIMITS) for (const [name, value] of rows) assert.doesNotMatch(value(pro, mock.plan, [mock.plan]), /undefined|NaN/, name);
  for (const [name, most] of Object.entries(plus.limits)) {
    if (typeof most === 'number') assert.ok(pro[name] >= most, `${name}: an upper level caps the ones below it`);
  }
});

test('Plus costs what billing sells, and each card names the model use it includes', () => {
  const { plans } = arrangePlans(content, [free, plus], mock);
  assert.equal(planFor(100, plans).id, 'plus');
  assert.deepEqual(plans[1].price, { month: 20 });
  assert.deepEqual(plans.map((plan) => modelsLine(plan).join(', ')), ['Your own model, or top-up credit', '$15 of model use, included each month', '$60 of model use, included each month']);
  assert.deepEqual(cardLines(plans[0], plans)[2], ['Website chat widget', 'for 30 days']);
});
