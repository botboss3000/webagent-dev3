// The People card: a table of everyone with an entry on this agent, with what they used and the limits
// of their level. A row opens to the person's level and Remove or Block; Add a person, by username, is in
// the table's footer. Owner first, then operators, the rest, blocked. People without access (no entry
// left, or a disabled account) show only after Show inactive.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSelect} from '../../../components/config-controls/config-controls.js';
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';
import {formatTokens} from '../../../components/models/chart-kit.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {_fmtTime as ago} from '../../sessions/js/adapter.js';
import {buttons, recordTable} from '../../shared/settings-look/records.js';
import {node} from './parts.js';

/** What everyone gets without being added, by who can use the agent. */
const automatic = agent => (agent.private ? ''
  : agent.member_access.visitor_access ? 'Everyone else with an account is a Member, and visitors get the Visitor level.'
    : 'Everyone else with an account is a Member.');
const blockedOf = member => member.relationship === 'revoked';
const ACCESS = {explicit: 'Added', app_login: 'By account', visitor: 'As a visitor', owner: 'Owner', none: 'None'};
const words = text => { const plain = String(text || '').replace(/_/g, ' '); return plain.charAt(0).toUpperCase() + plain.slice(1); };
const dollars = micros => (micros == null ? null : '$' + (micros / 1e6).toFixed(micros > 0 && micros < 1e4 ? 4 : 2));

/** Each message limit of `level` for one person: [limit, how many they sent in it, its words]. */
export function messageLimits(level, agent, sent) {
  if (!level || level.id === 'operator') return [];
  const plan = agent.owner_limits?.member_daily_turns;
  const daily = level.id === 'visitor' ? agent.visitor_messages?.now ?? level.daily_turns
    : Math.min(level.daily_turns ?? Infinity, plan ?? Infinity);
  return [[daily, sent?.day, 'a day'], [level.weekly_turns, sent?.week, 'in 7 days'], [level.monthly_turns, sent?.month, 'in 30 days']]
    .filter(([limit]) => Number.isFinite(limit));
}

export function createPeopleCard(stack, {agentId, agent, request, current}) {
  const path = '/agents/' + encodeURIComponent(agentId) + '/members';
  let inactive = false;
  let pages = 1;
  let first = null; // the last answer, for the levels, the owner and whether costs may show
  let next = null;
  let offered = ''; // the levels the form offers
  const press = (label, run) => {
    const button = node('button', 'btn btn-sm', label);
    button.type = 'button';
    button.addEventListener('click', event => { requestTouchVibration(event); run(button); });
    return button;
  };
  const names = () => first.capability_levels.order.map(id => [id, first.capability_levels.levels[id].name]);
  const update = body => request(path, 'PUT', body);
  const owner = member => member.user_id === first.owner_id;
  const idle = member => !blockedOf(member) && !owner(member)
    && (member.access_origin === 'none' || ['disabled', 'suspended', 'unreadable'].includes(member.account_status));
  const levelOf = member => first.capability_levels.levels[member.effective_level_id || member.capability_level_id];

  const adding = press('Add a person', () => { form.hidden = !form.hidden; adding.setAttribute('aria-expanded', String(!form.hidden)); if (!form.hidden) form.querySelector('input').focus(); });
  const more = press('Show more', () => { pages++; card.load(); });
  const hidden = press('', () => { inactive = !inactive; card.load(); });
  const form = node('form', 'member-form');
  form.hidden = more.hidden = hidden.hidden = adding.hidden = true;
  adding.setAttribute('aria-expanded', 'false');

  const card = recordTable(stack, 'People', {current, read, table: () => ({
    label: 'People', empty: 'Nobody yet', rowKey: member => member.user_id, min: 170, columns: columns(), detail, footer: [adding, more, hidden, form],
  })});
  return card;

  async function read() {
    first = await request(path);
    const members = [...(first.members || [])];
    next = first.next_offset;
    for (let page = 1; page < pages && next != null; page++) {
      const other = await request(path + '?offset=' + next);
      members.push(...(other.members || []));
      next = other.next_offset;
    }
    const rank = member => (blockedOf(member) ? 3 : owner(member) ? 0 : member.agent_operator === true ? 1 : 2);
    const active = members.filter(member => !idle(member));
    const asleep = members.length - active.length;
    card.say([active.length + (next != null ? '+' : '') + (active.length === 1 ? ' person.' : ' people.'), automatic(agent())].filter(Boolean).join(' '));
    drawForm();
    adding.hidden = !agent().can_manage;
    more.hidden = next == null;
    hidden.hidden = !asleep;
    hidden.textContent = inactive ? 'Hide inactive' : `Show inactive (${asleep})`;
    return (inactive ? members : active).sort((a, b) => rank(a) - rank(b));
  }

  function columns() {
    const usage = (key, value) => member => (member.usage ? value(member.usage[key]) : null);
    const costs = first.costs === true;
    return [
      {key: 'person', label: 'Person', main: true, value: member => member.display_name || member.username || member.user_id},
      {key: 'level', label: 'Level', width: 92, keep: true, value: level},
      {key: 'month', label: 'Messages', title: 'Messages sent in the last 30 days', width: 84, align: 'right', value: usage('messages', sent => (sent ? sent.month.toLocaleString() : null))},
      {key: 'limit', label: 'Limit', title: 'The message limit of their level that they are closest to', width: 136, value: limit},
      {key: 'tokens', label: 'Tokens', title: 'Tokens in and out in the last 30 days', width: 72, align: 'right',
        value: member => (member.usage ? formatTokens(member.usage.input_tokens + member.usage.output_tokens) : null)},
      costs && {key: 'cost', label: 'Cost', title: 'What the models cost in the last 30 days, where it is known', width: 72, align: 'right', value: usage('cost_micros', dollars)},
      {key: 'chats', label: 'Chats', width: 60, align: 'right', value: member => member.session_count?.toLocaleString() ?? null},
      {key: 'last', label: 'Last Message', width: 112, value: member => (member.last_message_at ? ago(member.last_message_at) : null)},
      {key: 'runs', label: 'Runs At Once', width: 120, align: 'right', value: member => levelOf(member)?.runs_at_once ?? 'Plan limit'},
      {key: 'from', label: 'From', width: 96, value: member => words(member.source_channel || 'web')},
      {key: 'access', label: 'Access', title: 'How they got access', width: 104, value: member => (blockedOf(member) ? 'Blocked' : ACCESS[owner(member) ? 'owner' : member.access_origin ?? 'explicit'] || words(member.access_origin))},
    ].filter(Boolean);
  }
  function level(member) {
    const text = member.account_status === 'unreadable' ? 'Unreadable' : blockedOf(member) ? 'Blocked' : owner(member) ? 'Owner' : idle(member) ? 'No access' : levelOf(member)?.name || member.effective_level_id;
    return blockedOf(member) ? node('span', 'member-alert', text) : text;
  }
  function limit(member) {
    if (blockedOf(member) || idle(member)) return null;
    const all = messageLimits(levelOf(member), agent(), member.usage?.messages);
    if (!all.length || owner(member)) return 'No limit';
    const said = ([most, sent, unit]) => (sent == null ? most.toLocaleString() : sent.toLocaleString() + ' of ' + most.toLocaleString()) + ' ' + unit;
    const closest = all.reduce((a, b) => ((b[1] || 0) / b[0] > (a[1] || 0) / a[0] ? b : a));
    const cell = node('span', closest[1] >= closest[0] ? 'member-alert' : '', said(closest));
    if (all.length > 1) cell.title = all.map(said).join(' · ');
    return cell;
  }

  function drawForm() {
    // Drawn again only when the levels to choose from changed.
    if (offered === (offered = JSON.stringify(names()))) return;
    const username = Object.assign(node('input', 'ac-input'), {placeholder: 'Exact username', required: true});
    username.setAttribute('aria-label', 'Exact app username');
    const chosen = createSelect({label: 'Level', options: names(), value: 'member'});
    const said = node('p', 'cfr-error');
    const add = node('button', 'btn btn-sm btn-primary', 'Add');
    add.type = 'submit';
    said.setAttribute('role', 'alert');
    form.replaceChildren(username, chosen.element, add, said);
    form.onsubmit = async event => {
      event.preventDefault();
      requestTouchVibration(event);
      const name = username.value.trim();
      const as = chosen.getValue();
      if (as === 'operator' && !(await confirmDialog({title: `Appoint ${name} as an Agent Operator?`,
        text: 'Operators can configure this agent and manage its members; only the owner appoints Operators.', approveLabel: 'Appoint'}))) return;
      add.disabled = true;
      said.textContent = '';
      try {
        const found = await request(path + '?username=' + encodeURIComponent(name));
        await update({user_id: found.user.user_id, level_id: as, blocked: false, expected_revision: 0});
        username.value = '';
        adding.click();
        await card.load();
      } catch (error) {
        said.textContent = error.message;
      }
      add.disabled = false;
    };
  }

  /** What a person's row opens to: who they are in the app, their level, and Remove or Block. */
  function detail(member) {
    const body = node('div', 'member-detail');
    if (member.account_status === 'unreadable') {
      body.append(node('p', 'record-meta', 'The record of this account is damaged. The account stays closed until an administrator of the app has it repaired.'));
      return body;
    }
    const blocked = blockedOf(member);
    const operator = member.agent_operator === true;
    const name = member.username || member.user_id;
    const now = member.effective_level_id || member.capability_level_id;
    body.append(node('p', 'record-meta', [name, member.message_count != null && member.message_count.toLocaleString() + ' messages in all, replies included'].filter(Boolean).join(' · ')));
    if (owner(member) || !agent().can_manage) return body;
    if (!blocked) {
      const row = createSelectRow(createConfigList(body, {plain: true}), {title: 'Level', hover: false, options: names(), value: now,
        onSave: async value => {
          const question = value === 'operator'
            ? {title: `Appoint ${name} as an Agent Operator?`, text: 'Operators can configure this agent and manage its members.', approveLabel: 'Appoint'}
            : operator ? {title: `End the Operator appointment of ${name}?`, text: 'They can no longer configure this agent or manage its members.',
              approveLabel: 'End appointment', danger: true} : null;
          if (question && !(await confirmDialog(question))) { row.setValue(now); return; }
          await update({user_id: member.user_id, level_id: value, blocked: false, expected_revision: member.revision});
          await card.load();
        }});
    }
    const act = (label, tone, block, text) => card.button(label, tone, async () => (
      (await confirmDialog({title: label + ' ' + name + '?', text, approveLabel: label, danger: !blocked}))
        ? update({user_id: member.user_id, level_id: null, blocked: block, expected_revision: member.revision}) : null));
    body.append(blocked
      ? buttons(act('Unblock', 'btn-primary', false, 'They get back the access this agent gives everyone.'))
      : buttons(act('Remove', '', false, 'This ends their assignment. They keep the access this agent gives everyone.'),
        act('Block', 'btn-danger', true, 'They cannot use this agent until unblocked.')));
    return body;
  }
}
