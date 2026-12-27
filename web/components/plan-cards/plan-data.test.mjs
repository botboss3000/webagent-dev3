// The plans as both pages show them: real levels from the server, words from plans.json, and the mock parts
// that step aside once the real ones exist.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { arrangePlans } from './plan-data.js';
import { LIMITS, cardLines, creditLine, planFor } from './plan-words.js';

const read = async (name) => JSON.parse(await readFile(new URL('../../../config/' + name, import.meta.url)));
const content = await read('web/plans.json'), mock = await read('web/plans-mock.json'), policy = await read('access/policy.json');
const level = (id, over = {}) => ({ id, name: policy.tier_names[id] || id, limits: { ...policy.tiers[id]?.owner_limits, agents: 2, storage_mb: 1024, sessions: 10, daily_turns: null, code_hosts: false, ...over } });
const free = level('free'), plus = level('plus');

test('the mock Pro stands after the real levels until the server has a Pro of its own', () => {
  const { plans, credit } = arrangePlans(content, [free, plus], mock);
  assert.deepEqual(plans.map((plan) => [plan.name, Boolean(plan.mock)]), [['Free', false], ['Plus', false], ['Pro', true]]);
  assert.equal(plans[1].limits.agent_users, policy.tiers.plus.owner_limits.agent_users, 'real limits stay as the server gives them');
  assert.ok(credit);
  const words = { ...content, plans: { ...content.plans, pro: { for: 'Real.', price: { month: 1, year: 1 } } } };
  const real = arrangePlans(words, [free, plus, level('pro', { agent_users: 900 })], mock).plans;
  assert.deepEqual(real.map((plan) => plan.id), ['free', 'plus', 'pro']);
  assert.equal(real[2].mock, undefined);
  assert.equal(real[2].limits.agent_users, 900);
});

test('without the mock file only what the server has is shown', () => {
  const { plans, credit } = arrangePlans(content, [free, plus]);
  assert.deepEqual(plans.map((plan) => plan.id), ['free', 'plus']);
  assert.equal(credit, null);
  assert.equal(creditLine(plans[0], 100, plans, 'month'), null);
});

test('a level without words is left out', () => {
  assert.deepEqual(arrangePlans(content, [free, level('trial'), plus]).plans.map((plan) => plan.id), ['free', 'plus']);
});

test('the mock Pro has every limit the server answers, none below Plus', () => {
  const pro = mock.plan.limits;
  for (const [, rows] of LIMITS) for (const [name, value] of rows) assert.doesNotMatch(value(pro, mock.plan, [mock.plan]), /undefined|NaN/, name);
  for (const [name, most] of Object.entries(policy.tiers.plus.owner_limits)) {
    if (typeof most === 'number') assert.ok(pro[name] >= most, `${name}: an upper level caps the ones below it`);
  }
});

test('the card names the price of going past the plan, and a plan that costs less', () => {
  const { plans } = arrangePlans(content, [free, plus], mock), line = (at, people) => creditLine(plans[at], people, plans, 'month').join(', ');
  assert.equal(planFor(100, plans).id, 'plus');
  assert.equal(line(0, 20), '50¢ each, past 20 people');
  assert.equal(line(0, 100), '$40 a month, for 80 more people');
  assert.equal(line(0, 500), '$240 a month, Plus costs less');
  assert.equal(line(1, 2000), '$150 a month, Pro costs less');
  assert.deepEqual(cardLines(plans[0], plans)[2], ['Website chat widget', 'for 30 days']);
});
