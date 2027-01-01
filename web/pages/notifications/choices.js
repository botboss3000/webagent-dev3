// The Settings part of the Notifications page (#/notifications/settings): for each type whether it is
// kept on the page and whether it goes to the person's phone, which agents notify at all, and each
// agent's own page (#/notifications/settings/<agent id>), where an agent may differ from the general
// choices. Only what differs is saved (GET and PUT /notifications/choices).
import { api } from '../../shell/api.js';
import { createSwitch } from '../../components/config-controls/config-controls.js';
import { createActionRow, createConfigList, createControlRow, createToggleRow } from '../../components/config-rows/config-rows.js';
import { el } from './conversation.js';
import { agentSettings, KINDS, SETTINGS } from './kinds.js';

const WAYS = [['page', 'This Page'], ['phone', 'Phone']];

/** Draws into `place` while the address is in Settings; `agents()` gives the person's `{id, name}`. */
export function createChoices({ place, agents }) {
  let saved = null;
  let drawn = '';

  const inSettings = () => window.location.hash === SETTINGS || window.location.hash.startsWith(SETTINGS + '/');
  const openAgent = () => decodeURIComponent(window.location.hash.slice(SETTINGS.length + 1));

  /** Saves one change: `edit(choices)` makes it. Changed elsewhere meanwhile: made again on what is there now. */
  async function save(edit) {
    for (let tries = 0; ; tries += 1) {
      const next = structuredClone({ revision: saved.revision, types: saved.types, agents: saved.agents });
      edit(next);
      try {
        saved = await api('/notifications/choices', 'PUT', next);
        // What the page shows and the number in the side menu follow the choices.
        window.dispatchEvent(new CustomEvent('v3-notices-changed'));
        return;
      } catch (error) {
        if (error.status !== 409 || tries) throw error;
        saved = await api('/notifications/choices');
      }
    }
  }

  /** What holds for a type at one place, for everything or for one agent. */
  function holds(known, way, agent) {
    const own = agent && saved.agents[agent]?.types?.[known.id]?.[way];
    return own ?? saved.types[known.id]?.[way] ?? known[way];
  }

  function setWay(choices, known, way, agent, on) {
    const types = agent ? ((choices.agents[agent] ||= {}).types ||= {}) : choices.types;
    const general = agent ? choices.types[known.id]?.[way] ?? known[way] : known[way];
    const ways = { ...types[known.id], [way]: on };
    // The same as what it follows: nothing of its own to keep.
    if (on === general) delete ways[way];
    types[known.id] = ways;
  }

  function typeRow(list, known, agent) {
    const [title, hint] = KINDS[known.id] || [known.id, ''];
    const { row, slot } = createControlRow(list, { title, hint });
    row.dataset.type = known.id;
    const ways = el('div', 'alerts-ways');
    const status = el('p', 'cfr-error');
    status.setAttribute('role', 'status');
    for (const [way, name] of WAYS) {
      const cell = el('div', 'alerts-way');
      cell.append(el('span', 'alerts-way-name', name));
      if (known[way] === 'always' || known[way] === 'never') {
        cell.append(el('span', 'alerts-way-fixed', known[way] === 'always' ? 'Always' : 'Not sent'));
      } else {
        const toggle = createSwitch({ label: title + ': ' + name, value: holds(known, way, agent), onChange: async (on) => {
          status.textContent = '';
          toggle.setDisabled(true);
          try {
            await save((choices) => setWay(choices, known, way, agent, on));
          } catch (error) {
            toggle.setValue(!on);
            status.textContent = error.message;
          }
          toggle.setDisabled(false);
        } });
        toggle.element.dataset.inlineSwitch = '';
        cell.append(toggle.element);
      }
      ways.append(cell);
    }
    slot.append(ways);
    row.append(status);
  }

  const isOn = (id) => saved.agents[id]?.on !== false;
  const setOn = (id, on) => save((choices) => { (choices.agents[id] ||= {}).on = on; });

  function group(title, text = '') {
    const section = el('section');
    section.append(el('h2', '', title));
    if (text) section.append(el('p', 'alerts-help', text));
    place.append(section);
    return createConfigList(section, { label: title });
  }

  function back(href, text) {
    const link = el('a', 'msg-back', '‹ ' + text);
    link.href = href;
    place.replaceChildren(link);
  }

  function general() {
    back('#/notifications', 'Notifications');
    const phone = el('p', 'alerts-help', 'A phone or computer gets something only when it is also switched on for that device. ');
    const devices = el('a', '', 'Notifications on your devices');
    devices.href = '#/account';
    phone.append(devices);
    place.append(phone);
    const agentTypes = group('From Your Agents');
    const appTypes = group('From The App');
    for (const known of saved.known) typeRow(known.agent ? agentTypes : appTypes, known);
    const list = group('Agents', 'An agent that is off sends nothing and keeps nothing here. Open one to choose what it sends.');
    for (const one of agents()) {
      const { row } = createToggleRow(list, { title: one.name, value: isOn(one.id), onSave: (on) => setOn(one.id, on) });
      row.dataset.agent = one.id;
      const own = el('a', 'alerts-agent-link', one.name);
      own.href = agentSettings(one.id);
      row.querySelector('.list-title').replaceChildren(own);
    }
  }

  function oneAgent(id) {
    back(SETTINGS, 'Notification settings');
    const name = agents().find((one) => one.id === id)?.name;
    if (!name) {
      place.append(el('h2', '', 'Notifications'), el('p', 'alerts-empty', 'This agent is not in your list of agents.'));
      return;
    }
    const list = group('Notifications From ' + name);
    const types = group('What It Sends & Where');
    const follow = () => { types.parentElement.inert = !isOn(id); types.parentElement.classList.toggle('alerts-off', !isOn(id)); };
    createToggleRow(list, { title: 'Notifications', hint: 'Off: it sends nothing to your devices and keeps nothing on the Notifications page', value: isOn(id),
      onSave: async (on) => { await setOn(id, on); follow(); } });
    for (const known of saved.known.filter((one) => one.agent)) typeRow(types, known, id);
    createActionRow(types, { title: 'Same as for all agents', hint: 'Takes back what you chose for this agent only', actions: [{ label: 'Use the general choices',
      onClick: async () => { await save((choices) => { if (choices.agents[id]) delete choices.agents[id].types; }); draw(); } }] });
    follow();
  }

  function draw() {
    const id = openAgent();
    if (id) oneAgent(id); else general();
  }

  /** Shows what the address names, read fresh when it is opened. */
  async function show() {
    place.hidden = !inSettings();
    const at = place.hidden ? '' : window.location.hash;
    if (at === drawn) return;
    drawn = at;
    place.replaceChildren();
    if (!at) return;
    place.append(el('p', 'alerts-empty', 'Loading…'));
    try {
      const [choices] = await Promise.all([api('/notifications/choices'), agents.ready()]);
      if (drawn !== at) return;
      saved = choices;
      draw();
    } catch (error) {
      if (drawn === at) place.replaceChildren(el('p', 'alerts-empty', error.message));
      drawn = '';
    }
  }

  window.addEventListener('hashchange', () => void show());
  return { show, forget: () => { saved = null; drawn = ''; place.replaceChildren(); } };
}
