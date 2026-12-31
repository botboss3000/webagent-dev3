// An agent's Dashboard: its profile card (profile.js), then its figures. For the people who run the
// agent: today's limit notices, the owner's plan limits across all their agents, this agent's usage
// per model, its people against its limits and the plan. Everyone else sees only the profile card: the
// figures route answers only owners and administrators. Fetched on open and on Refresh; no timer.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {renderPlanPanel} from '../../../components/plan-panel/plan-panel.js';
import {planAddress} from '../../../components/plan-panel/payment.js';
import {createConfigList} from '../../../components/config-rows/config-rows.js';
import {figureRow, lookHero} from '../../shared/settings-look/settings-look.js';
import {mountProfile} from './profile.js';

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const number = value => Number(value || 0).toLocaleString();
const count = (value, one, many = one + 's') => number(value) + ' ' + (Number(value) === 1 ? one : many);
const time = seconds => new Date(seconds * 1000).toLocaleTimeString(undefined, {hour: 'numeric', minute: '2-digit'});
const day = seconds => new Date(seconds * 1000).toLocaleDateString(undefined, {month: 'short', day: 'numeric'});
// Monthly totals turn over on the UTC calendar month.
const utcDay = seconds => new Date(seconds * 1000).toLocaleDateString(undefined, {month: 'short', day: 'numeric', timeZone: 'UTC'}) + ' (UTC)';
const minutes = seconds => (seconds >= 7200 ? (seconds / 3600).toFixed(1).replace(/\.0$/, '') + ' h' : Math.round(seconds / 60) + ' min');
const megabytes = bytes => number(Math.ceil(Number(bytes || 0) / 1048576)) + ' MB';
const dollars = micros => '$' + (Number(micros) / 1e6).toFixed(Number(micros) < 1e5 ? 4 : 2);

/** A card in `stack`: its title, then one list of figure rows. */
function section(stack, title) {
  const card = node('section', 'card');
  card.append(node('h2', 'card-title', title));
  const list = createConfigList(card, {label: title});
  stack.append(card);
  return {card, list};
}

/** A line under a card: `text`, then a link. */
function note(card, text, link, href) {
  const line = node('p', 'card-note', text + ' ');
  line.append(Object.assign(node('a', '', link), {href}), '.');
  card.append(line);
}

/** "3 of 10" with its share, or "3 · no limit". */
function against(meter, format = number) {
  const limit = meter?.limit;
  if (limit == null) return [format(meter?.used) + ' · no limit', null];
  return [format(meter.used) + ' of ' + format(limit), limit > 0 ? Number(meter.used || 0) / limit : 1];
}

/** One period's usage per model, with its total first. */
function usage(list, rows, empty) {
  if (!rows.length) { figureRow(list, empty, '', ''); return; }
  const sum = key => rows.reduce((total, item) => total + Number(item[key] || 0), 0);
  const priced = rows.filter(item => item.cost_micros != null);
  const hint = item => number(item.input_tokens) + ' tokens in · ' + number(item.output_tokens) + ' out' + (item.compute_ms ? ' · ' + minutes(item.compute_ms / 1000) + ' of commands' : '');
  const value = (calls, cost) => count(calls, 'turn') + (cost == null ? '' : ' · ' + dollars(cost));
  if (rows.length > 1) {
    figureRow(list, 'All models', hint({input_tokens: sum('input_tokens'), output_tokens: sum('output_tokens'), compute_ms: sum('compute_ms')}),
      value(sum('calls'), priced.length ? priced.reduce((total, item) => total + item.cost_micros, 0) : null));
  }
  for (const item of rows) figureRow(list, item.model || 'Unknown model', hint(item), value(item.calls, item.cost_micros));
}

function drawNotices(stack, data) {
  if (!data.notices?.length) return;
  const {card, list} = section(stack, 'Limit notices today');
  card.classList.add('dash-notices');
  for (const notice of data.notices) figureRow(list, notice.message, '', notice.severity === 'warning' ? 'Limit reached' : 'Nearly reached').dataset.severity = notice.severity;
}

function drawShared(stack, data) {
  if (!data.shared) return;
  const {list} = section(stack, data.viewer_is_owner ? 'Your plan, across all your agents' : 'The owner\'s plan, across all their agents');
  figureRow(list, 'Runs going at once', 'Runs on all the agents, now.', ...against(data.shared.runs_at_once));
  figureRow(list, 'Command time today', 'Commands, sandbox and browser. Resets ' + day(data.resets.day) + ' at ' + time(data.resets.day) + '.',
    ...against(data.shared.compute_seconds_today, minutes));
  // Storage is the owner's own account; another viewer gets none.
  const storage = data.shared.storage_bytes;
  if (storage) {
    figureRow(list, 'Storage', storage.checked_at ? 'Measured ' + day(storage.checked_at) + ' ' + time(storage.checked_at) + '.' : 'Your chats, files and folders.',
      ...(storage.used == null ? ['Not measured yet', null] : against({used: storage.used, limit: storage.limit}, megabytes)));
  }
  figureRow(list, 'Agents owned', '', ...against(data.shared.agents_owned));
  const automations = data.shared.automations_per_person?.limit;
  figureRow(list, 'Automations', automations == null ? 'No limit on scheduled tasks and event triggers.'
    : 'Each person may keep this many scheduled tasks and event triggers on these agents.', automations == null ? 'No limit' : 'Up to ' + number(automations));
}

function drawUsage(stack, data) {
  usage(section(stack, 'This agent today').list, data.usage.today || [], 'No model use yet today.');
  const {list} = section(stack, 'This agent this month');
  usage(list, data.usage.month || [], 'No model use yet this month.');
  figureRow(list, 'Resets', '', utcDay(data.resets.month));
}

function drawPeople(stack, data, agentId) {
  const {card, list} = section(stack, 'People using this agent');
  figureRow(list, 'People in the last 30 days', 'Members and visitors with a message here. New people are refused at the limit; those counted keep working.',
    ...against(data.users.last_30_days));
  figureRow(list, 'People at once', 'People with a run going or waiting in line now. Past the limit new people wait in line; nobody is refused.',
    ...against(data.users.at_once));
  for (const level of data.users.levels || []) {
    if (level.operator) continue;
    const limits = [level.runs_at_once != null && level.runs_at_once + ' runs at once', level.daily_turns != null && level.daily_turns + ' messages a day',
      level.weekly_turns != null && level.weekly_turns + ' in 7 days', level.monthly_turns != null && level.monthly_turns + ' in 30 days'].filter(Boolean);
    figureRow(list, level.name, limits.length ? limits.join(' · ') : 'No message limits.', count(level.users, 'person', 'people'));
  }
  note(card, 'Levels and their limits are edited on', 'Members and access', '#/agents/' + encodeURIComponent(agentId) + '/members');
}

function drawPlan(stack, data, billing) {
  if (!data.plan) return;
  const card = node('section', 'card');
  const panel = node('div');
  card.append(node('h2', 'card-title', 'Plan'), panel);
  renderPlanPanel(panel, {plan: data.plan, billing});
  // The plan panel's rows take the card's row look.
  panel.firstChild.classList.add('cfr-list');
  for (const item of panel.querySelectorAll('.plan-row')) item.classList.add('cfr-row', 'cfr-no-hover');
  // Money figures belong to the viewer's own plan; another viewer's billing is never read.
  if (billing?.configured) note(card, 'Buying a plan or credit, and your billing details, are in', 'Manage account', planAddress());
  stack.append(card);
}

export async function renderDashboard(host, request, {agentId}) {
  const generation = (host._dashboardGeneration || 0) + 1;
  host._dashboardGeneration = generation;
  const current = () => host._dashboardGeneration === generation;
  // The page and its profile card are drawn once; a refresh keeps the figures until new ones arrive.
  let page = host.querySelector('.dash-page');
  if (!page) {
    page = node('div', 'dash-page');
    const status = node('p', 'dash-status', 'Loading…');
    status.setAttribute('role', 'status');
    const figures = node('div', 'grid grid-stacked');
    page.append(lookHero(page, 'Dashboard'), figures, status);
    host.replaceChildren(page);
    void mountProfile(host, page, figures, request, {agentId});
  }
  const stack = page.querySelector('.grid');
  const status = page.querySelector('.dash-status');
  if (stack.childElementCount) status.firstChild.textContent = 'Refreshing…';
  const refresh = node('button', 'btn btn-sm', 'Refresh');
  refresh.type = 'button';
  refresh.addEventListener('click', event => { requestTouchVibration(event); void renderDashboard(host, request, {agentId}); });
  let data;
  let billing = null;
  try {
    data = await request('/agents/' + encodeURIComponent(agentId) + '/dashboard');
    if (data.viewer_is_owner) billing = await request('/billing').catch(() => null);
  } catch (error) {
    if (!current()) return;
    stack.replaceChildren();
    // The figures are for the agent's owner and administrators; anyone else sees only the profile card.
    if (error.status === 403) status.replaceChildren();
    else status.replaceChildren('Dashboard unavailable: ' + error.message, refresh);
    return;
  }
  if (!current()) return;
  const next = document.createDocumentFragment();
  drawNotices(next, data); drawShared(next, data); drawUsage(next, data); drawPeople(next, data, agentId); drawPlan(next, data, billing);
  stack.replaceChildren(next);
  status.replaceChildren('Updated ' + time(Date.now() / 1000), refresh);
}
