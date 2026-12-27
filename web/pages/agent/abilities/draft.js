// The Abilities page's draft: its settings wait for Save. The page keeps making the requests it
// always made; the draft answers the ones that save a setting, lays them over what the page reads
// back, and sends them when Save is pressed. Forms with a Save of their own (connections, Main Chat,
// repository settings) and every read go straight through.

import {diffPaths, getAt, setAt} from '../../../components/appearance-rows/appearance-model.js';

const LEVEL = /\/capability-levels\/([^/?]+)$/;
const SETTING = /\/abilities\/([^/]+)(?:\/(visibility|skill-visibility)|\/tools\/([^/]+)\/(mode|execution|result-deduplication)|\/skills\/([^/]+)\/(visibility))$/;
const PERMISSIONS = /\/ability-permissions$/;
// Whether outside agents' people find this agent by name (outside-access.js).
const FINDABLE = /\/findable$/;
// An ability's own settings save at once, on the revision the drafted settings are sent with too.
const OWN_SETTINGS = /\/abilities\/[^/]+\/settings$/;
const MAPS = ['ability_exposure', 'tool_exposure', 'skill_exposure', 'tool_permissions', 'ability_permissions', 'runtime'];
const MODES = {off: 'off', on_request: 'on request', loaded: 'always loaded', allow: 'allow', require_approval: 'ask first', deny: 'off'};
// The ways in for outside agents (outside-access.js), as the change list names them.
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
  const place = ([, ability, kind, tool, field, skill]) => tool ? [{mode: 'tool_modes', execution: 'execution', 'result-deduplication': 'deduplication'}[field], decodeURIComponent(tool)]
    : skill || kind === 'skill-visibility' ? ['skill_visibility', decodeURIComponent(ability) + (skill && skill !== 'core' ? ':' + decodeURIComponent(skill) : '')] : ['visibility', decodeURIComponent(ability)];
  const wanted = body => body.visibility ?? body.settings ?? body.included;
  /** Takes over a fresh read of the page's settings. */
  function take(data) {
    const own = {tool_modes: data.tool_modes, skill_visibility: data.skill_visibility, execution: {}, deduplication: {}};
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
  const refuseOld = (revision, last) => { if (revision < last) throw Object.assign(Error('These settings changed since the page was drawn. Reload abilities.'), {status: 409}); };

  const ladder = () => ({...saved.ladder, levels: {...saved.ladder.levels, ...clone(levels)}});
  function overlay(data, levelId) {
    if (data.capability_levels) data.capability_levels = {...data.capability_levels, levels: {...data.capability_levels.levels, ...clone(levels)}};
    if (permissions && data.permissions) data.permissions = {...data.permissions, ...clone(permissions)};
    if (findable && data.outside_agents) data.outside_agents = {...data.outside_agents, findable: findable.value};
    const order = data.capability_levels?.order || saved?.ladder?.order || [];
    const at = Math.max(0, order.indexOf(levelId));
    for (const ability of data.abilities || []) {
      for (const {body, parts} of levelId === 'operator' || !levelId ? settings.values() : []) {
        if (decodeURIComponent(parts[1]) !== ability.id) continue;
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

  async function drafted(path, method = 'GET', body = undefined) {
    if (method === 'GET') {
      const reads = path.match(/^(\/agents\/[^/]+)\/abilities(?:\/effective\?(.*))?$/);
      const answer = request(...(body === undefined ? [path] : [path, method, body]));
      if (reads && !reads[2]) reading = answer.then(() => {}, () => {});
      const data = await answer;
      if (!reads) return data;
      if (reads[2]) await reading;
      if (!reads[2]) {
        scope = reads[1];
        take(data);
      }
      return overlay(clone(data), reads[2] ? new URLSearchParams(reads[2]).get('level_id') : '');
    }
    if (method !== 'PUT' || !saved) return request(path, method, body);
    if (sending && [LEVEL, PERMISSIONS, SETTING, FINDABLE].some(kind => kind.test(path))) throw Error('Save is still running. Make this change again when it has finished.');
    const level = path.match(LEVEL);
    if (level) {
      refuseOld(body.expected_revision, read.ladder);
      const id = decodeURIComponent(level[1]);
      const now = saved.ladder.levels[id] || {};
      // The revision is the server's: a page drawn before the last save still holds the old one.
      const next = {...withWays(clone(body.level)), ...(now.revision === undefined ? {} : {revision: now.revision})};
      const own = diffPaths(now, next);
      if (own.length) levels[id] = next; else delete levels[id];
      for (const path of own) held.delete(heldKey(id, path)); // Chosen again, now knowing the present value.
      changed();
      return {capability_levels: ladder(), kept_lower: []};
    }
    if (PERMISSIONS.test(path)) {
      permissions = {ability_permissions: clone(body.ability_permissions), tool_permissions: clone(body.tool_permissions)};
      changed();
      return clone(permissions);
    }
    if (FINDABLE.test(path)) {
      findable = body.findable === saved.findable ? null : {path, value: body.findable};
      changed();
      return {findable: body.findable};
    }
    const setting = path.match(SETTING);
    if (setting) {
      refuseOld(body.expected_revision, read.settings);
      const {expected_revision: _, ...rest} = clone(body);
      settings.set(path, {body: rest, parts: setting});
      held.delete(path);
      changed();
      return {revision: saved.revision};
    }
    const answer = await request(path, method, body);
    if (OWN_SETTINGS.test(path)) saved.revision = answer.revision;
    return answer;
  }

  const valueWord = value => value === undefined || value === null ? 'default' : typeof value === 'object' ? 'changed' : typeof value === 'boolean' ? (value ? 'on' : 'off') : MODES[value] || String(value);
  const levelPath = path => path[0] === 'outside_access' ? 'outside agents ' + (WAYS[path[1]] || words(path[1]))
    : path.slice(1).map(words).join(' ') || words(path[0]);
  const levelLabel = (id, path, value) => (saved.ladder.levels[id]?.name || id) + ': ' + levelPath(path) + ' → ' + valueWord(value);
  const settingLabel = ({body, parts}) => words(decodeURIComponent(parts[3] || parts[5] || parts[1])) + (parts[2] === 'skill-visibility' || parts[5] ? ' skill' : '') + ' → '
    + (body.visibility !== undefined ? valueWord(body.visibility) : body.included !== undefined ? dedupWord(body.included) : 'run settings');
  const dedupWord = included => included ? 'duplicates left out' : 'duplicates kept';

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
    for (const [path, one] of settings) found.push({label: settingLabel(one), undo: () => { settings.delete(path); }});
    if (permissions) found.push({label: 'Agent permissions changed', undo: () => { permissions = null; }});
    if (findable) found.push({label: 'Can be found by name → ' + valueWord(findable.value), undo: () => { findable = null; }});
    for (const [key, one] of held) {
      const now = one.id ? getAt(saved.ladder.levels[one.id], one.path) : getAt(saved.own, place(one.parts));
      found.push({held: true, label: (one.id ? levelLabel(one.id, one.path, one.value) : settingLabel(one)) + ' (changed by someone else meanwhile'
        + (now && typeof now === 'object' ? '' : ', now: ' + (typeof now === 'boolean' && !one.id ? dedupWord(now) : valueWord(now))) + ')', undo: () => { held.delete(key); }});
    }
    return found;
  }

  /** Sends the draft: the agent's permissions (saving a level moves their revision on), the levels
   *  from the top down, then the agent's own settings. What is sent leaves the draft, so a refusal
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
  }
  const reset = () => { levels = {}; settings = new Map(); permissions = null; findable = null; held.clear(); };
  return {request: drafted, changes, save, reset, onChange(fn) { changed = fn; }};
}
