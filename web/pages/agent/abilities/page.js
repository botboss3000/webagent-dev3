import { agentWideOff, toolOnForAgent } from './agent-wide.js';
import { buildSourceControlControls } from "./source-control.js";
import { buildAuthorizedAccess } from "./authorized-access.js";
// V3 data adapter for the v2 Abilities composition, prompts group, and ability rows.
import { buildContextChart } from './context-chart.js';
import { contextView } from './context-bars.js';
import { buildAdministratorControls } from './administrator.js';
import { buildBrowserSites } from './browser-sites.js';
import { buildBrowserNeeds } from './browser-needs.js';
import { buildOwnLevels } from './own-levels.js';
import { buildMcpControls } from './mcp.js';
import { buildShopControls } from './shop.js';
import { renderMainChat } from './main-chat.js';
import { buildPromptsList, promptsHint, promptsOf, promptTitle } from './prompts.js';
import { mountSavePill } from '../../../components/save-pill/save-pill.js';
import { levelRefusal } from '../visitor-level.js';
import { CONFLICT, HELD, createAbilityDraft } from './draft.js';
import { createToolResults } from './tool-results.js';
import { readChatSettings } from '../agent-models/chat-settings.js';
import { tipAnchor } from '../../../components/tooltip/tooltip.js';
import { notYetAvailable, toolMissingReason, unfinishedReason } from './policy.js';
import { buildStaleSettings } from './stale-settings.js';
import { buildRuntimeCard } from './runtime.js';
import { buildProposals } from './proposals.js';

import { _buildMoreButton, _buildToolRow, _buildAbilitySettingsList, closeFloatingMenu } from './ability-row-controls/ability-row-controls.js';
import { createBriefRow } from '../../../components/config-rows/config-rows.js';
import { addTile, blockRow, buildSkillRow, dressSettings, makeRowExpandable, rowSection, readOnlyText, parameterList, rawDefinition, BRANCH_ICON, NOTE_ICON, PLUG_ICON, WRENCH_ICON } from './rows.js';
import { createSubpageLinks, createSubpageList, createSubpage } from '../../../components/subpage-list/subpage-list.js';
import { createPageSearch } from '../../../components/page-search/page-search.js';
import { _markSaving, _flashSaveCheck, _markDrafted } from '../../../components/models/dom-utils.js';
import { lookHero } from '../../shared/settings-look/settings-look.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  element.className = className;
  element.textContent = text;
  return element;
};
const modes = ['off', 'on_request', 'loaded'];
// Core is set only by tool.json or skill.json and is shown as a locked pill.
const modeLabel = mode => ({ loaded: 'Skill loaded', on_request: 'Skill on request', off: 'Off', core: 'Core' })[mode] || mode;
const groupHint = group => {
  const names = group.items.map(item => item.name);
  const more = names.length > 3 ? ' +' + (names.length - 3) + ' more' : '';
  return names.length + (names.length === 1 ? ' ability · ' : ' abilities · ') + names.slice(0, 3).join(', ') + more;
};
let searchText = '';
// The context token figures: what each prompt, group, ability, skill and tool adds to every request now.
const tokenNumber = value => Number(value || 0).toLocaleString();
const tokenFigure = key => {
  const figure = document.createElement('span');
  figure.className = 'spl-figure';
  figure.dataset.tokenFor = key;
  return figure;
};
// Nothing loaded shows no number.
const paintTokenFigure = (figure, tokens) => {
  figure.hidden = !tokens;
  if (!tokens) { figure.replaceChildren(); return; }
  const value = document.createElement('b');
  value.textContent = tokenNumber(tokens);
  figure.title = value.textContent + ' tokens loaded';
  figure.replaceChildren(value);
};

// The selected tenant and server authority govern every read and save on this page.
const PILL_CSS = '/web/components/save-pill/save-pill.css';
export async function renderAbilities(host, send, options) {
  if (!document.querySelector('link[href="' + PILL_CSS + '"]')) document.head.append(Object.assign(node('link'), { rel: 'stylesheet', href: PILL_CSS }));
  // Settings wait for Save (draft.js). A redraw of the page, such as another level, keeps the draft.
  const draft = options.draft || createAbilityDraft(send);
  const request = draft.request;
  // LIVE-CONTEXT-CHART: this page owns one poll and one visibility listener; a
  // re-render away from it releases both before starting the next.
  if (host._abilityPoll) { clearInterval(host._abilityPoll); host._abilityPoll = null; }
  if (host._abilityVisibilityHandler) {
    document.removeEventListener('visibilitychange', host._abilityVisibilityHandler);
    host._abilityVisibilityHandler = null;
  }
  const { agentId, levelId = 'operator' } = options;
  const scope = '/agents/' + encodeURIComponent(agentId);
  const generation = (host._abilityGeneration || 0) + 1;
  host._abilityGeneration = generation;
  // Start every read at once; manager-only reads are refused for members and ignored below.
  const managed = (path, fallback) => request(scope + path).catch(() => fallback);
  const effectiveRead = levelId
    ? request(scope + '/abilities/effective?' + new URLSearchParams({ level_id: levelId })) : null;
  effectiveRead?.catch(() => {});
  const reads = [managed('/slots', { slots: [], failed: true }), managed('/context-composition', { tokens: 0 }),
    managed('/repository-connections', { load_failed: true }), managed('/source-control/sites', { load_failed: true }),
    // Who may use the agent, for the level picker; read once per visit.
    options.identity || request('/models/agents/' + encodeURIComponent(agentId) + '/identity').catch(() => null),
    // The attachment limits on the runtime card are the agent's chat settings; read once per visit, with the draft.
    options.draft ? null : readChatSettings(send, agentId)];
  // The viewer's own repeat counts per tool and, for an administrator, every user's totals
  // (`all_users`), for each tool's Advanced policies; none on failure.
  const repeatsRead = request(scope + '/tool-use').then(
    (use) => ({ own: new Map((use.tools || []).map((row) => [row.tool, row.repeats])),
      everyone: use.all_users || null }),
    () => ({ own: new Map(), everyone: null }));
  const data = await request(scope + '/abilities');
  const canManage = data.authority?.can_manage === true;
  const [slotsResult, compositionResult, repository, sourceSites, identity, chatRules] = canManage
    ? await Promise.all(reads) : [{ slots: [] }, { tokens: 0 }, null, null, null, null];
  // Edits outside the abilities wait in the same draft: the chat modes' texts, the duplicate tool results
  // switch (both identity fields) and the attachment limits.
  if (!options.draft) {
    const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
    draft.takeModes(path, identity);
    draft.takeResults(createToolResults(send, path, identity));
    draft.takeChat(chatRules);
  }
  const effective = canManage && effectiveRead ? await effectiveRead : data;
  const repeatsByTool = await repeatsRead;
  if (host._abilityGeneration !== generation) return;
  const effectiveAbilities = effective.abilities || [];
  const projection = ability => effectiveAbilities.find(item => item.id === ability.id) || ability;
  // The page draws itself again after a save, an undo or another level. `leave` says which page was open
  // and closes it, giving back its back presses, so that the new one can open the same.
  const rerender = next => renderAbilities(host, send, { ...options, saveError: '', draft, identity, leave, ...next });
  // The selected level's view is the server's resolved availability: saved overrides,
  // manifest role defaults and ceilings above it are already applied there.
  const abilities = structuredClone(effective.abilities || []);
  const slots = promptsOf(slotsResult);
  const groups = new Map();
  for (const ability of abilities) {
    const key = ability.group || 'Other';
    if (!groups.has(key)) groups.set(key, { name: ability.group_name || key, items: [] });
    const group = groups.get(key);
    // Icon and color come from the group's _group.json; Base and Optimization may lack them.
    group.icon ||= ability.group_icon;
    group.color ||= ability.group_color;
    group.svg ||= ability.group_icon_svg;
    group.items.push(ability);
  }
  const page = node('div', 'v3-abilities-page');
  // One column spaces the page, as on Models: the title, the context chart straight on the
  // background, then a shared card for each part.
  const hero = lookHero(page, 'Abilities');
  const stack = node('div', 'grid grid-one');
  const chart = buildContextChart();
  // Everything under the search field: the field's results or an open row's page take its place.
  const lists = node('div', 'grid grid-one');
  const registerCard = node('section', 'card ab-card ab-register');
  registerCard.setAttribute('aria-label', 'Abilities');
  lists.append(registerCard);
  // The estimate is for the agent's managers; everyone else reads what they may use.
  if (canManage) stack.append(chart.element);
  else stack.append(node('p', 'card-note ab-read-only', 'Read-only: what your membership of this agent lets you use.'));
  stack.append(lists);
  // The outside agents card moved to the Connections & Sharing page.
  if (canManage && data.capability_levels?.levels?.[levelId])
    lists.append(buildRuntimeCard({ data, levelId, scope, request, drafting: true, chat: draft.chat(), results: draft.results() }));
  // New ability: a manager asks the administrators for an ability this agent lacks (docs/ability-proposals.md).
  if (canManage) lists.append(buildProposals({ agentId, send }));
  // The composition carries one entry per ability and every figure reads it, so a
  // repaint after a save or a poll never rebuilds a row.
  let compositionData = compositionResult;
  // The chart follows the page: the whole agent on the group list, the prompts on theirs, a group's
  // abilities on its page, and one ability's skills and tools on the ability's page.
  let chartScope = {};
  const scopedChart = () => {
    if (chartScope.prompts && compositionData?.prompt) {
      const { now, slots: sent = [] } = compositionData.prompt;
      const prompts = sent.map(slot => ({ label: promptTitle(slot.name), tokens: slot.tokens || 0 })).filter(item => item.tokens > 0);
      return [{ ...compositionData, tokens: now || 0, breakdown: { system_prompt: { tokens: now || 0 }, skills: { tokens: 0 }, tools: { tokens: 0 } },
        sources: { system_prompt: prompts, skills: [], tools: [] } }, [], slots.filter(slot => !slot.drafted)];
    }
    const group = (compositionData?.groups || []).find(item => (item.id || 'Other') === chartScope.group);
    if (!group) return [compositionData, abilities, slots.filter(slot => !slot.drafted)];
    const count = list => list.reduce((sum, item) => sum + item.tokens, 0);
    const schemas = ability => (ability.tools || []).map(tool => ({ label: tool.name, tokens: tool.schema_now || 0 }));
    let skills, tools, shown;
    const ability = group.abilities.find(item => item.id === chartScope.ability);
    if (ability) {
      skills = [{ label: 'Ability guidance', tokens: ability.guidance?.now || 0 },
        ...(ability.skills || []).map(skill => ({ label: skill.name, tokens: skill.now || 0 })),
        ...(ability.tools || []).map(tool => ({ label: tool.name + ' skill', tokens: tool.skill_now || 0 }))];
      tools = schemas(ability);
      shown = abilities.filter(item => item.id === ability.id);
    } else {
      // A group's slices are its abilities: guidance and tool skills, then tool schemas.
      tools = group.abilities.map(item => ({ label: item.name, tokens: count(schemas(item)) }));
      skills = group.abilities.map((item, index) => ({ label: item.name, tokens: (item.now || 0) - tools[index].tokens }));
      shown = abilities.filter(item => (item.group || 'Other') === group.id);
    }
    const parts = { system_prompt: [], skills: skills.filter(item => item.tokens > 0), tools: tools.filter(item => item.tokens > 0) };
    return [{ ...compositionData, tokens: count(parts.skills) + count(parts.tools),
      breakdown: { system_prompt: { tokens: 0 }, skills: { tokens: count(parts.skills) }, tools: { tokens: count(parts.tools) } },
      sources: parts }, shown, []];
  };
  const paintChart = (options = {}) => {
    const bars = contextView(compositionData, groups, chartScope);
    const [composition, shown, shownSlots] = scopedChart();
    return chart.update({ bars, pie: [composition, shown, shownSlots,
      { title: bars.title }] }, options);
  };
  const scopeChart = (next = {}) => { chartScope = next; paintChart(); };
  paintChart();
  const compositionAbility = id => {
    for (const group of compositionData?.groups || []) {
      const ability = (group.abilities || []).find(item => item.id === id);
      if (ability) return ability;
    }
    return null;
  };
  // The tokens a row adds to every request now: what is loaded, not what could be.
  const loadedTokens = key => {
    const [kind, abilityId, name] = key.split(':');
    if (kind === 'prompts') return compositionData?.prompt?.now;
    if (kind === 'slot') return (compositionData?.prompt?.slots || []).find(item => item.name === abilityId)?.tokens;
    if (kind === 'group') return (compositionData?.groups || []).find(item => item.id === abilityId)?.now;
    const ability = compositionAbility(abilityId);
    if (kind === 'ability') return ability?.now;
    if (kind === 'tool') {
      const tool = (ability?.tools || []).find(item => item.name === name);
      return (tool?.schema_now || 0) + (tool?.skill_now || 0);
    }
    return (name === 'core' ? ability?.guidance : (ability?.skills || []).find(item => item.name === name))?.now;
  };
  const paintTokenFigures = root => {
    for (const figure of (root || page).querySelectorAll('[data-token-for]')) {
      paintTokenFigure(figure, loadedTokens(figure.dataset.tokenFor));
    }
  };
  // A figure sits at the row's right edge, just before its control.
  const attachTokenFigure = (row, key) => {
    const figure = tokenFigure(key);
    const control = row.querySelector('.list-control');
    if (control) row.insertBefore(figure, control); else row.append(figure);
  };
  // LIVE-CONTEXT-CHART: the composition read is a server-side estimate over the
  // persisted configuration, so a toggle changes it without changing this page's
  // rows. Re-read only that estimate and repaint only the chart — never re-render
  // the abilities page or reload the browser page for it.
  let compositionRequest = 0;
  let compositionRetry = null;
  // The revision stamp of the estimate currently painted. The poll below re-reads
  // the estimate only when the server stamp differs from it.
  let compositionStamp = compositionResult?.revision ?? null;
  const refreshComposition = (attempt = 0) => {
    if (host._abilityGeneration !== generation || !chart.element.isConnected) return;
    const serial = ++compositionRequest;
    request(scope + '/context-composition').then(composition => {
      if (serial !== compositionRequest || host._abilityGeneration !== generation || !chart.element.isConnected) return;
      compositionStamp = composition?.revision ?? null;
      compositionData = composition;
      // 'busy' means the pointer or keyboard is inspecting the chart; retry a
      // couple of times, then leave it to the poll. The figures repaint either way.
      paintTokenFigures(page);
      if (paintChart({ live: true }) === 'busy' && attempt < 2) {
        clearTimeout(compositionRetry);
        compositionRetry = setTimeout(() => refreshComposition(attempt + 1), 900);
      }
    }).catch(() => {});
  };
  // Poll the cheap revision stamp instead of the estimate: one save-triggered
  // re-read still happens below, so a change made here is immediate; the stamp
  // covers configuration saved in another tab or chat.
  let revisionRequest = 0;
  const checkComposition = (force = false) => {
    if (host._abilityGeneration !== generation || !chart.element.isConnected) return;
    const serial = ++revisionRequest;
    request(scope + '/context-composition/revision').then(payload => {
      if (serial !== revisionRequest || host._abilityGeneration !== generation || !chart.element.isConnected) return;
      const revision = payload?.revision ?? null;
      if (!force && (revision === null || revision === compositionStamp)) return;
      compositionStamp = revision;
      refreshComposition();
    }).catch(() => {});
  };
  // Keep this page's ability model in step with a save, for the rows drawn from it later.
  const applySavedMode = (ability, kind, mode, name = null) => {
    if (kind === 'ability') { ability.visibility = mode; return; }
    if (kind === 'tool') {
      const tool = (ability.tools || []).find(item => item.name === name);
      if (tool) tool.mode = mode;
      return;
    }
    if (!name || name === 'core') ability.skill_visibility = mode;
    const skill = (ability.general_skills || [])
      .find(item => (item.skill_id || 'core') === (name || 'core'));
    if (skill) skill.mode = mode;
  };
  const status = node('p', 'v3-ability-status');
  status.setAttribute('role', 'status');
  status.textContent = options.administratorNotice || '';
  // The skills' own text, read when somebody first searches; the results are then drawn once more.
  const skillTexts = [];
  const loadSkillTexts = () => {
    const waiting = skillTexts.splice(0);
    if (waiting.length) void Promise.all(waiting.map(load => load())).then(() => search.apply());
  };
  const search = createPageSearch({ label: 'Search abilities',
    placeholder: 'Search abilities, skills, tools and prompts', value: searchText, root: page,
    onQuery: value => { searchText = value.trim(); if (searchText) loadSkillTexts(); } });
  // Every change here waits in the draft: its control turns orange, as on Models, until Save, Reset, an
  // undo or a change back. A tint is sized to its control, so it is drawn again whenever the page moves.
  const paintDraft = () => {
    if (!canManage || host._abilityGeneration !== generation) return;
    const marked = draft.marks(levelId);
    for (const element of page.querySelectorAll('[data-draft-key]')) _markDrafted(element, marked.has(element.dataset.draftKey), { fit: element.dataset.draftFit !== 'row' });
  };
  // A core skill or tool has no flag to change.
  const markable = (row, key) => { const flag = row.querySelector('.ac-state-flag'); if (flag) flag.dataset.draftKey = key; };
  const shownMode = (ability, kind, name) => kind === 'ability' ? ability.visibility
    : kind === 'tool' ? (ability.tools || []).find(item => item.name === name)?.mode
    : (ability.general_skills || []).find(item => (item.skill_id || 'core') === (name || 'core'))?.mode || ability.skill_visibility;
  // A failure leaves the control unchanged and shows the reason in red under its row.
  const save = async (ability, kind, mode, control, toolName = null) => {
    const input = control.querySelector('input') || control;
    const row = control.closest('.spl-item');
    row?.nextElementSibling?.classList.contains('v3-toggle-error') && row.nextElementSibling.remove();
    input.disabled = true;
    _markSaving(control);
    const from = shownMode(ability, kind, toolName);
    try {
      if (levelId !== 'operator' || kind === 'ability') {
        const level = structuredClone(data.capability_levels.levels[levelId]);
        const key = kind === 'ability' ? 'ability_exposure' : kind === 'tool' ? 'tool_exposure' : 'skill_exposure';
        const id = kind === 'tool' ? toolName : kind === 'skill' && toolName && toolName !== 'core' ? ability.id + ':' + toolName : ability.id;
        level[key] ||= {};
        level[key][id] = mode;
        const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
          { expected_revision: data.capability_levels.revision, level, shown: { path: [key, id], from, to: mode } });
        data.capability_levels = saved.capability_levels;
      } else {
        const path = scope + '/abilities/' + encodeURIComponent(ability.id) +
          (kind === 'tool' ? '/tools/' + encodeURIComponent(toolName) + '/mode' :
            kind === 'skill' && toolName && toolName !== 'core'
              ? '/skills/' + encodeURIComponent(toolName) + '/visibility'
              : '/' + (kind === 'skill' ? 'skill-visibility' : 'visibility'));
        const saved = await request(path, 'PUT', { visibility: mode, expected_revision: data.revision, shown: { from, to: mode } });
        data.revision = saved.revision;
      }
      applySavedMode(ability, kind, mode, toolName);
      // The save changed the persisted configuration this estimate is computed from.
      refreshComposition();
      if (input.type === 'checkbox') {
        input.checked = mode !== 'off';
        input.setAttribute('aria-label', input.getAttribute('aria-label').replace(/: \w+\./, ': ' + mode + '.'));
      }
      const item = kind === 'ability' && control.closest('.spl-item');
      if (item) item.dataset.exposure = mode;
      input.disabled = false;
      _flashSaveCheck(control, 'draft');
    } catch (error) {
      const message = 'Could not change availability: ' + (error.status === 409
        ? 'settings changed elsewhere. Reload and try again.' : error.message || 'unknown error');
      _flashSaveCheck(control, false, message);
      const note = node('p', 'v3-toggle-error', message);
      note.setAttribute('role', 'alert');
      row ? row.after(note) : (status.textContent = message);
      input.disabled = false;
      throw error;
    }
  };
  const modeMenu = (ability, kind, current, toolName = null, anchorOnly = false) => {
    const trigger = _buildMoreButton(() => modes.map(mode => ({
      icon: mode === 'off' ? 'eye-off' : mode === 'loaded' ? 'eye' : 'download',
      label: modeLabel(mode), checked: trigger._mode === mode,
      disabled: !canManage,
      action: () => save(ability, kind, mode, trigger._floatingMenuOwner || trigger, toolName)
        .then(() => { trigger._mode = mode; trigger._floatingMenuOwner?._showMode?.(mode); }, () => {}),
    })), { title: 'Choose ' + kind + ' availability' });
    trigger._mode = current;
    if (anchorOnly) trigger.classList.add('ac-ability-more-anchor');
    return trigger;
  };
  // An open tool row shows its skill and its parameters, both from one read: a tool
  // with no skill still has parameters.
  const toolDetails = (ability, tool) => request(scope + '/abilities/' + encodeURIComponent(ability.id) +
    '/tools/' + encodeURIComponent(tool) + '/skill-content').then(result => [
    rowSection('Tool skill', result.content ? readOnlyText(tool + ' skill', result.content) : node('div', 'ab-row-empty', 'No tool skill.')),
    rowSection('Parameters', parameterList(result.definition?.parameters)),
    ...(result.definition ? [rowSection('Sent to the model', rawDefinition(result.definition))] : []),
  ]);
  const toolPolicy = () => data.capability_levels?.levels?.[levelId] || data.permissions;
  // An ability's page is pushed onto the group's subpage, which draws its back header.
  const pageShell = () => { const element = node('div', 'ab-config'); return { element, body: element }; };
  const buildAbilityBody = (detail, ability) => {
    if (detail.childElementCount) return;
    const config = pageShell();
    if (ability.id === 'mcp') config.body.append(buildMcpControls({ ability, request, scope,
      canManage, levelId, status }));
    // Main Notes carries the Main Chat settings; its on/off is this ability's own toggle.
    if (ability.id === 'main_notes' && ability.visibility !== 'off') {
      const mainChat = node('div', 'ab-main-chat');
      config.body.append(mainChat);
      renderMainChat(mainChat, request, { agentId, canManage: canManage && levelId === 'operator' })
        .catch(error => mainChat.append(node('p', 'ac-hint', 'Main Chat unavailable: ' + error.message)));
    }
    const tools = _buildAbilitySettingsList();
    // Everything the ability holds is a row of this one list, drawn as the abilities' own rows are.
    tools.classList.add('v3-ability-tools', 'ab-rows');
    const generalSkills = ability.general_skills ||
      (ability.has_skill ? [{ skill_id: 'core', title: 'Skill',
        when_to_use: ability.skill_summary || '', mode: ability.skill_visibility || 'on_request' }] : []);
    for (const entry of generalSkills) {
      const skill = buildSkillRow(entry, {
        canEdit: canManage && levelId==='operator',
        menu: modeMenu(ability, 'skill', entry.mode || 'on_request', entry.skill_id, true),
        loadContent: () => request(scope + '/abilities/' + encodeURIComponent(ability.id) +
          (entry.skill_id === 'core' ? '/skill-content' :
            '/skills/' + encodeURIComponent(entry.skill_id) + '/content')),
      });
      markable(skill, 'skill/' + ability.id + (!entry.skill_id || entry.skill_id === 'core' ? '' : ':' + entry.skill_id));
      attachTokenFigure(skill, 'skill:' + ability.id + ':' + (entry.skill_id || 'core'));
      tools.append(skill);
    }
    if (ability.id === 'shop') tools.append(blockRow({ icon: PLUG_ICON, name: 'Shop connection', desc: 'Your shop’s address and its keys',
      content: buildShopControls({ ability, request, scope, canManage, levelId }) }));
    if (canManage && (ability.id === 'github' || ability.id === 'gitlab')) {
      tools.append(buildAuthorizedAccess({ provider: ability.id, agentId, request }));
    }
    if (ability.id === "git_control" && canManage) tools.append(blockRow({ icon: BRANCH_ICON, name: 'Remote sites',
      desc: 'GitHub holds the source, Cloudflare builds and serves it',
      content: buildSourceControlControls({ data: sourceSites, request, scope, enabled: levelId === "operator", status, rerender }) }));
    const administrator = buildAdministratorControls({ ability, data, repository, request, scope,
      levelId, status,
      rerender });
    // Web Search's provider settings stay below its tools; other abilities lead with theirs.
    const settings = administrator ? [...administrator.children] : [];
    dressSettings(settings.filter(row => row.classList.contains('list-row')));
    if (ability.id !== 'web_search') tools.append(...settings);
    // Every user sees their own saved sign-ins, whoever manages the agent.
    if (ability.id === 'browser_control') tools.append(buildBrowserSites({ request }));
    if (ability.id === 'browser_control' && canManage) {
      tools.append(buildBrowserNeeds({ data, agentId, canEdit: levelId === 'operator', helpersRow: () => settings.find(row => row.dataset.draftKey === 'setting/browser_control/helper_sites') }));
    }
    // Own-browser permissions, once the agent may use the person's own browser (Own or Both).
    if (ability.id === 'browser_control') {
      tools.append(buildOwnLevels({ data, levelId, canEdit: canManage, request, scope, status }));
    }
    for (const tool of ability.tools || []) {
      const effectiveTool = (projection(ability).tools || []).find(item => item.name === tool.name) || tool;
      const saveToolPermission = async mode => {
        const level = data.capability_levels?.levels?.[levelId];
        const policy = structuredClone(level || data.permissions || {});
        policy.tool_permissions ||= {};
        const from = policy.tool_permissions[tool.name] || effectiveTool.default || 'require_approval';
        // Choosing the <tool>.tool.json default clears this level's override.
        if (mode === effectiveTool.default) delete policy.tool_permissions[tool.name];
        else policy.tool_permissions[tool.name] = mode;
        try {
          // Update this page's copy from the response instead of re-reading the whole
          // page: the toggle already shows the choice, and the next save needs the new revision.
          if (level) {
            const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
              { expected_revision: data.capability_levels.revision, level: policy, shown: { path: ['tool_permissions', tool.name], from, to: mode } });
            data.capability_levels = saved.capability_levels;
          } else {
            const saved = await request(scope + '/ability-permissions', 'PUT', {
              expected_revision: data.permissions.revision,
              ability_permissions: policy.ability_permissions || {},
              tool_permissions: policy.tool_permissions,
            });
            data.permissions = { ...data.permissions, ...saved };
          }
          status.textContent = '';
          refreshComposition();
        } catch (error) {
          status.textContent = error.status === 409 ? 'Settings changed. Reload before saving: ' + error.message : error.message;
          throw error;
        }
      };
      const toolRow = _buildToolRow({
        ...tool,
        description: [toolMissingReason(ability, tool), tool.description].filter(Boolean).join(': '),
        callCount: tool.call_count,
        repeats: repeatsByTool.own.get(tool.name),
        everyone: repeatsByTool.everyone && {
          7: repeatsByTool.everyone['7']?.[tool.name] || null,
          30: repeatsByTool.everyone['30']?.[tool.name] || null,
          updated_at: repeatsByTool.everyone.updated_at ?? null,
          failed_accounts: repeatsByTool.everyone.failed_accounts ?? 0,
        },
        // The control edits the agent's configured layer (the selected level when
        // one exists, as saveToolPermission writes). Effective access can still be
        // Deny because of the account tier, visibility or port status.
        permMode: toolPolicy()?.tool_permissions?.[tool.name] || effectiveTool.default || 'require_approval',
        locked: tool.locked === true || tool.mode === 'core',
        role_blocked: tool.role_blocked === true || effectiveTool.role_blocked === true,
        tierBlocked: effectiveTool.effective?.reason === 'tier_denied',
        agentOff: !!data.capability_levels?.levels?.[levelId] &&
          agentWideOff(data.permissions?.tool_permissions, tool.name),
      }, {
        canEdit: canManage,
        showPerm: true,
        draft: true,
        // Clears the agent-wide Off; the level's own choice then applies again.
        onAgentOn: async () => {
          const tools = toolOnForAgent(data.permissions?.tool_permissions, tool.name);
          try {
            const saved = await request(scope + '/ability-permissions', 'PUT', {
              expected_revision: data.permissions.revision,
              ability_permissions: data.permissions.ability_permissions || {},
              tool_permissions: tools,
            });
            data.permissions = { ...data.permissions, ...saved, tool_permissions: tools };
            return await rerender({ administratorNotice: 'Turned on for the whole agent. Press Save to keep it.' });
          } catch (error) {
            status.textContent = error.status === 409 ? 'Settings changed. Reload before saving: ' + error.message : error.message;
          }
        },
        onExecutionChange: async (_, settings, from) => {
          try {
            const saved = await request(scope + '/abilities/' + encodeURIComponent(ability.id) +
              '/tools/' + encodeURIComponent(tool.name) + '/execution', 'PUT',
              { expected_revision: data.revision, settings, shown: { from, to: settings } });
            data.revision = saved.revision;
            status.textContent = '';
            refreshComposition();
          } catch (error) {
            status.textContent = error.status === 409
              ? 'Settings changed. Reload before saving: ' + error.message : error.message;
            throw error;
          }
        },
        onResultDeduplicationChange: async (_, included) => {
          try {
            const saved = await request(scope + '/abilities/' + encodeURIComponent(ability.id) +
              '/tools/' + encodeURIComponent(tool.name) + '/result-deduplication', 'PUT',
              { expected_revision: data.revision, included, shown: { from: !included, to: included } });
            data.revision = saved.revision;
            status.textContent = '';
            refreshComposition();
          } catch (error) {
            status.textContent = error.status === 409
              ? 'Settings changed. Reload before saving: ' + error.message : error.message;
            throw error;
          }
        },
        onPermissionChange: (_, mode) => saveToolPermission(mode),
        onVisibilityChange: (_, mode) => save(ability, 'tool', mode, toolRow.querySelector('.ac-state-flag'), tool.name),
      });
      markable(toolRow, 'tool/' + tool.name);
      if (tool.supported === false) toolRow.querySelector('.ac-tool-name').style.color = 'var(--danger)';
      attachTokenFigure(toolRow, 'tool:' + ability.id + ':' + tool.name);
      makeRowExpandable(toolRow, { icon: WRENCH_ICON, load: () => toolDetails(ability, tool.name) });
      tools.append(toolRow);
    }
    if (ability.id === 'web_search') tools.append(...settings);
    config.body.append(tools);
    // An entry with no working code says so plainly instead of the port note.
    if (notYetAvailable(ability)) {
      // One still on can be switched off, but not back on until it is available: say so before the click.
      config.body.append(node('p', 'v3-ability-note', ability.visibility === 'off'
        ? 'Not available yet, so it can’t be switched on.'
        : 'Not available yet. If you switch it off, you can’t switch it on again until it is.'));
    } else if (ability.migration_note) config.body.append(node('p', 'v3-ability-note', ability.migration_note));
    detail.append(config.element);
  };
  // Two-stage register: the list shows one row per ability group, and a group's page
  // lists its abilities as the same rows, each opening the shared config page.
  const categories = [...groups].map(([groupId, group]) => ({
    id: 'g-' + groupId, title: group.name, hint: groupHint(group),
    lucide: group.icon || 'shield', color: group.color || '', svg: group.svg || '',
    figure: tokenFigure('group:' + groupId),
  }));
  page.append(hero, stack);
  // The search stands on the page, over the cards it looks through; the prompts come first in them.
  lists.before(search.element);
  // A page opened in one card takes the place of everything under the search field, and leaving it
  // brings the rest back.
  let openCard = null, promptsRegister = null;
  const showOnly = card => {
    openCard = card;
    for (const other of lists.children) other.hidden = !!card && other !== card;
  };
  // `next` is what the chart shows for the page opened in `card`; null when the card shows its rows again.
  const pageOpened = (card, next) => {
    if (next) {
      showOnly(card);
      (card === registerCard ? promptsRegister : register)?.close();
      scopeChart(next);
    } else if (openCard === card) { showOnly(null); scopeChart(); }
    requestAnimationFrame(paintDraft);
  };
  // The prompts are one row like the ability groups', in a card of their own; it opens to each prompt.
  if (canManage) {
    const failed = slotsResult.failed === true, modes = draft.modes(), card = node('section', 'card ab-card ab-register');
    card.setAttribute('aria-label', 'Prompts');
    lists.prepend(card);
    promptsRegister = createSubpageList(card, { label: 'Prompts',
      categories: [{ id: 'prompts', title: 'Prompts', hint: promptsHint(slots, failed, modes), lucide: 'file-text', figure: tokenFigure('prompts') }],
      onCategory: id => pageOpened(card, id && { prompts: true }) });
    createSubpage(promptsRegister.stage, { id: 'prompts', title: 'Prompts' }).body.append(buildPromptsList({ slots, failed, figureFor: tokenFigure, agentId, form: draft.promptForm,
      modes, editModes: identity?.can_manage === true, writeMode: draft.writeMode,
      path: scope + '/slots', request,
      write: (name, content, revision) => request(scope + '/slots/' + encodeURIComponent(name), 'PUT', { content, expected_revision: revision }),
      added: () => rerender({ administratorNotice: '' }).catch(error => { status.textContent = error.message; }) }));
  }
  // Saved settings that name a renamed or removed tool, ability or skill no longer apply.
  const stale = canManage ? buildStaleSettings({ data, abilities: data.abilities || [], request, scope, rerender, status }) : null;
  if (stale) {
    const card = node('section', 'card ab-card');
    card.append(stale);
    registerCard.before(card);
  }
  const register = createSubpageList(registerCard, {label: 'Ability groups', categories,
    onCategory: id => pageOpened(registerCard, id && { group: id.slice(2) })});
  const leave = () => {
    const open = chartScope;
    promptsRegister?.close();
    register.close();
    return open;
  };
  const abilityPages = new Map();
  for (const [groupId, group] of groups) {
    const section = createSubpage(register.stage, {id: 'g-' + groupId, title: group.name});
    // The group's page lists its abilities; an ability's page is pushed on top of it,
    // under the same back header (back, Escape and the back press return to the list).
    const holder = node('div', 'ab-holder');
    section.body.append(holder);
    const items = [];
    const rowInfo = new Map();
    let current = null;
    const bodies = new Map();
    // Built ability pages wait here between visits. The list holder shows only the
    // ability rows, so a page parked anywhere else would render inline in the list.
    const parked = node('div', 'ab-parked');
    parked.hidden = true;
    const searchIndex = node('div', 'ab-search-index');
    searchIndex.style.display = 'none';
    // A result opens its ability's page from wherever the cards stand.
    const showResult = ability => {
      search.clear();
      while (register.depth() > 1) register.pop();
      register.open('g-' + groupId);
      openAbility(ability);
    };
    const openFromSearch = (ability) => (event) => {
      if (!search.value()) return;
      if (event.target?.closest?.('button, a, input, select, .list-control')) return;
      showResult(ability);
    };
    const addSearchRow = (ability, {title, desc, text, kind, toolName}) => {
      const { row } = createBriefRow(null, { title, hint: desc, className: 'ab-search-result ' + (kind === 'tool' ? 'ac-tool-row' : 'ability-skill-row') });
      row.dataset.searchItem = '';
      addTile(row, kind === 'tool' ? WRENCH_ICON : NOTE_ICON);
      row.tabIndex = 0;
      const base = [ability.name, title, desc, text || ''].filter(Boolean).join(' ');
      row.dataset.search = base;
      row.addEventListener('click', openFromSearch(ability));
      row.addEventListener('keydown', (event) => { if (event.key === 'Enter') showResult(ability); });
      searchIndex.append(row);
      if (kind === 'tool' && toolName) {
        // Pull schema/param details in the background so searches can match parameter names/descriptions.
        request(scope + '/abilities/' + encodeURIComponent(ability.id) + '/tools/' + encodeURIComponent(toolName) + '/skill-content')
          .then(result => {
            const bits = [base];
            const def = result?.definition;
            const props = def?.parameters?.properties || {};
            for (const [pname, spec] of Object.entries(props)) {
              bits.push(pname, spec?.description || '', [].concat(spec?.type || []).join(' '));
              if (Array.isArray(spec?.enum)) bits.push(spec.enum.map(String).join(' '));
            }
            if (result?.content) bits.push(result.content);
            row.dataset.search = bits.filter(Boolean).join(' ');
          }).catch(() => {});
      }
      return row;
    };
    const indexAbility = (ability) => {
      for (const skill of (ability.general_skills || [])) {
        const row = addSearchRow(ability, {title: skill.title || skill.skill_id, desc: skill.when_to_use || '', kind: 'skill', text: skill.skill_id || ''});
        const skillId = skill.skill_id || 'core';
        skillTexts.push(() => request(scope + '/abilities/' + encodeURIComponent(ability.id) + '/skills/' + encodeURIComponent(skillId) + '/content')
          .then(result => {
            const content = result?.content || '';
            if (content) row.dataset.search = [row.dataset.search, content].filter(Boolean).join(' ');
          }).catch(() => {}));
      }
      for (const tool of (ability.tools || [])) {
        addSearchRow(ability, {title: tool.name, desc: tool.description || '', kind: 'tool', toolName: tool.name});
      }
    };
    const bodyFor = ability => {
      if (bodies.has(ability.id)) return bodies.get(ability.id);
      const pageHost = node('div', 'ab-page');
      pageHost.dataset.abilityId = ability.id;
      buildAbilityBody(pageHost, ability);
      paintTokenFigures(pageHost);
      bodies.set(ability.id, pageHost);
      parked.append(pageHost);
      return pageHost;
    };
    const openAbility = ability => {
      if (current) register.pop();
      const pageHost = bodyFor(ability);
      const entry = {element: pageHost, abilityId: ability.id};
      const pushed = register.push({title: ability.name, body: pageHost, anyWidth: true, onPop: () => {
        if (current === entry) { current = null; scopeChart({ group: groupId }); }
        // Keep the built page so it can be opened again.
        if (!pageHost.isConnected) parked.append(pageHost);
        holder.querySelector('.spl-row[data-register-link="' + ability.id + '"]')?.focus({preventScroll: true});
      }});
      if (pushed) { current = entry; scopeChart({ group: groupId, ability: ability.id }); requestAnimationFrame(paintDraft); }
    };
    for (const ability of group.items) {
      const projected = projection(ability);
      // Port status is independent of visibility, credentials and caller permissions.
      const unfinished = unfinishedReason(ability);
      const roleBlocked = ability.role_blocked === true || projected.role_blocked === true;
      const tierBlocked = projected.effective?.reason === 'tier_denied';
      // Listed in the catalog with no working code yet (for example a service that cannot be signed in to).
      const notYet = notYetAvailable(ability);
      // One line under the name: why it is red, then why it is blocked, else what it does.
      const about = notYet ? ability.description
        : tierBlocked ? 'Unavailable on the agent owner’s tier'
        : roleBlocked ? 'Not available to this level' : ability.description;
      const hint = [unfinished, about].filter(Boolean).join(': ');
      const toggleWrap = node('label', 'conn-toggle-wrap list-switch');
      // The switch stays inside the page: the register must not adopt it as the page toggle.
      toggleWrap.dataset.inlineSwitch = '';
      toggleWrap.dataset.draftKey = 'ability/' + ability.id;
      const toggle = node('input', 'conn-toggle');
      toggle.type = 'checkbox';
      // Base holds the loaders and core tools, so it is always on.
      // An entry with nothing to run cannot be switched on; one already on can still be switched off.
      toggle.disabled = !canManage || ability.id === 'base' || roleBlocked || (notYet && ability.visibility === 'off');
      toggle.checked = ability.visibility !== 'off';
      toggle.setAttribute('aria-label', ability.name + ' on or off');
      // An ability is only a group: On lets its tools and skills follow their own settings.
      toggle.addEventListener('click', event => {
        event.preventDefault();
        event.stopPropagation();
        // Switched off and on again, it is what it was before.
        const before = draft.before(levelId, ['ability_exposure', ability.id]);
        save(ability, 'ability', ability.visibility !== 'off' ? 'off' : before && before !== 'off' ? before : 'loaded', toggleWrap).catch(() => {});
      });
      toggleWrap.append(toggle, node('span', 'conn-toggle-track'));
      if (ability.id === 'base') {
        toggle.checked = true;
        tipAnchor(toggleWrap, 'Base can’t be turned off. It holds the core tools every agent needs.');
        toggleWrap.setAttribute('aria-label', 'Base is always on');
      }
      items.push({id: ability.id, title: ability.name, hint, icon: ability.icon || 'box', svg: ability.icon_svg || '',
        trailing: toggleWrap, figure: tokenFigure('ability:' + ability.id),
        onSelect: () => openAbility(ability)});
      // The ability row matches its own name/description; its tool and skill rows match themselves.
      rowInfo.set(ability.id, {unfinished,
        search: [ability.name, ability.description, ability.skill_summary].filter(Boolean).join(' ')});
      abilityPages.set(ability.id, {groupId, open: () => openAbility(ability)});
      // Lightweight searchable rows (results open the real config page on click).
      indexAbility(ability);
    }
    // Stage 2 is the register's own row list: the same rows as the group list, with the
    // ability's switch beside each one.
    createSubpageLinks(holder, {label: group.name + ' abilities', items});
    for (const [id, info] of rowInfo) {
      const button = holder.querySelector('.spl-row[data-register-link="' + id + '"]');
      const item = button?.closest('.spl-item');
      if (!button || !item) continue;
      item.dataset.abilityId = id;
      item.dataset.searchItem = '';
      item.dataset.searchIn = 'g-' + groupId;
      item.dataset.search = info.search;
      button.dataset.abilityId = id;
      if (info.unfinished) button.querySelector('.spl-title').style.color = 'var(--danger)';
    }
    // Hidden index rows give page search actual config rows (tool/skill) to show as results.
    holder.append(searchIndex, parked);
  }
  stack.append(status);
  closeFloatingMenu();
  const scroller = host.closest('#content, #main-panel') || document.scrollingElement, scrolled = scroller?.scrollTop, focused = document.activeElement;
  const reopen = options.leave?.();
  // Where the pill has no page column to float in, it is in the host itself and stays there.
  const kept = host._abilityPill?.pill?.element;
  host.replaceChildren(page, ...(kept?.parentElement === host ? [kept] : []));
  if (canManage) {
    // The page draws itself again after a save, an undo or another level; the pill stays, so it
    // widens and narrows instead of starting over.
    const bar = host._abilityPill ||= {};
    if (!bar.pill?.element.isConnected) {
      bar.pill?.destroy();
      bar.pill = mountSavePill(host, { leavePrompt: 'This page has unsaved ability settings. Leave it?', onSave: () => bar.save(), onReset: () => bar.reset() });
    }
    const pill = bar.pill;
    Object.assign(bar, {
      reset: async () => { draft.reset(); await rerender({ administratorNotice: '' }); },
      save: async () => {
        try {
          const kept = await draft.save();
          await rerender({ administratorNotice: (draft.changes().length ? 'Saved, except the changes still listed at the bottom right.' : 'Saved.') + (kept.length ? ' These levels kept their stricter value: ' + kept.join(', ') + '.' : '') });
        } catch (error) {
          const saveError = error.status === 409 ? CONFLICT : error.message;
          // Part of the draft may be saved: the page is read again and lists only the rest.
          // The status line repeats a refusal that leaves nothing to send again.
          const lost = error.status === undefined || error.status === 409;
          try { await rerender({ administratorNotice: lost ? '' : saveError, saveError }); }
          catch {
            showChanges();
            if (!draft.changes().length) status.textContent = 'Everything was sent, but the page could not be read again. Reload the page.';
            throw Error(saveError);
          }
        }
      },
    });
    const showChanges = result => pill.set({ result: [result, draft.changes().some(change => change.held) && HELD].filter(Boolean).join(' '), changes: draft.changes().map(({ label, undo }) => ({ label, undo: async () => { undo(); await rerender({ administratorNotice: '' }); } })) });
    draft.onChange(() => { showChanges(); paintDraft(); });
    showChanges(options.saveError);
    if (options.saveError && !options.administratorNotice && !draft.changes().length) status.textContent = 'Saved.';
    const ladder = data.capability_levels || {};
    const showLevel = () => ladder.order?.length && pill.setLevel({ levels: ladder.order.map(id => ({ id, name: ladder.levels?.[id]?.name || id, refusal: () => levelRefusal(agentId, identity, id, ladder.levels?.[id]?.name) })), value: levelId,
      label: 'Capability level to configure', onChange: id => rerender({ levelId: id, administratorNotice: '' }).catch(error => {
        // The page still edits the old level, so the picker says so.
        status.textContent = error.message;
        showLevel();
      }) });
    showLevel();
  } else { host._abilityPill?.pill?.destroy(); host._abilityPill = null; }
  window.lucide?.createIcons({ nodes: [...page.querySelectorAll('[data-lucide]:not(.lucide)')] });
  promptsRegister?.present();
  register.present();
  // A group row is the group; its ability rows are what a search shows as results.
  for (const row of page.querySelectorAll('.spl-row[data-register-for]')) {
    row.dataset.searchGroup = row.dataset.registerFor;
    row.dataset.search = row.querySelector('.spl-title')?.textContent || '';
  }
  // The matching rows replace the cards while a query is present, in a card of their own.
  search.setList(lists);
  search.element.nextElementSibling.classList.add('card', 'ab-card');
  search.element.nextElementSibling.querySelector('.page-search-matches').classList.add('ab-rows');
  paintTokenFigures(page);
  paintDraft();
  if (typeof ResizeObserver === 'function') new ResizeObserver(paintDraft).observe(lists);
  // Drawn again, the page stays where the person was: the same page open, at the same height, unanimated.
  if (reopen) {
    page.classList.add('ab-redrawn', 'ab-restoring');
    if (reopen.prompts) promptsRegister?.open('prompts');
    else if (groups.has(reopen.group)) {
      register.open('g-' + reopen.group);
      const open = abilityPages.get(reopen.ability);
      if (open?.groupId === reopen.group) open.open();
    }
    const settle = () => { if (scroller) scroller.scrollTop = scrolled; };
    settle();
    requestAnimationFrame(settle);
    setTimeout(() => {
      page.classList.remove('ab-restoring');
      // Opening a page moves the focus to its back button. That is its place only when it was in the page before.
      if (!focused?.isConnected || !page.contains(document.activeElement)) return;
      if (focused !== document.body) focused.focus({ preventScroll: true });
      if (page.contains(document.activeElement)) document.activeElement.blur(); // The pill's Save is gone by now.
    }, 240);
  }
  // LIVE-CONTEXT-CHART: poll the cheap revision stamp every two seconds while the
  // tab is visible and the page is on screen, and re-read the estimate only when
  // the stamp moved. Hidden tabs and unmounted pages poll nothing; returning to the
  // tab re-reads at once; the chart itself refuses to repaint under a pointer.
  host._abilityPoll = setInterval(() => {
    if (host._abilityGeneration !== generation || !chart.element.isConnected ||
        document.visibilityState !== 'visible' || !page.getClientRects().length) return;
    checkComposition();
  }, 2000);
  host._abilityVisibilityHandler = () => {
    if (host._abilityGeneration !== generation || !chart.element.isConnected) {
      document.removeEventListener('visibilitychange', host._abilityVisibilityHandler);
      return;
    }
    if (document.visibilityState === 'visible' && page.getClientRects().length) {
      checkComposition(true);
    }
  };
  document.addEventListener('visibilitychange', host._abilityVisibilityHandler);
}
