// The People card: everyone with an entry on this agent, each opening to their level, counts and
// Remove or Block, and adding a person by username. Owner first, then operators, the rest, blocked.
// People without access (no entry left, or a disabled account) show only after Show inactive.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSelect} from '../../../components/config-controls/config-controls.js';
import {createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {_fmtTime as ago} from '../../sessions/js/adapter.js';
import {buttons, meta, recordFoot, recordList} from '../../shared/settings-look/records.js';
import {count, node} from './parts.js';

/** What everyone gets without being added, by who can use the agent. */
const automatic = agent => (agent.private ? ''
  : agent.member_access.visitor_access ? 'Everyone else with an account is a Member, and visitors get the Visitor level.'
    : 'Everyone else with an account is a Member.');
const blockedOf = member => member.relationship === 'revoked';

export function createPeopleCard(stack, {agentId, agent, request, current}) {
  const path = '/agents/' + encodeURIComponent(agentId) + '/members';
  let inactive = false;
  let pages = 1;
  const card = recordList(stack, 'People', {current, draw});
  const foot = recordFoot(card.card);
  async function draw() {
    const first = await request(path);
    const members = [...(first.members || [])];
    let next = first.next_offset;
    for (let page = 1; page < pages && next != null; page++) {
      const more = await request(path + '?offset=' + next);
      members.push(...(more.members || []));
      next = more.next_offset;
    }
    const levels = first.capability_levels;
    const names = levels.order.map(id => [id, levels.levels[id].name]);
    const update = body => request(path, 'PUT', body);
    if (agent().can_manage) card.open({id: 'add', title: 'Add a person', hint: 'By their exact username.', build: body => addForm(body, names, update)});
    const owner = member => member.user_id === first.owner_id;
    const idle = member => !blockedOf(member) && !owner(member)
      && (member.access_origin === 'none' || ['disabled', 'suspended'].includes(member.account_status));
    const rank = member => (blockedOf(member) ? 3 : owner(member) ? 0 : member.agent_operator === true ? 1 : 2);
    const active = members.filter(member => !idle(member));
    const shown = (inactive ? members : active).sort((a, b) => rank(a) - rank(b));
    for (const member of shown) drawPerson(member, {owner: owner(member), idle: idle(member), names, levels, update});
    card.say([active.length + (next != null ? '+' : '') + (active.length === 1 ? ' person.' : ' people.'), automatic(agent())].filter(Boolean).join(' '));
    const hidden = members.length - active.length;
    foot.set([
      next != null && ['Show more', () => { pages++; return card.load(); }],
      hidden > 0 && [inactive ? 'Hide inactive' : `Show inactive (${hidden})`, () => { inactive = !inactive; return card.load(); }],
    ]);
  }
  function addForm(body, names, update) {
    const form = node('form', 'member-form');
    const username = Object.assign(node('input', 'ac-input'), {placeholder: 'Username', required: true});
    username.setAttribute('aria-label', 'Exact app username');
    const level = createSelect({label: 'Level', options: names, value: 'member'});
    const said = node('p', 'cfr-error');
    const add = node('button', 'btn btn-sm btn-primary', 'Add');
    add.type = 'submit';
    said.setAttribute('role', 'alert');
    form.append(username, level.element, add, said);
    form.addEventListener('submit', async event => {
      event.preventDefault();
      requestTouchVibration(event);
      const name = username.value.trim();
      const chosen = level.getValue();
      if (chosen === 'operator' && !(await confirmDialog({title: `Appoint ${name} as an Agent Operator?`,
        text: 'Operators can configure this agent and manage its members; only the owner appoints Operators.', approveLabel: 'Appoint'}))) return;
      add.disabled = true;
      said.textContent = '';
      try {
        const found = await request(path + '?username=' + encodeURIComponent(name));
        await update({user_id: found.user.user_id, level_id: chosen, blocked: false, expected_revision: 0});
        await card.load();
      } catch (error) {
        said.textContent = error.message;
      }
      add.disabled = false;
    });
    body.append(form);
  }
  function drawPerson(member, {owner, idle, names, levels, update}) {
    const blocked = blockedOf(member);
    const operator = member.agent_operator === true;
    const name = member.username || member.user_id;
    const shown = member.display_name || name;
    const level = member.effective_level_id || member.capability_level_id;
    const badge = blocked ? 'Blocked' : owner ? 'Owner' : idle ? 'No access' : levels.levels[level]?.name || level;
    card.open({id: member.user_id, title: shown, badge, tone: blocked ? 'danger' : '',
      hint: [name !== shown ? name : '', member.last_message_at ? 'last message ' + ago(member.last_message_at) : 'no messages yet'].filter(Boolean).join(' · '),
      build: body => {
        if (!owner && !blocked) {
          const row = createSelectRow(createConfigList(body, {plain: true}), {title: 'Level', hover: false, options: names, value: level,
            onSave: async value => {
              const question = value === 'operator'
                ? {title: `Appoint ${name} as an Agent Operator?`, text: 'Operators can configure this agent and manage its members.', approveLabel: 'Appoint'}
                : operator ? {title: `End the Operator appointment of ${name}?`, text: 'They can no longer configure this agent or manage its members.',
                  approveLabel: 'End appointment', danger: true} : null;
              if (question && !(await confirmDialog(question))) { row.setValue(level); return; }
              await update({user_id: member.user_id, level_id: value, blocked: false, expected_revision: member.revision});
              await card.load();
            }});
        }
        body.append(meta(count(member.session_count ?? 0, 'chat', 'chats'), count(member.message_count ?? 0, 'message', 'messages'),
          'from ' + (member.source_channel || 'web').replace(/_/g, ' ')));
        if (owner) return;
        const act = (label, tone, block, text) => card.button(label, tone, async () => (
          (await confirmDialog({title: label + ' ' + name + '?', text, approveLabel: label, danger: !blocked}))
            ? update({user_id: member.user_id, level_id: null, blocked: block, expected_revision: member.revision}) : null));
        body.append(blocked
          ? buttons(act('Unblock', 'btn-primary', false, 'They get back the access this agent gives everyone.'))
          : buttons(act('Remove', '', false, 'This ends their assignment. They keep the access this agent gives everyone.'),
            act('Block', 'btn-danger', true, 'They cannot use this agent until unblocked.')));
      }});
  }
  return card;
}
