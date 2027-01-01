// The Settings part of the Notifications page (#/notifications/settings): for each type whether it is
// kept on the page, pops up in the open app and with which sound, and whether it goes to the
// person's phone, how long pop-ups stay, which agents notify at all, and each agent's own page (#/notifications/settings/<agent id>), where an agent may differ from the general
// choices. Only what differs is saved (GET and PUT /notifications/choices).
import { api } from '../../shell/api.js';
import { createSelect, createStepper, createSwitch } from '../../components/config-controls/config-controls.js';
import { createActionRow, createConfigList, createControlRow, createToggleRow } from '../../components/config-rows/config-rows.js';
import { button, el } from './conversation.js';
import { commonSound, play, setVolume, SOUNDS, volume } from '../../shell/pops/sound.js';
import { agentSettings, KINDS, SETTINGS } from './kinds.js';

const WAYS = [['page', 'This Page'], ['popup', 'Pop-Up'], ['phone', 'Phone']];
const STAYS = [['answer', 'What waits for your answer', 'Approvals, questions and people who ask for a person'], ['rest', 'Everything else', '']];
// Where a pop-up starts that is changed from "until I close it" to a set time, and the limits (choices.rs, STAY_RANGE).
const SET_TIME = 8;
const SHORTEST = 3;
const LONGEST = 600;

/** Draws into `place` while the address is in Settings; `agents()` gives the person's `{id, name}`. */
export function createChoices({ place, agents }) {
  let saved = null;
  let drawn = '';

  const inSettings = () => window.location.hash === SETTINGS || window.location.hash.startsWith(SETTINGS + '/');
  const openAgent = () => decodeURIComponent(window.location.hash.slice(SETTINGS.length + 1));

  /** Saves one change: `edit(choices)` makes it. Changed elsewhere meanwhile: made again on what is there now. */
  async function save(edit) {
    for (let tries = 0; ; tries += 1) {
      const next = structuredClone({ revision: saved.revision, types: saved.types, agents: saved.agents, stay: saved.stay, sound: saved.sound, quiet: saved.quiet, lock_approve: saved.lock_approve });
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
    const status = statusLine();
    const toggles = {};
    // What the page does not keep never pops up.
    const follow = () => toggles.popup?.setDisabled(holds(known, 'page', agent) === false);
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
          follow();
        } });
        toggles[way] = toggle;
        toggle.element.dataset.inlineSwitch = '';
        cell.append(toggle.element);
      }
      ways.append(cell);
    }
    follow();
    const general = () => commonSound(saved, known.id, agent);
    ways.append(soundPicker({ label: title + ': sound', status, own: () => (agent ? saved.agents[agent]?.types : saved.types)?.[known.id]?.sound || '', common: general,
      shared: agent ? 'Common sound' : 'Same as the app', onSave: (id) => save((choices) => {
        const types = agent ? ((choices.agents[agent] ||= {}).types ||= {}) : choices.types;
        types[known.id] = { ...types[known.id], sound: id || undefined };
      }) }));
    slot.append(ways);
    row.append(status);
  }

  function statusLine() {
    const status = el('p', 'cfr-error');
    status.setAttribute('role', 'status');
    return status;
  }

  /** A sound to choose, and a button to hear it. `shared` names the choice that follows `common()`; without it there is none. */
  function soundPicker({ label, status, own, common, shared = '', onSave }) {
    const box = el('div', 'alerts-sound');
    const names = Object.entries(SOUNDS).map(([id, [name]]) => [id, name]);
    const pick = createSelect({ label, options: [...(shared ? [['', `${shared} (${SOUNDS[common()][0]})`]] : []), ...names], value: own(), onChange: async (id) => {
      status.textContent = '';
      play(id || common());
      try { await onSave(id); } catch (error) { pick.setValue(own()); status.textContent = error.message; }
    } });
    const hear = button('▶', 'btn btn-quiet btn-icon', () => play(own() || common()));
    hear.setAttribute('aria-label', 'Play ' + label);
    box.append(pick.element, hear);
    return box;
  }

  function stayRow(list, [which, title, hint]) {
    const { row, slot } = createControlRow(list, { title, hint });
    row.dataset.stay = which;
    const box = el('div', 'alerts-stay');
    const status = statusLine();
    const now = () => saved.stay[which] ?? saved.defaults.stay[which];
    const set = async (seconds) => {
      status.textContent = '';
      try { await save((choices) => { choices.stay[which] = seconds; }); } catch (error) { status.textContent = error.message; }
      show();
    };
    const seconds = createStepper({ label: title + ': seconds', value: now() || SET_TIME, min: SHORTEST, max: LONGEST, unit: 's', onChange: (value) => void set(Number(value)) });
    const how = createSelect({ label: title, options: [['close', 'Until I close it'], ['time', 'For a set time']], onChange: (value) => void set(value === 'time' ? SET_TIME : 0) });
    const show = () => {
      how.setValue(now() ? 'time' : 'close');
      seconds.element.hidden = !now();
      if (now()) seconds.setValue(now());
    };
    show();
    box.append(how.element, seconds.element);
    slot.append(box);
    row.append(status);
  }

  function volumeRow(list) {
    const { slot } = createControlRow(list, { title: 'Volume on this device', hint: 'A browser stays silent until you first tap or click in the app' });
    const range = el('input', 'alerts-volume');
    range.type = 'range';
    range.min = 0;
    range.max = 100;
    range.step = 5;
    range.value = volume();
    range.setAttribute('aria-label', 'Volume on this device');
    range.addEventListener('change', () => { setVolume(Number(range.value)); play(saved.sound || saved.defaults.sound); });
    slot.append(range);
  }

  const quiet = () => saved.quiet || saved.defaults.quiet;
  const setQuiet = (change) => save((choices) => { choices.quiet = { ...(choices.quiet || saved.defaults.quiet), ...change }; });

  function timeRow(list, which, title) {
    const { row, slot } = createControlRow(list, { title });
    const status = statusLine();
    const input = el('input', 'ac-input alerts-time');
    input.type = 'time';
    input.value = quiet()[which];
    input.setAttribute('aria-label', 'Quiet hours: ' + title);
    input.addEventListener('change', async () => {
      status.textContent = '';
      // Half a time is no time: the saved one stays until the field holds a whole one.
      if (!input.value) return;
      try { await setQuiet({ [which]: input.value }); } catch (error) { input.value = quiet()[which]; status.textContent = error.message; }
    });
    // In a frame, so that it stays beside its name on a phone.
    const frame = el('span');
    frame.append(input);
    slot.append(frame);
    row.append(status);
    return row;
  }

  function quietHours() {
    const list = group('Quiet Hours', saved.time_zone ? 'In the time of ' + saved.time_zone.replaceAll('_', ' ') + ', the time zone of your account.' : 'In universal time (UTC), because your account has no time zone yet.');
    const rows = [];
    const follow = () => { for (const row of rows) row.hidden = !quiet().on; };
    createToggleRow(list, { title: 'Quiet hours', hint: 'No pop-ups, sounds or phone notifications. Everything waits on the Notifications page', value: quiet().on,
      onSave: async (on) => { await setQuiet({ on }); follow(); } });
    rows.push(timeRow(list, 'from', 'From'), timeRow(list, 'to', 'Until'),
      createToggleRow(list, { title: 'Let through what waits for your answer', hint: 'Approvals, questions and people who ask for a person', value: quiet().urgent, onSave: (urgent) => setQuiet({ urgent }) }).row);
    follow();
  }

  function onPhone() {
    const list = group('On Your Phone');
    createToggleRow(list, { title: 'Approve from the lock screen', hint: 'On: an approval that fits on the notification can be approved right there, also while the phone is locked. Off: it shows Review, which opens the app. Deny always works at once. iPhones show no buttons',
      value: saved.lock_approve, onSave: (on) => save((choices) => { choices.lock_approve = on; }) });
  }

  function soundRow(list, { title, hint, ...options }) {
    const { row, slot } = createControlRow(list, { title, hint });
    const status = statusLine();
    slot.append(soundPicker({ label: title, status, ...options }));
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
    const corner = group('Pop-Ups In The Open App', 'The app\u2019s own appear at the top left, your agents\u2019 at the top right. How long they stay:');
    for (const one of STAYS) stayRow(corner, one);
    soundRow(corner, { title: 'App sound', hint: 'For every type and agent without a sound of its own', own: () => saved.sound || saved.defaults.sound, common: () => saved.defaults.sound,
      onSave: async (id) => { await save((choices) => { choices.sound = id; }); draw(); } });
    volumeRow(corner);
    // A server of before these choices has neither.
    if (saved.defaults.quiet) { quietHours(); onPhone(); }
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
    const shared = () => saved.sound || saved.defaults.sound;
    soundRow(list, { title: 'Common sound', hint: 'For every type below without a sound of its own', shared: 'Same as the app', own: () => saved.agents[id]?.sound || '', common: shared,
      onSave: async (sound) => { await save((choices) => { (choices.agents[id] ||= {}).sound = sound || undefined; }); draw(); } });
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
