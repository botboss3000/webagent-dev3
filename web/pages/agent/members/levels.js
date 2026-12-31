// The Levels and limits card: how many people this agent serves (within the owner's plan), new guests
// a day while visitors may use it, and one row per capability level that opens to its message limits.
// Limit and name edits go into the page's draft; adding, moving and deleting a level save at once
// (they change the ladder's shape). The returned function redraws on a changed shape, then shows the draft.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSelect} from '../../../components/config-controls/config-controls.js';
import {createConfigList, createTextRow} from '../../../components/config-rows/config-rows.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {besideOpenRows, createOpenRow} from '../../shared/settings-look/open-rows.js';
import {buttons, meta, recordCard, textRow} from '../../shared/settings-look/records.js';
import {levelRefusal} from '../visitor-level.js';
import {createLimitRow, mark, node} from './parts.js';

const LIMITS = [
  ['daily_turns', 'Messages per 24 hours', ' messages a day'],
  ['weekly_turns', 'Messages per 7 days', ' in 7 days'],
  ['monthly_turns', 'Messages per 30 days', ' in 30 days'],
  ['runs_at_once', 'Runs at once', ' at once'],
];
const PEOPLE = [
  ['max_users', 'agent_users', 'People in the last 30 days', 'At this limit new people are refused.'],
  ['max_users_at_once', 'agent_users_at_once', 'People at once', 'At this limit replies wait in line.'],
];
const order = levels => levels.order.map(id => levels.levels[id].name).join(', ');

export function createLevelsCard(stack, {agentId, agent, embed, draft, owned, saveLevels}) {
  const {card, say} = recordCard(stack, 'Levels and limits');
  const list = createConfigList(card, {label: 'Levels and limits'});
  list.classList.add('mode-list');
  const opened = new Set(); // levels left open, kept open across redraws
  let shape = '';
  let marks = []; // each shows the draft on one drawn row

  function limit(host, key, {title, label = title, hint, saved, placeholder, empty, about}) {
    const row = createLimitRow(host, {title, label, hint, value: draft.value(key, saved), placeholder, empty, disabled: !agent().can_manage,
      save: value => draft.set(key, value, {...about, saved, label: label + ' → ' + (value ?? 'no number')})});
    marks.push(() => {
      const value = draft.value(key, saved);
      row.setValue(value == null ? '' : String(value));
      mark(row.row, draft.has(key));
    });
    return row;
  }

  function draw() {
    const {capability_levels: levels, owner_limits, member_access: access, new_guests: guests} = agent();
    const plan = owner_limits || {};
    const visitors = !agent().private && draft.value('access/visitor_access', access.visitor_access === true);
    marks = [];
    list.replaceChildren();
    for (const [key, planKey, title, hint] of PEOPLE) {
      besideOpenRows(limit(list, 'access/' + key, {title, hint, saved: access[key] ?? undefined, about: {part: 'access', field: key},
        placeholder: plan[planKey] != null ? 'Plan: ' + plan[planKey] : 'No limit', empty: 'the plan’s limit'}));
    }
    if (visitors && embed()) {
      const now = guests && guests.last_24_hours + ' in the last 24 hours, up to ' + guests.per_day + ' a day'
        + (guests.per_day === guests.plan_limit ? ', the plan’s limit' : guests.own_limit == null ? ', the app’s default' : '') + '.';
      besideOpenRows(limit(list, 'guests', {title: 'New guests per day', hint: now || 'At this limit new visitors are asked to try later.',
        saved: embed().config.new_guests_per_day ?? undefined, about: {part: 'guests'}, placeholder: 'App limit', empty: 'the app’s limit'}));
    }
    for (const [index, id] of levels.order.entries()) drawLevel(id, index, levels, visitors);
    if (agent().can_manage) drawAdd(levels);
  }

  function drawLevel(id, index, levels, visitors) {
    const level = levels.levels[id];
    const custom = !['operator', 'member', 'visitor'].includes(id);
    const key = field => 'level/' + id + '/' + field;
    if (id === 'operator') {
      besideOpenRows(textRow(list, level.name, 'Sets up this agent and manages its members. No message limits.'));
      return;
    }
    if (id === 'visitor' && !visitors) {
      besideOpenRows(textRow(list, level.name, levelRefusal(agentId, agent(), id, level.name)?.text || 'Visitors can’t use this agent.'));
      return;
    }
    const row = createOpenRow(list, {id: 'member-level-' + id, title: level.name, hint: '', build: body => {
      const rows = createConfigList(body, {plain: true});
      const messages = agent().visitor_messages;
      const plan = agent().owner_limits || {};
      if (custom) {
        const name = createTextRow(rows, {title: 'Name', value: draft.value(key('name'), level.name), maxLength: 100, disabled: !agent().can_manage,
          hover: false, draft: true,
          onSave: async text => {
            if (!text.trim()) throw Error('A level needs a name.');
            draft.set(key('name'), text.trim(), {part: 'level', level: id, field: 'name', saved: level.name, label: level.name + ' → ' + text.trim()});
          }});
        marks.push(() => { name.setValue(draft.value(key('name'), level.name)); mark(name.row, draft.has(key('name'))); });
      }
      // A paying owner's plan starts the Visitor level's daily messages; the agent may raise it.
      const start = id === 'visitor' && messages?.paying ? plan.visitor_daily_turns : null;
      for (const [field, title] of LIMITS) {
        const daily = id === 'visitor' && field === 'daily_turns';
        limit(rows, key(field), {title, label: level.name + ' ' + title.toLowerCase(), saved: level[field] ?? undefined,
          about: {part: 'level', level: id, field},
          placeholder: daily && start != null ? String(start) : 'No limit',
          empty: daily && start != null ? start + ' a day' : 'no limit',
          hint: daily && start != null ? 'Starts at ' + start + ' with your plan. You can raise it.'
            : daily && messages?.now != null ? 'Now ' + messages.now + ' a day' + (messages.paying === false && messages.now === plan.visitor_daily_turns ? ', the plan’s limit' : '') + '.'
              : ''});
      }
      const guests = agent().new_guests;
      if (id === 'visitor' && guests) {
        body.append(meta('Guest chats are kept ' + guests.retention_days + ' days after their last use, then '
          + (guests.archive_days > 0 ? guests.archive_days + ' more days ' + (owned ? 'in the Guest archive.' : 'for the owner.') : 'deleted.')));
      }
      if (custom && agent().can_manage) body.append(levelButtons(body, id, index, levels));
      for (const paint of marks) paint();
    }});
    const fields = ['name', ...LIMITS.map(([field]) => field)];
    marks.push(() => {
      const values = LIMITS.map(([field, , unit]) => [draft.value(key(field), level[field] ?? undefined), unit]).filter(([value]) => value != null);
      row.head.querySelector('.list-title').textContent = draft.value(key('name'), level.name);
      row.head.querySelector('.list-hint').textContent = values.length ? values.map(([value, unit]) => value + unit).join(' · ') : 'No message limits';
      mark(row.head, fields.some(field => draft.has(key(field))));
    });
    row.head.querySelector('.mode-open').addEventListener('click', () => {
      if (row.element.classList.contains('expanded')) opened.add(id); else opened.delete(id);
    });
    if (opened.has(id)) row.open();
  }

  // Changes of the ladder's shape save at once, then the card is drawn again.
  const structural = async (change, extra) => { await saveLevels(change, extra); shape = ''; refresh(); };
  const button = (label, tone, run) => {
    const made = node('button', 'btn btn-sm ' + tone, label);
    made.type = 'button';
    made.addEventListener('click', async event => {
      requestTouchVibration(event);
      made.disabled = true;
      say('');
      try { await run(); } catch (error) { say(error.message, true); }
      made.disabled = false;
    });
    return made;
  };

  function levelButtons(body, id, index, levels) {
    const move = (label, step) => button(label, '', async () => {
      const swap = next => {
        const at = next.order.indexOf(id);
        [next.order[at], next.order[at + step]] = [next.order[at + step], next.order[at]];
      };
      const preview = structuredClone(levels);
      swap(preview);
      if (await confirmDialog({title: 'Change the level order?',
        text: 'New order: ' + order(preview) + '.\n\nIt saves only if each level still gets no more than the level above it.', approveLabel: 'Change order'})) {
        await structural(swap, {confirm_expansion: true});
      }
    });
    return buttons(index > 1 && move('Move up', -1), index < levels.order.length - 2 && move('Move down', 1),
      button('Delete level', 'btn-danger', async () => askReplacement(body, id, levels)));
  }

  /** Deleting a level asks where its members go. */
  function askReplacement(body, id, levels) {
    body.querySelector('.member-replace')?.remove();
    const box = node('div', 'member-form member-replace');
    const to = createSelect({label: 'Level for its members',
      options: levels.order.filter(other => other !== id && other !== 'operator').map(other => [other, levels.levels[other].name]), value: 'member'});
    box.append(node('span', '', 'Move its members to'), to.element, button('Cancel', '', async () => box.remove()),
      button('Delete', 'btn-danger', async () => {
        await saveLevels(next => { delete next.levels[id]; next.order = next.order.filter(other => other !== id); },
          {reassignments: {[id]: to.getValue()}, confirm_expansion: true});
        for (const entry of [...draft.entries.keys()]) if (entry.startsWith('level/' + id + '/')) draft.drop(entry);
        shape = '';
        refresh();
      }));
    body.append(box);
  }

  function drawAdd(levels) {
    createOpenRow(list, {id: 'member-level-add', title: 'Add a level', hint: 'Starts as a copy of the level under it.', build: body => {
      const form = node('form', 'member-form');
      const name = Object.assign(node('input', 'ac-input'), {placeholder: 'Name', required: true, maxLength: 100});
      const said = node('p', 'cfr-error');
      name.setAttribute('aria-label', 'New level name');
      said.setAttribute('role', 'alert');
      const above = createSelect({label: 'Place the new level above',
        options: levels.order.filter(id => id !== 'operator').map(id => [id, 'Above ' + levels.levels[id].name]), value: 'member'});
      const add = node('button', 'btn btn-sm btn-primary', 'Add');
      add.type = 'submit';
      form.append(name, above.element, add, said);
      form.addEventListener('submit', async event => {
        event.preventDefault();
        requestTouchVibration(event);
        add.disabled = true;
        said.textContent = '';
        try {
          const id = 'level_' + crypto.randomUUID().replaceAll('-', '');
          const under = above.getValue();
          await structural(next => {
            next.levels[id] = {...structuredClone(next.levels[under]), id, name: name.value.trim(), revision: 1};
            next.order.splice(next.order.indexOf(under), 0, id);
          });
        } catch (error) {
          said.textContent = error.message;
          add.disabled = false;
        }
      });
      body.append(form);
    }});
  }

  function refresh() {
    const {capability_levels: levels, member_access: access, new_guests: guests, visitor_messages: messages, can_manage: manage} = agent();
    const next = JSON.stringify([levels, access, guests, messages, manage, embed()?.config.new_guests_per_day,
      draft.value('access/visitor_access', access.visitor_access === true)]);
    if (next !== shape) { shape = next; draw(); }
    for (const paint of marks) paint();
  }
  return refresh;
}
