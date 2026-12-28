import { brand } from '../../../shared-assets/brand/brand.js';
import { agentWideOff, toolOnForAgent } from './agent-wide.js';
import { buildSourceControlControls } from "./source-control.js";
import { buildAuthorizedAccess } from "./authorized-access.js";
// V3 data adapter for the v2 Abilities composition, prompts group, and ability rows.
import { buildAbilitiesOverview } from './overview.js';
import { buildAdministratorControls } from './administrator.js';
import { buildBrowserSites } from './browser-sites.js';
import { buildOwnLevels } from './own-levels.js';
import { buildMcpControls } from './mcp.js';
import { buildShopControls } from './shop.js';
import { renderMainChat } from './main-chat.js';
import { buildPromptsGroup, promptsOf } from './prompts.js';
import { mountSavePill } from '../../../components/save-pill/save-pill.js';
import { levelRefusal } from '../visitor-level.js';
import { createAbilityDraft } from './draft.js';
import { effectiveLabel, notYetAvailable, readinessLabel } from './policy.js';
import { buildStaleSettings } from './stale-settings.js';
import { buildRuntimeCard } from './runtime.js';
import { buildOutsideAccess } from './outside-access.js';

import { _buildMoreButton, _buildToolRow, _buildAbilitySettingsList, closeFloatingMenu } from './ability-row-controls/ability-row-controls.js';
import { buildSkillRow, makeRowExpandable, rowSection, readOnlyText, parameterList, rawDefinition, WRENCH_ICON } from './rows.js';
import { createSubpageLinks, createSubpageList, createSubpage } from '../../../components/subpage-list/subpage-list.js';
import { createPageSearch } from '../../../components/page-search/page-search.js';
import { _markSaving, _flashSaveCheck } from '../../../components/models/dom-utils.js';
import { lookHero, lookCard, lookColumns, count } from '../settings-look/settings-look.js';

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
let expandedAbility = null;
// The context token figures: what each group, ability, skill and tool adds to the
// prompt now, and what it would add if everything under it were visible.
const tokenNumber = value => Number(value || 0).toLocaleString();
const tokenFigure = key => {
  const figure = document.createElement('span');
  figure.className = 'spl-figure';
  figure.dataset.tokenFor = key;
  return figure;
};
const paintTokenFigure = (figure, parts) => {
  figure.replaceChildren();
  parts.forEach((part, index) => {
    if (index) {
      const separator = document.createElement('i');
      separator.className = 'tok-sep';
      separator.textContent = ' / ';
      figure.append(separator);
    }
    const value = document.createElement('b');
    if (part.off) value.className = 'is-off';
    value.textContent = tokenNumber(part.value);
    figure.append(value);
  });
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
  const reads = [managed('/slots', { slots: [] }), managed('/context-composition', { tokens: 0 }),
    managed('/repository-connections', { load_failed: true }), managed('/source-control/sites', { load_failed: true }),
    // Who may use the agent, for the level picker; read once per visit.
    options.identity || request('/models/agents/' + encodeURIComponent(agentId) + '/identity').catch(() => null)];
  // The viewer's own repeat counts per tool and, for an administrator, every user's totals
  // (`all_users`), for each tool's Advanced policies; none on failure.
  const repeatsRead = request(scope + '/tool-use').then(
    (use) => ({ own: new Map((use.tools || []).map((row) => [row.tool, row.repeats])),
      everyone: use.all_users || null }),
    () => ({ own: new Map(), everyone: null }));
  const data = await request(scope + '/abilities');
  const canManage = data.authority?.can_manage === true;
  const [slotsResult, compositionResult, repository, sourceSites, identity] = canManage
    ? await Promise.all(reads) : [{ slots: [] }, { tokens: 0 }, null, null, null];
  const effective = canManage && effectiveRead ? await effectiveRead : data;
  const repeatsByTool = await repeatsRead;
  if (host._abilityGeneration !== generation) return;
  const effectiveAbilities = effective.abilities || [];
  const projection = ability => effectiveAbilities.find(item => item.id === ability.id) || ability;
  const rerender = next => renderAbilities(host, send, { ...options, saveError: '', draft, identity, ...next });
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
  const page = node('div', 'conn-tab-content v3-abilities-page');
  // The settings look: a hero, the ability register in the main card, and the context chart
  // with the level selector in a side card beside it when the page is wide enough.
  const hero = lookHero(page, { title: 'Abilities',
    lead: 'Choose what this agent can do, set each ability up, and decide how each tool runs: on its own, after approval, or not at all.' });
  const columns = lookColumns({ sideLabel: 'Context and capability level' });
  const registerCard = lookCard({ title: 'Ability groups', className: 'ab-register-card',
    hint: 'Open a group, then an ability, for its skills, tools and settings.' });
  const contextCard = lookCard({ title: 'Context', className: 'ab-context-card',
    hint: 'What the abilities add to every request now, and the level these settings are for.' });
  columns.main.append(registerCard.element);
  if (canManage && data.capability_levels?.levels?.[levelId]) {
    // Absent for the Designer agent, which no outside agent reaches.
    const outside = data.outside_agents ? buildOutsideAccess({ data, levelId, scope, request }) : null;
    columns.main.append(buildRuntimeCard({ data, levelId, scope, request, drafting: true,
      changed: () => outside?.refresh() }));
    if (outside) columns.main.append(outside.element);
  }
  columns.side.append(contextCard.element);
  const overview = buildAbilitiesOverview();
  overview.update(compositionResult, abilities, slots);
  // The composition carries one entry per ability and every figure reads it, so a
  // repaint after a save or a poll never rebuilds a row.
  let compositionData = compositionResult;
  // The chart follows the page: the whole agent on the group list, a group's abilities
  // on its page, and one ability's skills and tools on the ability's page.
  const chartScope = { group: null, ability: null };
  const scopedChart = () => {
    const group = (compositionData?.groups || []).find(item => (item.id || 'Other') === chartScope.group);
    if (!group) return [compositionData, abilities, slots];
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
    const [composition, shown, shownSlots] = scopedChart();
    return overview.update(composition, shown, shownSlots,
      { ...options, emptyText: chartScope.group ? 'Nothing in context' : undefined });
  };
  const scopeChart = (group, ability) => {
    chartScope.group = group;
    chartScope.ability = ability;
    paintChart();
  };
  const compositionAbility = id => {
    for (const group of compositionData?.groups || []) {
      const ability = (group.abilities || []).find(item => item.id === id);
      if (ability) return ability;
    }
    return null;
  };
  // Now and potential for a container, its own cost for a skill, schema and skill for a tool.
  const tokenParts = key => {
    const [kind, abilityId, name] = key.split(':');
    if (kind === 'prompts') return [{ value: compositionData?.prompt?.now }];
    if (kind === 'slot') {
      const slot = (compositionData?.prompt?.slots || []).find(item => item.name === abilityId);
      return [{ value: slot?.tokens }];
    }
    if (kind === 'group') {
      const group = (compositionData?.groups || []).find(item => item.id === abilityId);
      return [{ value: group?.now, off: !group?.now }, { value: group?.potential }];
    }
    const ability = compositionAbility(abilityId);
    if (kind === 'ability') {
      return [{ value: ability?.now, off: !ability?.now }, { value: ability?.potential }];
    }
    if (kind === 'tool') {
      const tool = (ability?.tools || []).find(item => item.name === name);
      return [{ value: tool?.schema_now, off: !tool?.schema_now },
        { value: tool?.skill_now, off: !tool?.skill_now }];
    }
    // A skill shows the cost it adds when visible, quieter while it is not in the prompt.
    const skill = name === 'core' ? ability?.guidance
      : (ability?.skills || []).find(item => item.name === name);
    return [{ value: skill?.potential, off: !skill?.now }];
  };
  const paintTokenFigures = root => {
    for (const figure of (root || page).querySelectorAll('[data-token-for]')) {
      paintTokenFigure(figure, tokenParts(figure.dataset.tokenFor));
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
    if (host._abilityGeneration !== generation || !overview.isConnected) return;
    const serial = ++compositionRequest;
    request(scope + '/context-composition').then(composition => {
      if (serial !== compositionRequest || host._abilityGeneration !== generation || !overview.isConnected) return;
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
    if (host._abilityGeneration !== generation || !overview.isConnected) return;
    const serial = ++revisionRequest;
    request(scope + '/context-composition/revision').then(payload => {
      if (serial !== revisionRequest || host._abilityGeneration !== generation || !overview.isConnected) return;
      const revision = payload?.revision ?? null;
      if (!force && (revision === null || revision === compositionStamp)) return;
      compositionStamp = revision;
      refreshComposition();
    }).catch(() => {});
  };
  // Keep the legend's inventory counts in step with a save before the chart
  // refreshes: the estimate carries token totals, while the counts come from this
  // page's ability model.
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
  // Repaints the hero's chips; set once the page is built.
  let paintHeroStats = () => {};
  const status = node('p', 'v3-ability-status');
  status.setAttribute('role', 'status');
  status.textContent = options.administratorNotice || '';
  const search = createPageSearch({ label: 'Search abilities',
    placeholder: 'Search abilities, skills, tools and prompts', value: searchText, root: page,
    onQuery: value => { searchText = value.trim(); } });
  const prompts = canManage ? await buildPromptsGroup(request, agentId,
    { figureFor: name => tokenFigure('slot:' + name), onDrawn: root => paintTokenFigures(root) }) : null;
  if (host._abilityGeneration !== generation) return;
  // Reload sits with the level selector so it is reachable without scrolling the whole list.
  const reload = node('button', 'btn btn-sm', 'Reload abilities');
  reload.type = 'button';
  reload.onclick = () => rerender({ administratorNotice: '' }).catch(error => { status.textContent = error.message; });
  overview.querySelector('[data-tier-selector]').replaceChildren(node('div', 'ac-hint', canManage
    ? 'Editing ' + (data.capability_levels?.levels?.[levelId]?.name || 'Operator') + '. Pick the level at the bottom right. Higher agent levels and app account policy cap effective access.'
    : 'Read-only effective access for your agent membership.'), reload);

  // The spinner covers the control until the save returns, then a check; the page
  // keeps the returned revision instead of re-reading everything. A failure leaves
  // the control unchanged and shows the reason in red under its row.
  const save = async (ability, kind, mode, control, toolName = null) => {
    const input = control.querySelector('input') || control;
    const row = control.closest('.spl-item');
    row?.nextElementSibling?.classList.contains('v3-toggle-error') && row.nextElementSibling.remove();
    input.disabled = true;
    _markSaving(control);
    try {
      if (levelId !== 'operator' || kind === 'ability') {
        const level = structuredClone(data.capability_levels.levels[levelId]);
        const key = kind === 'ability' ? 'ability_exposure' : kind === 'tool' ? 'tool_exposure' : 'skill_exposure';
        const id = kind === 'tool' ? toolName : kind === 'skill' && toolName && toolName !== 'core' ? ability.id + ':' + toolName : ability.id;
        level[key] ||= {};
        level[key][id] = mode;
        const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
          { expected_revision: data.capability_levels.revision, level });
        data.capability_levels = saved.capability_levels;
      } else {
        const path = scope + '/abilities/' + encodeURIComponent(ability.id) +
          (kind === 'tool' ? '/tools/' + encodeURIComponent(toolName) + '/mode' :
            kind === 'skill' && toolName && toolName !== 'core'
              ? '/skills/' + encodeURIComponent(toolName) + '/visibility'
              : '/' + (kind === 'skill' ? 'skill-visibility' : 'visibility'));
        const saved = await request(path, 'PUT', { visibility: mode, expected_revision: data.revision });
        data.revision = saved.revision;
      }
      applySavedMode(ability, kind, mode, toolName);
      if (kind === 'ability') paintHeroStats();
      // The save changed the persisted configuration this estimate is computed from.
      refreshComposition();
      if (input.type === 'checkbox') {
        input.checked = mode !== 'off';
        input.setAttribute('aria-label', input.getAttribute('aria-label').replace(/: \w+\./, ': ' + mode + '.'));
      }
      const item = kind === 'ability' && control.closest('.spl-item');
      if (item) item.dataset.exposure = mode;
      input.disabled = false;
      _flashSaveCheck(control, true);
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
    if (ability.id === 'shop') config.body.append(buildShopControls({ ability, request, scope,
      canManage, levelId, status }));
    // Main Notes carries the Main Chat settings; its on/off is this ability's own toggle.
    if (ability.id === 'main_notes' && ability.visibility !== 'off') {
      const mainChat = node('div', 'ab-main-chat');
      config.body.append(mainChat);
      renderMainChat(mainChat, request, { agentId, canManage: canManage && levelId === 'operator' })
        .catch(error => mainChat.append(node('p', 'ac-hint', 'Main Chat unavailable: ' + error.message)));
    }
    const tools = _buildAbilitySettingsList();
    tools.classList.add('v3-ability-tools');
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
      attachTokenFigure(skill, 'skill:' + ability.id + ':' + (entry.skill_id || 'core'));
      tools.append(skill);
    }
    if (canManage && (ability.id === 'github' || ability.id === 'gitlab')) {
      tools.append(buildAuthorizedAccess({ provider: ability.id, agentId, request }));
    }
    if (ability.id === "git_control" && canManage) tools.append(buildSourceControlControls({ data: sourceSites, request, scope, enabled: levelId === "operator", status, rerender }));
    const administrator = buildAdministratorControls({ ability, data, repository, request, scope,
      levelId, status,
      // A settings save re-renders the page; keep this ability open, like the tool rows do.
      rerender: options => { expandedAbility = ability.id; return rerender(options); } });
    // Web Search's provider settings stay below its tools; other abilities lead with theirs.
    if (administrator && ability.id !== 'web_search') {
      for (const setting of administrator.querySelectorAll(':scope > .list-row')) tools.append(setting);
    }
    // Every user sees their own saved sign-ins, whoever manages the agent.
    if (ability.id === 'browser_control') tools.append(buildBrowserSites({ request }));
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
        // Choosing the <tool>.tool.json default clears this level's override.
        if (mode === effectiveTool.default) delete policy.tool_permissions[tool.name];
        else policy.tool_permissions[tool.name] = mode;
        try {
          // Update this page's copy from the response instead of re-reading the whole
          // page: the toggle already shows the choice, and the next save needs the new revision.
          if (level) {
            const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
              { expected_revision: data.capability_levels.revision, level: policy });
            data.capability_levels = saved.capability_levels;
          } else {
            const saved = await request(scope + '/ability-permissions', 'PUT', {
              expected_revision: data.permissions.revision,
              ability_permissions: policy.ability_permissions || {},
              tool_permissions: policy.tool_permissions,
            });
            data.permissions = { ...data.permissions, ...saved };
          }
          status.textContent = 'Tool permission changed. Press Save to keep it.';
          refreshComposition();
        } catch (error) {
          status.textContent = error.status === 409 ? 'Settings changed. Reload before saving: ' + error.message : error.message;
          throw error;
        }
      };
      const toolRow = _buildToolRow({
        ...tool,
        description: tool.description || '',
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
        onExecutionChange: async (_, settings) => {
          try {
            const saved = await request(scope + '/abilities/' + encodeURIComponent(ability.id) +
              '/tools/' + encodeURIComponent(tool.name) + '/execution', 'PUT',
              { expected_revision: data.revision, settings });
            data.revision = saved.revision;
            status.textContent = 'Tool execution settings changed. Press Save to keep them.';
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
              { expected_revision: data.revision, included });
            data.revision = saved.revision;
            status.textContent = 'Duplicate-result setting changed. Press Save to keep it.';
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
      if (tool.supported === false) toolRow.querySelector('.ac-tool-name').style.color = 'var(--danger)';
      toolRow.title = [tool.supported ? '' : 'Unavailable in v3', effectiveLabel(effectiveTool)].filter(Boolean).join(' · ');
      attachTokenFigure(toolRow, 'tool:' + ability.id + ':' + tool.name);
      makeRowExpandable(toolRow, { icon: WRENCH_ICON, load: () => toolDetails(ability, tool.name) });
      tools.append(toolRow);
    }
    config.body.append(tools);
    if (administrator) config.body.append(administrator);
    // An entry with no working code says so plainly instead of the port note.
    if (notYetAvailable(ability)) {
      // One still on can be switched off, but not back on until it is available: say so before the click.
      config.body.append(node('p', 'v3-ability-note', ability.visibility === 'off'
        ? `Not available yet: ${brand.name} cannot use this yet, so it cannot be switched on.`
        : `Not available yet: ${brand.name} cannot use this yet. It is on now; switched off, it cannot be switched on again until it is available.`));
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
  if (prompts) categories.push({
    id: 'prompts', title: 'Prompts',
    hint: slots.length + (slots.length === 1 ? ' prompt slot' : ' prompt slots') + ' configured for this agent',
    lucide: 'file-text',
    figure: tokenFigure('prompts'),
  });
  page.append(hero.element, columns.element);
  contextCard.body.append(overview);
  registerCard.body.append(search.element);
  // Saved settings that name a renamed or removed tool, ability or skill no longer apply.
  const stale = canManage ? buildStaleSettings({ data, abilities: data.abilities || [], request, scope, rerender, status }) : null;
  if (stale) registerCard.body.append(stale);
  const register = createSubpageList(registerCard.body, {label: 'Ability groups', categories,
    onCategory: id => scopeChart(id?.startsWith('g-') ? id.slice(2) : null, null)});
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
    const openFromSearch = (ability) => (event) => {
      if (!search.value()) return;
      if (event.target?.closest?.('button, a, input, select, .list-control')) return;
      search.clear();
      openAbility(ability, true);
    };
    const addSearchRow = (ability, {title, desc, text, kind, toolName}) => {
      const row = node('div', 'list-row ac-config-row ab-search-result' + (kind === 'tool' ? ' ac-tool-row' : ' ability-skill-row'));
      row.dataset.searchItem = '';
      const label = node('span', 'list-text');
      label.append(node('span', 'list-title' + (kind === 'tool' ? ' ac-tool-name' : ''), title),
        node('span', 'list-hint' + (kind === 'tool' ? ' ac-tool-description' : ''), desc || ''));
      row.append(label);
      row.tabIndex = 0;
      const base = [ability.name, title, desc, text || ''].filter(Boolean).join(' ');
      row.dataset.search = base;
      row.addEventListener('click', openFromSearch(ability));
      row.addEventListener('keydown', (event) => { if (event.key === 'Enter') { search.clear(); openAbility(ability, true); } });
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
      for (const skill of (ability.skills || [])) {
        const row = addSearchRow(ability, {title: skill.title || skill.skill_id, desc: skill.when_to_use || '', kind: 'skill', text: skill.skill_id || ''});
        const skillId = skill.skill_id || 'core';
        request(scope + '/abilities/' + encodeURIComponent(ability.id) + '/skills/' + encodeURIComponent(skillId) + '/content')
          .then(result => {
            const content = result?.content || '';
            if (content) row.dataset.search = [row.dataset.search, content].filter(Boolean).join(' ');
          }).catch(() => {});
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
    const openAbility = (ability, claim = true) => {
      if (current) register.pop();
      const pageHost = bodyFor(ability);
      const entry = {element: pageHost, abilityId: ability.id};
      // A restored page claims nothing, so a reload never adds a history entry.
      const pushed = register.push({title: ability.name, body: pageHost, claim, anyWidth: true, onPop: () => {
        if (current === entry) { current = null; scopeChart(groupId, null); }
        if (expandedAbility === ability.id) expandedAbility = null;
        // Keep the built page so it can be opened again.
        if (!pageHost.isConnected) parked.append(pageHost);
        holder.querySelector('.spl-row[data-register-link="' + ability.id + '"]')?.focus({preventScroll: true});
      }});
      if (pushed) { current = entry; scopeChart(groupId, ability.id); }
    };
    for (const ability of group.items) {
      const projected = projection(ability);
      // Port status is independent of visibility, credentials and caller permissions.
      const incomplete = ['pending', 'placeholder', 'partial'].includes(ability.readiness) ||
        ability.installed === false || (ability.tools || []).some(tool => tool.supported === false);
      const roleBlocked = ability.role_blocked === true || projected.role_blocked === true;
      const tierBlocked = projected.effective?.reason === 'tier_denied';
      // Listed in the catalog with no working code yet (for example a service that cannot be signed in to).
      const notYet = notYetAvailable(ability);
      // One line under the name: why the ability is blocked, else what it does.
      const hint = notYet ? 'Not available yet' + (ability.description ? ': ' + ability.description : '')
        : tierBlocked ? 'Unavailable on the agent owner’s tier'
        : roleBlocked ? 'Not available to this level' : (ability.description || '');
      const status = ['Declared: ' + !!ability.declared, 'Installed: ' + !!ability.installed,
        'Configured: ' + !!ability.configured, readinessLabel(ability), effectiveLabel(projected)]
        .filter(Boolean).join(' · ');
      const toggleWrap = node('label', 'conn-toggle-wrap list-switch');
      // The switch stays inside the page: the register must not adopt it as the page toggle.
      toggleWrap.dataset.inlineSwitch = '';
      const toggle = node('input', 'conn-toggle');
      toggle.type = 'checkbox';
      // Base holds the loaders and core tools, so it is always on.
      // An entry with nothing to run cannot be switched on; one already on can still be switched off.
      toggle.disabled = !canManage || ability.id === 'base' || roleBlocked || (notYet && ability.visibility === 'off');
      toggle.checked = ability.visibility !== 'off';
      toggle.setAttribute('aria-label', ability.name + ' on or off');
      // An ability is only a group: On lets its tools and skills follow their own settings.
      // The switch moves only after the save is re-read.
      toggle.addEventListener('click', event => {
        event.preventDefault();
        event.stopPropagation();
        save(ability, 'ability', ability.visibility !== 'off' ? 'off' : 'loaded', toggleWrap).catch(() => {});
      });
      toggleWrap.append(toggle, node('span', 'conn-toggle-track'));
      items.push({id: ability.id, title: ability.name, hint, icon: ability.icon || 'box', svg: ability.icon_svg || '',
        trailing: toggleWrap, figure: tokenFigure('ability:' + ability.id),
        onSelect: () => openAbility(ability)});
      // The ability row matches its own name/description; its tool and skill rows match themselves.
      rowInfo.set(ability.id, {name: ability.name, incomplete, status,
        search: [ability.name, ability.description, ability.skill_summary].filter(Boolean).join(' ')});
      abilityPages.set(ability.id, {groupId, open: claim => openAbility(ability, claim)});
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
      if (info.incomplete) button.querySelector('.spl-title').style.color = 'var(--danger)';
      button.title = [info.name, info.status].filter(Boolean).join(' · ');
    }
    // Hidden index rows give page search actual config rows (tool/skill) to show as results.
    holder.append(searchIndex, parked);
  }
  let promptsSection = null;
  if (prompts) {
    promptsSection = createSubpage(register.stage, {id: 'prompts', title: 'Prompts'});
    // The subpage replaces the group's head, whose click was the only other loader.
    prompts.classList.add('v3-register-prompts');
    prompts._setExpanded(true);
    prompts.querySelector('.ac-group-head')?.remove();
  }
  columns.main.append(status);
  const style = node('style');
  style.textContent = '.v3-abilities-page .spl-shell{margin-top:2px}'
    // Every level shares the group list's inset: the register's page body adds 2px
    // of its own, which would step the ability list and the config page inward.
    + '.v3-abilities-page .spl-detail-body{padding-left:0;padding-right:0}'
    + '.v3-abilities-page .v3-register-prompts{border:0;background:transparent}'
    + '.v3-abilities-page .v3-register-prompts>.ac-group-body{padding:0}'
    // The ability page sits at the register's side inset, so its rows line up with
    // the rows it opened from instead of being indented into the card.
    + '.v3-abilities-page .ab-page{padding:0;margin:0}';
  page.append(style);
  // The hero's chips: abilities on, the level being edited, and read-only access.
  const levelName = levelId === 'operator' ? '' : (data.capability_levels?.levels?.[levelId]?.name || levelId);
  paintHeroStats = () => hero.setStats([{ text: abilities.filter(ability => ability.visibility !== 'off').length + ' of ' + count(abilities.length, 'ability', 'abilities') + ' on', tone: 'accent' },
    count(groups.size, 'group'),
    slots.length ? count(slots.length, 'prompt slot') : null,
    levelName ? { text: 'Editing level: ' + levelName, tone: 'warning' } : null,
    canManage ? null : { text: 'Read only', title: 'Only this agent’s managers can change its abilities.' }]);
  paintHeroStats();
  closeFloatingMenu();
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
          const saveError = error.status === 409
            ? 'Some settings changed elsewhere. The changes listed here are not saved yet: check them, then press Save again.' : error.message;
          // Part of the draft may be saved: the page is read again and lists only the rest.
          // The status line repeats a refusal that leaves nothing to send again.
          const lost = error.status === undefined || error.status === 409;
          try { await rerender({ administratorNotice: lost ? '' : saveError, saveError }); }
          catch {
            showChanges();
            if (!draft.changes().length) status.textContent = 'Everything was sent, but the page could not be read again. Reload abilities.';
            throw Error(saveError);
          }
        }
      },
    });
    const heldText = 'Someone else changed some of these settings meanwhile, so your change to them is not sent. Make it again to use yours, or undo it.';
    const showChanges = result => pill.set({ result: [result, draft.changes().some(change => change.held) && heldText].filter(Boolean).join(' '), changes: draft.changes().map(({ label, undo }) => ({ label, undo: async () => { undo(); await rerender({ administratorNotice: '' }); } })) });
    draft.onChange(() => showChanges());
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
  register.present();
  if (promptsSection) {
    promptsSection.body.append(prompts);
  }
  // A group row is the group; its ability rows and prompts are what a search shows as results.
  for (const row of page.querySelectorAll('.spl-row[data-register-for]')) {
    row.dataset.searchGroup = row.dataset.registerFor;
    row.dataset.search = row.querySelector('.spl-title')?.textContent || '';
  }
  // The matching rows replace the group list while a query is present.
  search.setList(register.shell);
  paintTokenFigures(page);
  const restored = abilityPages.get(expandedAbility);
  // Reopening after a rerender is not a user action, so it adds no back press.
  if (restored) { register.open('g-' + restored.groupId); restored.open(false); }
  // LIVE-CONTEXT-CHART: poll the cheap revision stamp every two seconds while the
  // tab is visible and the chart is on screen, and re-read the estimate only when
  // the stamp moved. Hidden tabs and unmounted pages poll nothing; returning to the
  // tab re-reads at once; the chart itself refuses to repaint under a pointer.
  host._abilityPoll = setInterval(() => {
    if (host._abilityGeneration !== generation || !overview.isConnected ||
        document.visibilityState !== 'visible' || !overview.getClientRects().length) return;
    checkComposition();
  }, 2000);
  host._abilityVisibilityHandler = () => {
    if (host._abilityGeneration !== generation || !overview.isConnected) {
      document.removeEventListener('visibilitychange', host._abilityVisibilityHandler);
      return;
    }
    if (document.visibilityState === 'visible' && overview.getClientRects().length) {
      checkComposition(true);
    }
  };
  document.addEventListener('visibilitychange', host._abilityVisibilityHandler);
}
