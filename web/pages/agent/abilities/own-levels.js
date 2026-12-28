// Own-browser permissions: for each Browser Control tool, what it may do in the person's own browser,
// saved as own_<tool> on the selected capability level (or the agent's permission map when the agent
// has no levels). "Default" saves nothing: the level then gets the stricter of its server-browser
// permission and the own-browser ceiling (read Allow, input Ask, the rest Off). The server checks
// every value; signing in stays Off there until it exists in the own browser.
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};

const TOOLS = [
  ['browser_read', 'Read pages', 'Allow'],
  ['browser_input', 'Click and type', 'Ask'],
  ['browser_sign_in', 'Sign in', 'Off'],
  ['browser_test', 'Developer tests', 'Off'],
  ['browser_record', 'Recording', 'Off'],
];
const MODES = [['allow', 'Allow'], ['require_approval', 'Ask first'], ['off', 'Off']];

/** Whether the Browser setting lets the agent use the person's own browser. */
export function usesOwn(setting) {
  return setting === 'own' || setting === 'both';
}

/** The modes a row offers: sign-in is Off only until the own browser can sign in. */
export function modesFor(tool) {
  return tool === 'browser_sign_in' ? MODES.filter(([mode]) => mode === 'off') : MODES;
}

/** The policy with own_<tool> set to `mode`, or removed for the default. */
export function withOwnMode(policy, tool, mode) {
  const next = structuredClone(policy || {});
  next.tool_permissions ||= {};
  if (mode) next.tool_permissions['own_' + tool] = mode;
  else delete next.tool_permissions['own_' + tool];
  return next;
}

export function buildOwnLevels({ data, levelId, canEdit, request, scope, status }) {
  const content = node('div');
  content.append(node('p', 'ac-hint', "What each tool may do in the person's own browser, when this agent uses it (Browser setting Own or Both). Default keeps this level's server-browser permission, but never more than the limit shown."));
  for (const [tool, label, ceiling] of TOOLS) {
    const row = node('div', 'ac-gate-param');
    const slot = node('div', 'ac-gate-param-control');
    const select = document.createElement('select');
    select.className = 'input';
    select.setAttribute('aria-label', label + ' in the own browser');
    select.dataset.ownTool = tool;
    select.append(new Option('Default (at most ' + ceiling + ')', ''));
    for (const [mode, name] of modesFor(tool)) select.append(new Option(name, mode));
    const policy = () => data.capability_levels?.levels?.[levelId] || data.permissions || {};
    select.value = policy().tool_permissions?.['own_' + tool] || '';
    select.disabled = !canEdit;
    select.onchange = async () => {
      const level = data.capability_levels?.levels?.[levelId];
      const next = withOwnMode(policy(), tool, select.value);
      select.disabled = true;
      try {
        if (level) {
          const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
            { expected_revision: data.capability_levels.revision, level: next });
          data.capability_levels = saved.capability_levels;
        } else {
          const saved = await request(scope + '/ability-permissions', 'PUT', {
            expected_revision: data.permissions.revision,
            ability_permissions: next.ability_permissions || {},
            tool_permissions: next.tool_permissions,
          });
          data.permissions = { ...data.permissions, ...saved };
        }
        status.textContent = 'Own-browser permission changed. Press Save to keep it.';
      } catch (error) {
        select.value = policy().tool_permissions?.['own_' + tool] || '';
        status.textContent = error.status === 409 ? 'Settings changed. Reload before saving: ' + error.message : error.message;
      } finally {
        select.disabled = !canEdit;
      }
    };
    slot.append(select);
    row.append(node('div', 'ac-gate-param-name', label), slot);
    content.append(row);
  }
  const stacked = node('div', 'ac-gate-param'), slot = node('div', 'ac-gate-param-control');
  slot.append(content);
  stacked.append(node('div', 'ac-gate-param-name', "In the person's own browser"), slot);
  // Shown only while the setting is Own or Both, and follows a change to it without a reload.
  // style.display, not hidden: the row's class sets its own display, which would override hidden.
  const follow = () => { stacked.style.display = usesOwn(data.settings?.browser_control?.browser) ? '' : 'none'; };
  follow();
  const onSaved = event => {
    // A re-rendered page drops this copy: stop following once it is gone.
    if (!stacked.isConnected) return document.removeEventListener('ability-settings-saved', onSaved);
    if (event.detail?.ability === 'browser_control') follow();
  };
  document.addEventListener('ability-settings-saved', onSaved);
  return stacked;
}
