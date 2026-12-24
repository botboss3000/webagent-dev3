// The Abilities page's draft: its settings wait for Save. The page keeps making the requests it
// always made; the draft answers the ones that save a setting, lays them over what the page reads
// back, and sends them when Save is pressed. Forms with a Save of their own (connections, Main Chat,
// repository settings) and every read go straight through.

import {diffPaths, getAt, setAt} from '../../../components/appearance-rows/appearance-model.js';

const LEVEL = /\/capability-levels\/([^/?]+)$/;
const SETTING = /\/abilities\/([^/]+)(?:\/(visibility|skill-visibility)|\/tools\/([^/]+)\/(mode|execution|result-deduplication)|\/skills\/([^/]+)\/(visibility))$/;
const PERMISSIONS = /\/ability-permissions$/;
const MAPS = ['ability_exposure', 'tool_exposure', 'skill_exposure', 'tool_permissions', 'ability_permissions', 'runtime'];
const MODES = {off: 'off', on_request: 'on request', loaded: 'always loaded', allow: 'allow', require_approval: 'ask first', deny: 'off'};
const clone = value => structuredClone(value);
const words = key => String(key).replace(/[_:]+/g, ' ');

/** `request(path, method, body)` is the page's own. `changed()` runs after every drafted change. */
export function createAbilityDraft(request, {changed = () => {}} = {}) {
  let saved = null; // {levels, levelsRevision, revision, permissions} as last read
  let levels = {}; // level id -> its whole drafted record
  let settings = new Map(); // path -> {body, parts}
  let permissions = null;
  let scope = '';

  const ladder = () => ({...saved.ladder, levels: {...saved.ladder.levels, ...clone(levels)}});
  function overlay(data, levelId) {
    if (data.capability_levels) data.capability_levels = {...data.capability_levels, levels: {...data.capability_levels.levels, ...clone(levels)}};
    if (permissions && data.permissions) data.permissions = {...data.permissions, ...clone(permissions)};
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
        for (const skill of [...(ability.general_skills || []), ...(ability.selectable_skills || [])]) {
          const id = skill.skill_id || 'core';
          skill.mode = pick('skill_exposure', id === 'core' ? ability.id : ability.id + ':' + id) ?? skill.mode;
        }
      }
    }
    return data;
  }
  const setSkill = (ability, id, mode) => {
    for (const skill of [...(ability.general_skills || []), ...(ability.selectable_skills || [])]) if ((skill.skill_id || 'core') === id) skill.mode = mode;
  };

  async function drafted(path, method = 'GET', body = undefined) {
    if (method === 'GET') {
      const reads = path.match(/^(\/agents\/[^/]+)\/abilities(?:\/effective\?(.*))?$/);
      const data = await request(...(body === undefined ? [path] : [path, method, body]));
      if (!reads) return data;
      if (!reads[2]) {
        scope = reads[1];
        saved = {ladder: clone(data.capability_levels || {levels: {}, order: []}), revision: data.revision, permissions: clone(data.permissions || {})};
      }
      return overlay(clone(data), reads[2] ? new URLSearchParams(reads[2]).get('level_id') : '');
    }
    if (method !== 'PUT' || !saved) return request(path, method, body);
    const level = path.match(LEVEL);
    if (level) {
      const id = decodeURIComponent(level[1]);
      if (diffPaths(saved.ladder.levels[id] || {}, body.level).length) levels[id] = clone(body.level); else delete levels[id];
      changed();
      return {capability_levels: ladder(), kept_lower: []};
    }
    if (PERMISSIONS.test(path)) {
      permissions = {ability_permissions: clone(body.ability_permissions), tool_permissions: clone(body.tool_permissions)};
      changed();
      return clone(permissions);
    }
    const setting = path.match(SETTING);
    if (setting) {
      const {expected_revision: _, ...rest} = clone(body);
      settings.set(path, {body: rest, parts: setting});
      changed();
      return {revision: saved.revision};
    }
    return request(path, method, body);
  }

  /** What waits for Save, each with its own undo: [{label, undo}]. */
  function changes() {
    const found = [];
    for (const [id, level] of Object.entries(levels)) {
      const before = saved.ladder.levels[id] || {};
      const name = level.name || id;
      for (const path of diffPaths(before, level)) {
        const value = getAt(level, path);
        found.push({label: name + ': ' + (path.slice(1).map(words).join(' ') || words(path[0]))
          + ' → ' + (value === undefined ? 'default' : typeof value === 'object' ? 'changed' : MODES[value] || String(value)),
        undo: () => {
          setAt(levels[id], path, getAt(before, path));
          // A map the undo empties comes back as the saved record had it.
          for (const key of MAPS) if (before[key] !== undefined && levels[id][key] === undefined) levels[id][key] = clone(before[key]);
          if (!diffPaths(before, levels[id]).length) delete levels[id];
        }});
      }
    }
    for (const [path, {body, parts}] of settings) {
      const what = parts[3] || parts[5] || parts[1];
      const value = body.visibility !== undefined ? MODES[body.visibility] || body.visibility : body.included !== undefined ? (body.included ? 'duplicates left out' : 'duplicates kept') : 'run settings';
      found.push({label: words(decodeURIComponent(what)) + (parts[2] === 'skill-visibility' || parts[5] ? ' skill' : '') + ' → ' + value, undo: () => { settings.delete(path); }});
    }
    if (permissions) found.push({label: 'Agent permissions changed', undo: () => { permissions = null; }});
    return found;
  }

  /** Sends the draft: the levels from the top down, then the agent's own settings. What is sent
   *  leaves the draft, so a refusal keeps only the rest. Returns the levels that kept a stricter value. */
  async function save() {
    const kept = new Set();
    let revision = saved.ladder.revision;
    for (const id of (saved.ladder.order || Object.keys(levels)).filter(item => levels[item])) {
      const answer = await request(scope + '/capability-levels/' + encodeURIComponent(id), 'PUT', {expected_revision: revision, level: levels[id]});
      for (const item of answer.kept_lower || []) kept.add(saved.ladder.levels[item.level]?.name || item.level);
      saved.ladder = clone(answer.capability_levels);
      revision = saved.ladder.revision;
      delete levels[id];
    }
    for (const [path, {body}] of [...settings]) {
      const answer = await request(path, 'PUT', {...body, expected_revision: saved.revision});
      saved.revision = answer.revision;
      settings.delete(path);
    }
    if (permissions) {
      await request(scope + '/ability-permissions', 'PUT', {expected_revision: saved.permissions.revision, ...permissions});
      permissions = null;
    }
    return [...kept];
  }
  const reset = () => { levels = {}; settings = new Map(); permissions = null; };
  return {request: drafted, changes, save, reset, onChange(fn) { changed = fn; }};
}
