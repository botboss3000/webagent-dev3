// Outside agents (docs/outside-agents/access.md, 8.2): the switches that let assistants such as
// Claude or ChatGPT use this agent for the people of one capability level, and how those people
// connect, which is the same at every level. The switches join the page's draft; the server sends the addresses.
import { brand } from '../../../shared-assets/brand/brand.js';
import { createConfigList, createToggleRow } from '../../../components/config-rows/config-rows.js';
import { lookCard } from '../settings-look/settings-look.js';
import { mountConnectedAgents } from '../../../components/connected-agents/connected-agents.js';
import { WAYS, addressList, ownAddresses } from './connect-assistant.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** Whether the Tool guard holds critical tools at a level, and why not: 'on', 'agent' (the agent's
 *  own setting), 'level', or the name of the level above that switched it off. The server counts a
 *  guard as off when a level of the ladder down to this one switches it off and none says on. */
export function toolGuard(data, levelId) {
  if (['off', 'record'].includes(data.settings?.task_progress?.critical_guard)) return 'agent';
  const { order = [], levels = {} } = data.capability_levels || {};
  const chain = order.slice(0, order.indexOf(levelId) + 1);
  const own = id => levels[id]?.runtime?.critical_guard;
  if (chain.some(id => own(id) === true) || !chain.some(id => own(id) === false)) return 'on';
  return own(levelId) === false ? 'level' : levels[chain.find(id => own(id) === false)].name;
}

const guardText = guard => guard === 'on'
  ? 'The Tool guard is on for this level: tools marked as critical always ask the person first, whichever way the assistant came in.'
  : 'The Tool guard is off ' + ({ level: 'for this level (Runtime section above)', agent: 'for this whole agent (Task Progress ability)' }[guard]
    || 'here because the ' + guard + ' level switched it off (its Runtime section)')
    + ': critical tools are treated like any other tool, and in Auto mode nothing asks the person first.';

/** The card for one level: {element, refresh}. `refresh()` follows a change of the Tool guard. */
export function buildOutsideAccess({ data, levelId, scope, request }) {
  const facts = data.outside_agents;
  const level = () => data.capability_levels.levels[levelId];
  const isOn = way => level().outside_access?.[way] === true;
  const card = lookCard({ title: 'Outside agents', className: 'oa-card',
    hint: 'Let assistants such as Claude or ChatGPT use this agent, for people at the ' + (level().name || levelId) + ' level.' });
  if (!facts.enabled) {
    const off = node('p', 'oa-note is-warning', 'Outside agents are switched off for the whole app, so nobody can connect. ');
    if (facts.can_switch) {
      const link = node('a', '', 'App → All Settings');
      link.href = '/app?tab=app&appView=all-settings';
      off.append('As an administrator you can switch them on under ', link, ' (search “outside agents”).');
    } else off.append('Only an administrator of this app can switch them on, under App → All Settings.');
    card.body.append(off);
  } else if (!facts.addresses) {
    card.body.append(node('p', 'oa-note is-warning', 'This app has no public https address yet, so an assistant cannot reach it. Whoever runs the server has to set one.'));
  }

  const list = createConfigList(card.body, { label: 'Ways in for outside agents' });
  for (const way of WAYS) {
    // While the app-wide switch is off a way can only be closed.
    const row = createToggleRow(list, { title: way.title, hint: way.hint, value: isOn(way.id), disabled: !facts.enabled && !isOn(way.id), draft: true,
      onSave: async on => {
        const next = structuredClone(level());
        next.outside_access = { ...next.outside_access, [way.id]: on };
        const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
          { expected_revision: data.capability_levels.revision, level: next });
        data.capability_levels = saved.capability_levels;
        if (!on && !facts.enabled) row.setDisabled(true);
        refresh();
      } });
    if (way.id !== 'mcp_tools') continue;
    row.row.append(node('p', 'oa-warning', 'Take care: a connected assistant decides by itself which of these tools to run, also the ones that change or send things, '
      + 'and it can read whatever they read, such as the person’s other chats and notes. Switch this on only for people you trust with every tool of this level.'
      + (levelId === 'operator' && facts.administrator_tools ? ' For administrators this includes the administrator tools.' : '')));
  }
  const guard = node('p', 'oa-note');
  guard.setAttribute('role', 'status');
  card.body.append(guard);
  if (levelId === 'visitor') card.body.append(node('p', 'oa-note', facts.visitors
    ? 'Anyone who has a link can use this agent without an account, within the guest limits.'
    : `Visitors cannot use this yet. On Members and access, let visitors use this agent and switch on the shared ${brand.name} link; this also needs open sign-up in the app and visitors in the owner’s plan. A website widget alone is not enough.`));
  card.body.append(node('p', 'oa-note', 'Every plan includes this. What an assistant does here counts toward this level’s limits and the agent owner’s plan, like chats in the app.'));

  const connect = node('div', 'oa-connect');
  card.body.append(connect);
  // Who is connected is the same at every level too. It acts at once, apart from the page's draft.
  const connected = node('div', 'oa-connected');
  card.body.append(connected);
  connected.append(node('h3', 'oa-connect-title', 'Connected now'),
    node('p', 'oa-note', 'Every assistant connected to this agent, at any level. Cancel and Create a token take effect at once.'));
  const said = node('p', 'oa-note');
  said.setAttribute('role', 'status');
  connected.append(said);
  mountConnectedAgents(connected, request, { agent: data.agent_id }).then(() => said.remove(), error => { said.textContent = 'The list could not be loaded: ' + error.message; });
  function refresh() {
    const state = toolGuard(data, levelId);
    guard.textContent = guardText(state);
    guard.classList.toggle('is-warning', state !== 'on');
    connect.replaceChildren();
    if (!facts.enabled || !facts.addresses) return;
    const { common, mcp, a2a } = facts.addresses;
    connect.append(node('h3', 'oa-connect-title', 'How people connect'),
      node('p', 'oa-note', 'Give people one of these links. They add it in their assistant (in Claude and ChatGPT, as a custom connector); it opens a page of this app where they sign in and press Allow, '
        + 'or continue as a visitor where that is allowed. After 30 days they do that again. The links are the same for every level.'));
    if (!WAYS.some(way => isOn(way.id))) connect.append(node('p', 'oa-note is-warning', 'No way is switched on for this level yet, so its people cannot connect.'));
    else if (isOn('mcp_agent') && isOn('mcp_tools')) connect.append(node('p', 'oa-note', 'Both MCP ways are on for this level: the person chooses on that page whether the assistant asks this agent or uses its tools.'));

    connect.append(node('h4', 'oa-link-title', `Common ${brand.name} link`),
      node('p', 'oa-note', 'One link for every agent in this app. The person finds this agent by its name on the page.'),
      addressList([{ use: 'For Claude, ChatGPT and other MCP assistants', address: common }]));
    const found = createConfigList(connect, { label: `Common ${brand.name} link setting` });
    createToggleRow(found, { title: 'Can be found by name', value: facts.findable === true, draft: true,
      hint: 'Anyone who opens the common link can find this agent by its name. People who are not signed in find it only while it allows visitors. Switched off, only people who can already use this agent find it, after they sign in.',
      onSave: async on => {
        await request('/models' + scope + '/findable', 'PUT', { findable: on });
        facts.findable = on;
      } });

    connect.append(node('h4', 'oa-link-title', 'This agent’s own link'));
    const named = node('p', 'oa-note', 'Leads straight to this agent. It is made from the short name ');
    const profile = node('a', '', 'Identity, Profile');
    profile.href = '/app?tab=agents&agent=' + encodeURIComponent(data.agent_id) + '&agentView=identity&identitySection=profile';
    named.append(node('strong', '', facts.short_name || ''), ', which you can change under ', profile, '.');
    connect.append(named, ownAddresses({ mcp, a2a: isOn('a2a') ? a2a : '' }));
  }
  refresh();
  return { element: card.element, refresh };
}
