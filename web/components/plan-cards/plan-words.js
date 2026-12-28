// Puts a plan's limits into words. The numbers are the account levels' own (config/access/policy.json),
// so the Plans page, the landing page and what the server enforces cannot drift apart.
// A limit that is absent or null means no limit.

const many = (n) => (n == null ? 'No limit' : n.toLocaleString('en-US'));
const some = (n, one, more = one + 's') => `${many(n)} ${n === 1 ? one : more}`;
const size = (mb) => (mb == null ? 'No limit' : mb >= 1024 ? `${many(Math.round(mb / 1024))} GB` : `${mb} MB`);
const time = (s) => (s == null ? 'No limit' : s >= 3600 ? some(s / 3600, 'hour') : `${s / 60} min`);
const days = (d) => (d == null ? 'No limit' : d >= 365 && d % 365 === 0 ? some(d / 365, 'year') : some(d, 'day'));
const widget = (l) => (l.widgets === 'trial' ? `${l.widget_trial_days}-day trial` : l.widgets === 'no' ? 'No' : 'Yes');
const YES_NO = (v) => (v ? 'Yes' : 'No');

/** Every limit, in three groups: [group, [[label, value(limits, plan, plans)]]]. */
export const LIMITS = [
  ['Your account', [
    ['Agents', (l) => many(l.agents)],
    ['Storage', (l) => size(l.storage_mb)],
    ['Chats you can keep', (l) => many(l.sessions)],
    ['Model turns a day', (l) => many(l.daily_turns)],
    ['Automations', (l) => many(l.automations)],
    ['Model use included a month', (l, plan) => (plan.models_cents ? money(plan.models_cents) : 'None')],
    ['GitHub, GitLab, Cloudflare', (l) => YES_NO(l.code_hosts)],
  ]],
  ['People who chat', [
    ['People per agent, 30 days', (l) => many(l.agent_users)],
    ['At once, per agent', (l) => many(l.agent_users_at_once)],
    ['Messages a visitor a day', (l) => many(l.visitor_daily_turns)],
    ['New visitors per agent a day', (l) => many(l.new_guests_per_agent_per_day)],
    ['Visitor chats kept', (l) => days(l.guest_retention_days)],
    ['Website chat widget', widget],
  ]],
  ['Work', [
    ['Replies at once, all agents', (l) => many(l.runs_at_once)],
    ['Longest task', (l) => time(l.run_seconds)],
    ['Steps in a task', (l) => many(l.run_steps)],
    ['Command time a day, all agents and people', (l) => time(l.compute_seconds_per_day)],
    ['When the server is busy', (l, plan, plans) => { const under = plans[plans.indexOf(plan) - 1]; return under ? `Ahead of ${under.name}` : 'Waits its turn'; }],
  ]],
];

/** The six lines on a plan's card, each as [strong part, the rest]. */
export function cardLines(plan, plans) {
  const l = plan.limits, last = plans.at(-1) === plan;
  return [
    [some(l.agents, 'agent'), ''],
    [some(l.agent_users, 'person', 'people'), 'a month per agent'],
    l.widgets === 'trial' ? ['Website chat widget', `for ${l.widget_trial_days} days`] : ['Website chat widget', 'on your site'],
    [some(l.automations, 'automation'), ''],
    [size(l.storage_mb), 'of storage'],
    l.daily_turns != null ? [some(l.daily_turns, 'model turn'), 'a day'] : last ? [some(l.agent_users_at_once, 'person', 'people'), 'answered at once'] : ['No daily limit', 'on model turns'],
  ];
}

/** An amount in cents: 50¢, $25, $12.40. */
export const money = (cents) => (cents > 0 && cents < 100 ? cents + '¢' : '$' + (cents % 100 ? (cents / 100).toFixed(2) : many(cents / 100)));

/** The model use a plan includes, as its card says it: [strong, rest]. Null when the plan names none. */
export function modelsLine(plan) {
  if (plan.models_cents == null) return null;
  return plan.models_cents ? [money(plan.models_cents) + ' of model use', 'included each month'] : ['Your own model', 'or top-up credit'];
}

/** The smallest plan that serves `people` a month on one agent; the largest when none does. */
export const planFor = (people, plans) => plans.find((p) => p.limits.agent_users == null || p.limits.agent_users >= people) || plans.at(-1);
