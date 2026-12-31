// The Abilities page's draft: its settings wait for Save. The page keeps making the requests it
// always made; the draft answers the ones that save a setting, lays them over what the page reads
// back, and sends them when Save is pressed. Forms with a button of their own (connections, sign-ins,
// Main Chat) and every read go straight through. It also holds what the page edits outside the
// abilities: prompt texts, the chat modes' texts (identity), the attachment limits (chat settings) and
// the duplicate tool results switch, each sent with the same Save.

import {diffPaths, getAt, setAt} from '../../../components/appearance/appearance-model.js';
import {MODE_FIELDS, modeChange, modesOf} from '../agent-models/mode-rules.js';
import {MAIN, promptTitle} from './prompt-names.js';

/** Under the save pill when a change is held back, and when a save met someone else's. */
export const HELD = 'Someone else changed some of these settings meanwhile, so your change to them is not sent. Make it again to use yours, or undo it.';
export const CONFLICT = 'Some settings changed elsewhere. The changes listed here are not saved yet: check them, then press Save again.';

const LEVEL = /\/capability-levels\/([^/?]+)$/;
const SETTING = /\/abilities\/([^/]+)(?:\/(visibility|skill-visibility|settings)|\/tools\/([^/]+)\/(mode|execution|result-deduplication)|\/skills\/([^/]+)\/(visibility))$/;
const SLOTS = /\/slots$/, SLOT = /\/slots\/([^/]+)$/;
const PERMISSIONS = /\/ability-permissions$/;
// Whether outside agents' people find this agent by name (connections/outside-access.js).
const FINDABLE = /\/findable$/;
const MAPS = ['ability_exposure', 'tool_exposure', 'skill_exposure', 'tool_permissions', 'ability_permissions', 'runtime'];
const MODES = {off: 'off', on_request: 'on request', loaded: 'always loaded', allow: 'allow', require_approval: 'ask first', deny: 'off'};
// The ways in for outside agents (connections/outside-access.js), as the change list names them.
const WAYS = {a2a: 'ask this agent over A2A', mcp_agent: 'ask this agent over MCP', mcp_tools: 'use its tools over MCP'};
const clone = value => structuredClone(value);
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
// The server leaves the three switches out while all are off; here each always has a value, so a
// change is one switch. They are sent as the server keeps them.
const withWays = level => ({...level, outside_access: {a2a: false, mcp_agent: false, mcp_tools: false, ...level.outside_access}});
const asSaved = level => {
  const {outside_access: ways, ...rest} = level;
  return Object.values(ways || {}).includes(true) ? level : rest;
};
const words = key => String(key).replace(/[_:]+/g, ' ');

/** `request(path, method, body)` is the page's own. `changed()` runs after every drafted change. */
export function createAbilityDraft(request, {changed = () => {}} = {}) {
  let saved = null; // {ladder, revision, permissions, own} as last read or saved here
  let read = {}; // the revisions of the last read; a page drawn before it may show values since changed
  let levels = {}; // level id -> its whole drafted record
  let settings = new Map(); // path -> {body, parts}
  let permissions = null;
  let findable = null; // {path, value}
  let prompts = new Map(); // new prompt slots: name -> {path, content, taken}; `taken` once someone else added one by that name
  // Edited texts of saved prompts: name -> {path, content, was, revision, taken}; `taken` once someone else changed it.
  const texts = new Map();
  let slotsRead = new Map(); // name -> {content, revision} as last read
  let modes = null; // {path, list}: the chat modes as last read from the identity
  const modeTexts = new Map(); // '<mode id>/<field>' -> {id, key, content, was, taken}
  let chat = null; // the agent's chat settings (agent-models/chat-settings.js): attachment limits
  let results = null; // the duplicate tool results switch (tool-results.js)
  // What each drafted setting showed before its first change, so that choosing it again drops the change.
  const origins = new Map(); // heldKey(level, path) or a setting's path -> the value shown
  let held = new Map(); // changes to a value someone else changed meanwhile: shown, never sent
  let scope = '';
  let sending = false;
  let reading = null; // the page's main read under way: a level's view waits for what it holds back

  const heldKey = (id, path) => JSON.stringify([id, ...path]);
  /** Takes over newly saved levels: each drafted level becomes the new record with only this draft's
   *  own changes on it. The server takes a level only when nobody else saved since the last read, so
   *  what its answer changes is `ours`; what a read changes is someone else's, and a drafted value it
   *  touches is held back for the person to decide. */
  function takeLadder(next, ours) {
    next.levels = Object.fromEntries(Object.entries(next.levels).map(([id, level]) => [id, withWays(level)]));
    const old = saved?.ladder.levels || {};
    for (const [id, level] of Object.entries(levels)) {
      const before = old[id] || {}, now = next.levels[id];
      if (!now) { if (old[id]) delete levels[id]; continue; }
      const moved = clone(now);
      for (const path of diffPaths(before, level)) {
        const value = getAt(level, path), present = getAt(now, path);
        if (ours || same(present, getAt(before, path)) || same(present, value)) setAt(moved, path, value);
        else held.set(heldKey(id, path), {id, path, value});
      }
      for (const key of MAPS) if (now[key] !== undefined) moved[key] ??= {};
      if (diffPaths(now, moved).length) levels[id] = moved; else delete levels[id];
    }
    if (saved) saved.ladder = next;
    return next;
  }
  // Where a single setting is kept, and the value a drafted one asks for.
  const place = ([, ability, kind, tool, field, skill]) => kind === 'settings' ? ['ability_settings', decodeURIComponent(ability)] : tool ? [{mode: 'tool_modes', execution: 'execution', 'result-deduplication': 'deduplication'}[field], decodeURIComponent(tool)]
    : skill || kind === 'skill-visibility' ? ['skill_visibility', decodeURIComponent(ability) + (skill && skill !== 'core' ? ':' + decodeURIComponent(skill) : '')] : ['visibility', decodeURIComponent(ability)];
  const wanted = body => body.visibility ?? body.settings ?? body.included;
  /** Takes over a fresh read of the page's settings. */
  function take(data) {
    const own = {tool_modes: data.tool_modes, skill_visibility: data.skill_visibility, ability_settings: data.settings, execution: {}, deduplication: {}};
    for (const ability of data.abilities || []) for (const tool of ability.tools || []) {
      own.execution[tool.name] = tool.execution_override ?? undefined;
      own.deduplication[tool.name] = tool.result_deduplication;
    }
    for (const [path, sent] of saved ? settings : []) {
      const now = getAt(own, place(sent.parts));
      if (same(now, getAt(saved.own, place(sent.parts)))) continue;
      settings.delete(path);
      if (!same(now, wanted(sent.body))) held.set(path, sent);
    }
    saved = {ladder: takeLadder(clone(data.capability_levels || {levels: {}, order: []})), revision: data.revision, permissions: clone(data.permissions || {}), own: clone(own)};
    read = {ladder: saved.ladder.revision, settings: saved.revision};
    saved.findable = data.outside_agents?.findable === true;
    if (findable?.value === saved.findable) findable = null;
  }
  const refuseOld = (revision, last) => { if (revision < last) throw Object.assign(Error('These settings changed since the page was drawn. Reload the page.'), {status: 409}); };

  const ladder = () => ({...saved.ladder, levels: {...saved.ladder.levels, ...clone(levels)}});
  function overlay(data, levelId) {
    if (data.capability_levels) data.capability_levels = {...data.capability_levels, levels: {...data.capability_levels.levels, ...clone(levels)}};
    if (permissions && data.permissions) data.permissions = {...data.permissions, ...clone(permissions)};
    if (findable && data.outside_agents) data.outside_agents = {...data.outside_agents, findable: findable.value};
    if (data.settings) for (const {body, parts} of settings.values()) {
      const id = decodeURIComponent(parts[1]);
      if (parts[2] === 'settings') data.settings = {...data.settings, [id]: {...data.settings[id], ...clone(body.settings)}};
    }
    const order = data.capability_levels?.order || saved?.ladder?.order || [];
    const at = Math.max(0, order.indexOf(levelId));
    for (const ability of data.abilities || []) {
      for (const {body, parts} of levelId === 'operator' || !levelId ? settings.values() : []) {
        if (decodeURIComponent(parts[1]) !== ability.id || parts[2] === 'settings') continue;
        if (parts[2] === 'visibility') ability.visibility = body.visibility;
        else if (parts[2] === 'skill-visibility') { ability.skill_visibility = body.visibility; setSkill(ability, 'core', body.visibility); }
        else if (parts[6]) setSkill(ability, decodeURIComponent(parts[5]), body.visibility);
        else {
          const tool = (ability.tools || []).find(item => item.name === decodeURIComponent(parts[3]));
          if (!tool) continue;
          if (parts[4] === 'mode') tool.mode = body.visibility;
          else if (parts[4] === 'execution') Object.assign(tool, {execution: {...(tool.execution || {}), ...body.settings}});
          else tool.include_in_result_deduplication = body.included;
        }
      }
      // This level's own drafted choices, and what a level above it is about to lose.
      for (const [index, id] of order.slice(0, at + 1).entries()) {
        const own = levels[id];
        if (!own) continue;
        const before = saved.ladder.levels[id] || {};
        const mine = index === at;
        const pick = (map, key) => {
          const now = own[map]?.[key];
          return now !== undefined && now !== before[map]?.[key] && (mine || now === 'off') ? now : undefined;
        };
        ability.visibility = pick('ability_exposure', ability.id) ?? ability.visibility;
        for (const tool of ability.tools || []) tool.mode = pick('tool_exposure', tool.name) ?? tool.mode;
        for (const skill of (ability.general_skills || [])) {
          const id = skill.skill_id || 'core';
          skill.mode = pick('skill_exposure', id === 'core' ? ability.id : ability.id + ':' + id) ?? skill.mode;
        }
      }
    }
    return data;
  }
  // `general_skills` holds every skill with its mode; `selectable_skills` is only a list of names.
  const setSkill = (ability, id, mode) => {
    for (const skill of (ability.general_skills || [])) if ((skill.skill_id || 'core') === id) skill.mode = mode;
  };

  /** The agent's prompt slots with the drafted ones after them. */
  function withPrompts(data) {
    const names = new Set((data.slots || []).map(slot => slot.slot_name));
    slotsRead = new Map((data.slots || []).map(slot => [slot.slot_name, {content: slot.content || '', revision: slot.revision}]));
    // An edit someone else's save already matches is done; one whose text they changed is held back.
    for (const [name, one] of texts) {
      const now = slotsRead.get(name);
      if (now?.content === one.content) texts.delete(name);
      else if (now?.content === one.was) Object.assign(one, {revision: now.revision, taken: false});
      else one.taken = true;
    }
    for (const [name, one] of prompts) one.taken = names.has(name);
    return {...data, slots: [...(data.slots || []).map(slot => texts.get(slot.slot_name)?.taken === false ? {...slot, content: texts.get(slot.slot_name).content} : slot), ...[...prompts].filter(([, one]) => !one.taken).map(([slot_name, one]) => ({slot_name, content: one.content, drafted: true}))]};
  }

  async function drafted(path, method = 'GET', body = undefined) {
    if (method === 'GET') {
      const reads = path.match(/^(\/agents\/[^/]+)\/abilities(?:\/effective\?(.*))?$/);
      const answer = request(...(body === undefined ? [path] : [path, method, body]));
      if (reads && !reads[2]) reading = answer.then(() => {}, () => {});
      const data = await answer;
      if (SLOTS.test(path)) return withPrompts(clone(data));
      if (!reads) return data;
      if (reads[2]) await reading;
      if (!reads[2]) {
        scope = reads[1];
        take(data);
      }
      return overlay(clone(data), reads[2] ? new URLSearchParams(reads[2]).get('level_id') : '');
    }
    if (method !== 'PUT' || !saved) return request(path, method, body);
    if (sending && [LEVEL, PERMISSIONS, SETTING, FINDABLE, SLOT].some(kind => kind.test(path))) throw Error('Save is still running. Make this change again when it has finished.');
    const level = path.match(LEVEL);
    if (level) {
      refuseOld(body.expected_revision, read.ladder);
      const id = decodeURIComponent(level[1]);
      const now = saved.ladder.levels[id] || {};
      // The revision is the server's: a page drawn before the last save still holds the old one.
      const next = {...withWays(clone(body.level)), ...(now.revision === undefined ? {} : {revision: now.revision})};
      if (body.shown) {
        const {path, from, to} = body.shown, key = heldKey(id, path);
        if (!levels[id] || same(getAt(levels[id], path), getAt(now, path))) origins.set(key, from);
        if (same(to, origins.get(key))) setAt(next, path, getAt(now, path));
        for (const map of MAPS) if (now[map] !== undefined) next[map] ??= {};
      }
      const own = diffPaths(now, next);
      if (own.length) levels[id] = next; else delete levels[id];
      for (const path of own) held.delete(heldKey(id, path)); // Chosen again, now knowing the present value.
      changed();
      return {capability_levels: ladder(), kept_lower: []};
    }
    if (PERMISSIONS.test(path)) {
      const next = {ability_permissions: clone(body.ability_permissions), tool_permissions: clone(body.tool_permissions)};
      permissions = diffPaths({ability_permissions: saved.permissions.ability_permissions, tool_permissions: saved.permissions.tool_permissions}, next).length ? next : null;
      changed();
      return clone(next);
    }
    if (FINDABLE.test(path)) {
      findable = body.findable === saved.findable ? null : {path, value: body.findable};
      changed();
      return {findable: body.findable};
    }
    const setting = path.match(SETTING);
    if (setting) {
      refuseOld(body.expected_revision, read.settings);
      const {expected_revision: _, shown, ...rest} = clone(body);
      if (!settings.has(path)) origins.set(path, shown?.from);
      if (shown && same(wanted(rest), origins.get(path))) settings.delete(path);
      else settings.set(path, {body: rest, parts: setting});
      held.delete(path);
      changed();
      return {revision: saved.revision};
    }
    const slot = path.match(SLOT), slotName = slot && decodeURIComponent(slot[1]);
    if (slot && body.expected_revision === 0) {
      // A new prompt (or the main instructions, written for the first time); emptied, it is dropped.
      if (body.content.trim()) prompts.set(slotName, {path, content: body.content, taken: false}); else prompts.delete(slotName);
      changed();
      return {slot: {slot_name: slotName, content: body.content}};
    }
    if (slot && slotsRead.has(slotName)) {
      const now = slotsRead.get(slotName);
      if (body.content === now.content) texts.delete(slotName);
      else texts.set(slotName, {path, content: body.content, was: now.content, revision: now.revision, taken: false});
      changed();
      return {slot: {slot_name: slotName, content: body.content, revision: now.revision}};
    }
    return request(path, method, body);
  }

  const valueWord = value => value === undefined || value === null ? 'default' : typeof value === 'boolean' ? (value ? 'on' : 'off') : typeof value === 'object' || String(value).length > 40 ? 'changed' : MODES[value] || String(value);
  const levelPath = path => path[0] === 'outside_access' ? 'agent connections ' + (WAYS[path[1]] || words(path[1]))
    : path.slice(1).map(words).join(' ') || words(path[0]);
  const levelLabel = (id, path, value) => (saved.ladder.levels[id]?.name || id) + ': ' + levelPath(path) + ' → ' + valueWord(value);
  const settingLabel = ({body, parts}) => parts[2] === 'settings' ? words(decodeURIComponent(parts[1])) + ' settings → changed' : words(decodeURIComponent(parts[3] || parts[5] || parts[1])) + (parts[2] === 'skill-visibility' || parts[5] ? ' skill' : '') + ' → '
    + (body.visibility !== undefined ? valueWord(body.visibility) : body.included !== undefined ? dedupWord(body.included) : 'run settings');
  const dedupWord = included => included ? 'duplicates left out' : 'duplicates kept';

  // The settings of an ability that differ from what the page showed first; each is a change of its own.
  const ownKeys = (path, {body}) => Object.keys(body.settings).filter(key => !same(body.settings[key], origins.get(path)?.[key]));

  // The chat modes' texts, edited on the Prompts page; their names, models and the start mode stay on Modes and Models.
  const modeSaved = (id, key) => modes?.list.find(mode => mode.id === id)?.[key];
  /** Takes over a fresh read of the identity: an edit someone else's save matches is done, one they changed is held. */
  function takeModes(path, identity) {
    if (!identity?.execution_modes) return;
    modes = {path, list: modesOf(identity)};
    for (const [at, one] of modeTexts) {
      const now = modeSaved(one.id, one.key) ?? '', there = modes.list.some(mode => mode.id === one.id);
      if (there && now === one.content) modeTexts.delete(at); else one.taken = !there || now !== one.was;
    }
  }
  /** The modes with their drafted texts. */
  const modesNow = () => (modes?.list || []).map(mode => ({...mode,
    ...Object.fromEntries([...modeTexts.values()].filter(one => one.id === mode.id && !one.taken).map(one => [one.key, one.content]))}));
  function writeMode(id, key, content) {
    if (sending) throw Error('Save is still running. Make this change again when it has finished.');
    const was = modeSaved(id, key) ?? '';
    if (content === was) modeTexts.delete(id + '/' + key); else modeTexts.set(id + '/' + key, {id, key, content, was, taken: false});
    changed();
  }
  // The identity takes the whole list of modes: read it fresh, lay this draft's texts on it, and try once more on a conflict.
  async function sendModes() {
    for (let tries = 0; ; tries++) {
      const live = await request(modes.path);
      takeModes(modes.path, live);
      const mine = [...modeTexts].filter(([, one]) => !one.taken);
      if (!mine.length) return;
      const list = modes.list.map(mode => ({...mode, ...Object.fromEntries(mine.filter(([, one]) => one.id === mode.id).map(([, one]) => [one.key, one.content]))}));
      try { await request(modes.path, 'PUT', {revision: live.revision, execution_modes: list}); }
      catch (error) { if (error.status !== 409 || tries) throw error; continue; }
      modes.list = list;
      for (const [at] of mine) modeTexts.delete(at);
      return;
    }
  }
  function takeChat(rules) {
    chat = rules || null;
    if (chat) chat.onChange = () => changed();
  }
  function takeResults(part) {
    results = part || null;
    if (results) results.onChange = () => changed();
  }

  /** The changed settings to mark on the page while it shows `levelId`: 'ability/<id>', 'skill/<ability>[:<skill>]',
   *  'tool/<name>', 'runtime/<key>', 'setting/<ability>/<key>', 'slot/<name>', 'mode/<id>', 'chat/<key>',
   *  'results/<key>', 'way/<way>' and 'findable'. */
  function marks(levelId = 'operator') {
    const found = new Set([...[...prompts.keys(), ...texts.keys()].map(name => 'slot/' + name),
      ...[...modeTexts.values()].map(one => 'mode/' + one.id), ...(chat?.changes() || []).map(one => 'chat/' + one.key),
      ...(results?.changes() || []).map(one => 'results/' + one.key)]);
    if (!saved) return found;
    if (findable) found.add('findable');
    const kinds = {outside_access: 'way', ability_exposure: 'ability', skill_exposure: 'skill', tool_exposure: 'tool', tool_permissions: 'tool', runtime: 'runtime'};
    const level = saved.ladder.levels[levelId];
    for (const [map, ...rest] of levels[levelId] ? diffPaths(level || {}, levels[levelId]) : []) if (kinds[map]) found.add(kinds[map] + '/' + (map === 'runtime' ? rest.at(-1) : rest[0]));
    if (permissions && !level) for (const [map, name] of diffPaths(saved.permissions, {...saved.permissions, ...permissions})) if (map === 'tool_permissions') found.add('tool/' + name);
    if (levelId === 'operator') for (const [path, one] of settings) {
      const [, ability, kind, tool, , skill] = one.parts.map(part => part && decodeURIComponent(part));
      if (kind === 'settings') for (const key of ownKeys(path, one)) found.add('setting/' + ability + '/' + key);
      else if (tool) found.add('tool/' + tool);
      else found.add(kind === 'visibility' ? 'ability/' + ability : 'skill/' + ability + (skill && skill !== 'core' ? ':' + skill : ''));
    }
    return found;
  }
  /** What a level's setting showed before its drafted change, or undefined when it has none. */
  const before = (id, path) => levels[id] && !same(getAt(levels[id], path), getAt(saved.ladder.levels[id], path)) ? origins.get(heldKey(id, path)) : undefined;

  /** What the draft holds, each with its own undo: [{label, undo, held}]. A `held` one is not sent. */
  function changes() {
    const found = [];
    for (const [id, level] of Object.entries(levels)) {
      const before = saved.ladder.levels[id] || {};
      for (const path of diffPaths(before, level)) {
        found.push({label: levelLabel(id, path, getAt(level, path)), undo: () => {
          setAt(levels[id], path, getAt(before, path));
          // A map the undo empties comes back as the saved record had it.
          for (const key of MAPS) if (before[key] !== undefined && levels[id][key] === undefined) levels[id][key] = clone(before[key]);
          if (!diffPaths(before, levels[id]).length) delete levels[id];
        }});
      }
    }
    for (const [path, one] of settings) {
      if (one.parts[2] !== 'settings') { found.push({label: settingLabel(one), undo: () => { settings.delete(path); }}); continue; }
      for (const key of ownKeys(path, one)) found.push({label: words(decodeURIComponent(one.parts[1])) + ': ' + words(key) + ' → ' + valueWord(one.body.settings[key]), undo: () => {
        const was = origins.get(path)?.[key];
        if (was === undefined) delete one.body.settings[key]; else one.body.settings[key] = clone(was);
        if (!ownKeys(path, one).length) settings.delete(path);
      }});
    }
    if (permissions) found.push({label: 'Agent permissions changed', undo: () => { permissions = null; }});
    if (findable) found.push({label: 'Can be found by name → ' + valueWord(findable.value), undo: () => { findable = null; }});
    for (const [name, one] of texts) found.push({held: one.taken, undo: () => { texts.delete(name); },
      label: promptTitle(name) + ': text changed' + (one.taken ? ' (changed by someone else meanwhile)' : '')});
    for (const [name, one] of prompts) found.push({held: one.taken, undo: () => { prompts.delete(name); },
      label: (name === MAIN ? 'Main instructions written' : 'New prompt slot: ' + name) + (one.taken ? ' (someone else added a prompt with this name meanwhile)' : '')});
    for (const [at, one] of modeTexts) found.push({held: one.taken, undo: () => { modeTexts.delete(at); },
      label: modeChange(modes.list.find(mode => mode.id === one.id) || {label: ''}, MODE_FIELDS.find(field => field.key === one.key).word)
        + (one.taken ? ' (changed by someone else meanwhile)' : '')});
    found.push(...(results?.changes() || []), ...(chat?.changes() || []));
    for (const [key, one] of held) {
      const now = one.id ? getAt(saved.ladder.levels[one.id], one.path) : getAt(saved.own, place(one.parts));
      found.push({held: true, label: (one.id ? levelLabel(one.id, one.path, one.value) : settingLabel(one)) + ' (changed by someone else meanwhile'
        + (now && typeof now === 'object' ? '' : ', now: ' + (typeof now === 'boolean' && !one.id ? dedupWord(now) : valueWord(now))) + ')', undo: () => { held.delete(key); }});
    }
    return found;
  }

  /** Sends the draft: the agent's permissions (saving a level moves their revision on), the levels
   *  from the top down, then the agent's own settings and its new prompts. What is sent leaves the draft, so a refusal
   *  keeps only the rest. When someone else saved in between,
   *  it reads their values and sends once more what they did not touch. Returns the levels that kept a stricter value. */
  async function save() {
    sending = true;
    try { return await sendAll(); } finally { sending = false; }
  }
  async function sendAll() {
    const kept = new Set();
    if (permissions) {
      await request(scope + '/ability-permissions', 'PUT', {expected_revision: saved.permissions.revision, ...permissions});
      permissions = null;
    }
    try { await send(kept); }
    catch (error) {
      if (error.status !== 409) throw error;
      take(await request(scope + '/abilities'));
      if (prompts.size || texts.size) withPrompts(await request(scope + '/slots'));
      await send(kept);
    }
    return [...kept];
  }
  async function send(kept) {
    for (const id of (saved.ladder.order || Object.keys(levels)).filter(item => levels[item])) {
      const sent = levels[id];
      if (!sent) continue; // An upper level's save already brought it there.
      const answer = await request(scope + '/capability-levels/' + encodeURIComponent(id), 'PUT', {expected_revision: saved.ladder.revision, level: asSaved(sent)});
      for (const item of answer.kept_lower || []) kept.add(saved.ladder.levels[item.level]?.name || item.level);
      delete levels[id];
      takeLadder(clone(answer.capability_levels), true);
    }
    for (const [path, sent] of [...settings]) {
      const answer = await request(path, 'PUT', {...sent.body, expected_revision: saved.revision});
      saved.revision = answer.revision;
      setAt(saved.own, place(sent.parts), wanted(sent.body));
      settings.delete(path);
    }
    if (findable) {
      await request(findable.path, 'PUT', {findable: findable.value});
      saved.findable = findable.value;
      findable = null;
    }
    for (const [name, one] of [...texts]) {
      if (one.taken) continue;
      const answer = await request(one.path, 'PUT', {content: one.content, expected_revision: one.revision});
      slotsRead.set(name, {content: one.content, revision: answer?.slot?.revision ?? one.revision + 1});
      texts.delete(name);
    }
    for (const [name, one] of [...prompts]) {
      if (one.taken) continue;
      await request(one.path, 'PUT', {content: one.content, expected_revision: 0});
      prompts.delete(name);
    }
    if ([...modeTexts.values()].some(one => !one.taken)) await sendModes();
    await results?.save();
    await chat?.save();
  }
  const reset = () => {
    levels = {}; settings = new Map(); permissions = null; findable = null;
    prompts.clear(); texts.clear(); modeTexts.clear(); results?.reset(); chat?.reset(); held.clear();
  };
  // `promptForm` is what is typed in a new prompt that isn't added yet, and the open prompt row.
  return {promptForm: {}, takeModes, takeChat, chat: () => chat, takeResults, results: () => results, modes: modesNow, modeSaved, writeMode,
    request: drafted, changes, marks, before, save, reset, onChange(fn) { changed = fn; }};
}
