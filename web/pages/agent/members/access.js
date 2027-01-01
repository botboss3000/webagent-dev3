// The Access & Limits card: who can use this agent (Registered or Visitors), the shared link of the app
// and its address, then how many people it serves and its levels with their limits (levels.js). Edits go
// into the page's draft; the returned function shows the draft on the rows.
import {brand} from '../../../shared-assets/brand/brand.js';
import {createActionRow, createConfigList, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {besideOpenRows} from '../../shared/settings-look/open-rows.js';
import {agentChatPath} from '../../../shell/agent-address.js';
import {recordCard} from '../../shared/settings-look/records.js';
import {createLevelRows} from './levels.js';
import {mark} from './parts.js';

const WHO = [['registered', 'Registered'], ['visitors', 'Visitors']];

export function createAccessCard(stack, context) {
  const {card, say} = recordCard(stack, 'Access & Limits');
  const list = createConfigList(card, {label: 'Access & Limits'});
  list.classList.add('mode-list');
  // The server keeps a private agent private whatever is stored, so there is no choice to offer.
  const hint = context.agent().private ? 'This agent is private: only people added below can use it.' : '';
  say(hint);
  const showAccess = hint ? () => {} : createAccessRows(list, context);
  const showLevels = createLevelRows(list, context, (text, bad) => say(text || hint, bad));
  return () => { showAccess(); showLevels(); };
}

function createAccessRows(list, {agentId, agent, draft}) {
  const disabled = !agent().can_manage;
  const saved = key => agent().member_access[key] === true;
  const now = key => draft.value('access/' + key, saved(key));
  const set = (key, value, label) => draft.set('access/' + key, value, {saved: saved(key), label, part: 'access', field: key});
  const who = createSelectRow(list, {title: 'Who can use this agent', hint: ' ', options: WHO, disabled, draft: true,
    onSave: async value => set('visitor_access', value === 'visitors', 'Who can use this agent → ' + WHO.find(([id]) => id === value)[1])});
  const link = createToggleRow(list, {title: `Share a ${brand.name} link`, hint: ' ', disabled, draft: true,
    onSave: async on => set('share_link', on, `Share a ${brand.name} link → ` + (on ? 'on' : 'off'))});
  const address = location.origin + agentChatPath(agent().short_name || agentId);
  const copy = createActionRow(list, {title: 'Link to this agent', hint: address, hover: false, actions: [{label: 'Copy link', onClick: async () => {
    try { await navigator.clipboard.writeText(address); } catch { throw Error('Could not copy. Select the link instead.'); }
    copy.buttons[0].textContent = 'Copied';
    setTimeout(() => { copy.buttons[0].textContent = 'Copy link'; }, 1500);
  }}]});
  copy.row.classList.add('member-link');
  for (const row of [who, link, copy]) besideOpenRows(row);
  const hint = (row, text) => { row.row.querySelector('.list-hint').textContent = text; };
  return function show() {
    const visitors = now('visitor_access');
    const excluded = agent().owner_limits?.public_visitors === false;
    who.setValue(visitors ? 'visitors' : 'registered');
    hint(who, visitors ? 'Anyone, without an account too. People who sign in are Members.' : 'Everyone who signs in, as a Member.');
    link.setValue(now('share_link'));
    link.setDisabled(disabled || (excluded && !now('share_link')));
    hint(link, excluded ? 'The owner’s plan has no visitors through a link, only on your website widget.'
      : 'Visitors can chat through the link below. Off: only on your website widget.');
    link.row.hidden = !visitors;
    mark(who.row, draft.has('access/visitor_access'));
    mark(link.row, draft.has('access/share_link'));
  };
}
