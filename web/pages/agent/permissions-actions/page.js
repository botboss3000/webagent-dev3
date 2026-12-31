import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {mountActions} from '../../../components/actions/actions-list.js';
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';
import {buildConnectCard} from '../abilities/connect-assistant.js';
import {besideOpenRows} from '../../shared/settings-look/open-rows.js';
import {figureRow} from '../../shared/settings-look/settings-look.js';
import {repeatText} from './repeat-text.js';
import {buttons, json, label, meta, recordCard, recordList, recordsPage, when} from '../../shared/settings-look/records.js';

export {repeatText};

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});

/**
 * Permissions & Actions, in the settings look: where this person's own assistant connects, their
 * saved approvals for this agent (from "Remember this approval" on approval cards), their recorded
 * actions and how often it used each tool. Text-only DOM: tool arguments are untrusted. Every change
 * carries the revision the page was drawn from.
 */
export async function renderPermissionsActions(host, request, {agentId}) {
  const generation = (host._permissionsGeneration || 0) + 1;
  host._permissionsGeneration = generation;
  const current = () => host._permissionsGeneration === generation;
  const stack = recordsPage(host, 'Permissions & Actions');
  const scope = '/agents/' + encodeURIComponent(agentId);
  // The connect card takes this place once it is known, so the cards keep their order.
  const place = document.createComment('connect');
  stack.append(place);
  void drawConnect(place, request, agentId, current);
  recordList(stack, 'Saved approvals', {current, draw: (card) => drawApprovals(card, request, scope + '/saved-approvals')});
  const actions = recordCard(stack, 'Actions');
  const box = node('div');
  actions.say('Calls that must not happen twice.');
  actions.card.append(box);
  void mountActions(box, request, '/actions?agent=' + encodeURIComponent(agentId), {showSession: true, empty: 'None yet.',
    resolvePath: (id) => '/actions/' + encodeURIComponent(id) + '/resolve'});
  recordList(stack, 'Tool use', {current, draw: (card) => drawToolUse(card, request, scope + '/tool-use')});
}

// Their own assistant's addresses and connections; the card stays hidden while it has neither.
async function drawConnect(place, request, agentId, current) {
  try {
    const [summary, {mountConnectedAgents}] = await Promise.all([request('/agents/' + encodeURIComponent(agentId) + '/access-summary'),
      import('../../../components/connected-agents/connected-agents.js')]);
    const card = buildConnectCard(summary.outside_access?.addresses);
    if (!current()) return;
    card.hidden = !summary.outside_access?.addresses;
    place.replaceWith(card);
    await mountConnectedAgents(card, request, {agent: agentId, quiet: true});
    if (card.hidden) card.hidden = !card.querySelector('.connected-agents:not([hidden])');
  } catch {
    // Without the summary there is nothing to connect to.
  }
}

const times = (count) => (count === 1 ? 'once' : count + ' times');

/** Per-tool counters, added to as each of your runs with this agent ends. */
async function drawToolUse(card, request, path) {
  const tools = (await request(path)).tools || [];
  for (const tool of tools) {
    besideOpenRows({row: figureRow(card.drawn, tool.tool,
      [tool.asked ? 'asked you ' + times(tool.asked) : '', tool.saved ? tool.saved + ' by saved approval' : '', repeatText(tool.repeats),
        tool.last_used_at ? 'last ' + when(tool.last_used_at) : ''].filter(Boolean).join(' · '),
      tool.calls + (tool.calls === 1 ? ' call' : ' calls'))});
  }
  card.say(tools.length ? 'Counted when a run ends.' : 'None yet.');
}

async function drawApprovals(card, request, path) {
  const data = await request(path);
  const entries = [...(data.entries || [])].sort((a, b) => (b.created_ms || 0) - (a.created_ms || 0));
  const send = (id, body) => request(path + '/' + encodeURIComponent(id), 'POST', {expected_revision: data.revision, ...body});
  for (const entry of entries) {
    const row = card.open({title: entry.tool, hint: (entry.match === 'any' ? 'Any values' : 'These values') + ' · ' + (entry.reach === 'agent' ? 'all my chats' : 'one chat'),
      badge: entry.lapsed ? 'Lapsed' : '', tone: 'warning', build: (body) => approvalBody(body, card, entry, data, send)});
    // A lapsed one opens: it needs approving again.
    if (entry.lapsed) row.open();
  }
  card.say(data.enabled ? (entries.length ? 'Matching calls run without asking.' : 'None yet. Tick “Remember this approval” on an approval card.')
    : 'Switched off for this app: kept, but not used.');
}

// One saved approval opened: its values, and its match and reach to change together.
function approvalBody(body, card, entry, data, send) {
  if (entry.lapsed) body.append(node('p', 'record-meta', 'The tool’s permission changed, so this is not used until you approve it again.'));
  body.append(meta(entry.reach === 'chat' && entry.session_id ? 'chat ' + String(entry.session_id).slice(0, 8) : '',
    'saved ' + when((entry.created_ms || 0) / 1000), entry.via === 'page' ? 'approved again here' : ''));
  if (entry.match === 'values') {
    body.append(label('Values'), json(entry.fixed));
    if (Array.isArray(entry.free) && entry.free.length) body.append(meta('Free: ' + entry.free.join(', ')));
  }
  const list = createConfigList(body, {plain: true});
  const next = {match: entry.match, reach: entry.reach};
  const change = card.button('Save change', entry.lapsed ? '' : 'btn-primary', () => send(entry.id, {action: 'change', ...next}));
  change.disabled = true;
  const pick = (title, key, options) => createSelectRow(list, {title, hover: false, options, value: entry[key], draft: true,
    onSave: async (value) => { next[key] = value; change.disabled = next.match === entry.match && next.reach === entry.reach; }});
  // "These values" is offered only while the entry still holds its values.
  pick('Match', 'match', [...(entry.match === 'values' ? [['values', 'These values']] : []), ['any', 'Any values']]);
  pick('Where', 'reach', [['chat', 'This chat'], ...(data.agent_wide || entry.reach === 'agent' ? [['agent', 'This agent, all my chats']] : [])]);
  body.append(buttons(
    card.button('Revoke', 'btn-danger', async () => (await confirmDialog({title: 'Revoke the saved approval for “' + entry.tool + '”?', text: 'Matching calls will ask again.',
      approveLabel: 'Revoke', danger: true})) ? send(entry.id, {action: 'revoke'}) : null),
    entry.lapsed && card.button('Approve again', 'btn-primary', async () => (await confirmDialog({title: 'Approve “' + entry.tool + '” again?',
      text: 'It uses the permission the tool has now. Matching calls will run without asking.', approveLabel: 'Approve again'})) ? send(entry.id, {action: 'reapprove'}) : null),
    change));
}
