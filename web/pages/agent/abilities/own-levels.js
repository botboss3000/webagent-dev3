// Own-browser permissions: for each Browser Control tool, what it may do in the person's own browser,
// saved as own_<tool> on the selected capability level (or the agent's permission map when the agent
// has no levels). "Default" saves nothing: the level then gets the stricter of its server-browser
// permission and the own-browser ceiling (read Allow, input Ask, the rest Off). The server checks
// every value; signing in stays Off there until it exists in the own browser.
import { createSelect } from '../../../components/config-controls/config-controls.js';
import { buildConfigRow } from './ability-row-controls/ability-row-controls.js';
import { blockRow, GLOBE_ICON } from './rows.js';
import { TOOLS, modesFor, usesOwn, withOwnMode } from './own-levels-rules.js';
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};

export function buildOwnLevels({ data, levelId, canEdit, request, scope, status }) {
  const content = node('div', 'ab-help');
  content.append(node('p', 'ac-hint', "What each tool may do in the person's own browser, when this agent uses it (Browser setting Own or Both). Default keeps this level's server-browser permission, but never more than the limit shown."));
  const list = node('div', 'ab-rows');
  content.append(list);
  for (const [tool, label, ceiling] of TOOLS) {
    const key = 'own_' + tool;
    const policy = () => data.capability_levels?.levels?.[levelId] || data.permissions || {};
    const shown = () => policy().tool_permissions?.[key] || '';
    const pick = createSelect({ label: label + ' in the own browser', disabled: !canEdit, value: shown(),
      options: [['', 'Default (at most ' + ceiling + ')'], ...modesFor(tool)],
      onChange: async mode => {
        const level = data.capability_levels?.levels?.[levelId], from = policy().tool_permissions?.[key];
        const next = withOwnMode(policy(), tool, mode);
        pick.setDisabled(true);
        try {
          if (level) {
            const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
              { expected_revision: data.capability_levels.revision, level: next, shown: { path: ['tool_permissions', key], from, to: mode || undefined } });
            data.capability_levels = saved.capability_levels;
          } else {
            const saved = await request(scope + '/ability-permissions', 'PUT', {
              expected_revision: data.permissions.revision,
              ability_permissions: next.ability_permissions || {},
              tool_permissions: next.tool_permissions,
            });
            data.permissions = { ...data.permissions, ...saved };
          }
          status.textContent = '';
        } catch (error) {
          pick.setValue(shown());
          status.textContent = error.status === 409 ? 'Settings changed. Reload before saving: ' + error.message : error.message;
        } finally {
          pick.setDisabled(!canEdit);
        }
      } });
    pick.input.dataset.ownTool = tool;
    const row = buildConfigRow({ name: label, control: pick.element });
    row.querySelector('.list-control').dataset.draftKey = 'tool/' + key;
    list.append(row);
  }
  const row = blockRow({ icon: GLOBE_ICON, name: "In the person's own browser", desc: 'What each tool may do there', content });
  // Shown only while the setting is Own or Both, and follows a change to it without a reload.
  const follow = () => {
    row.hidden = !usesOwn(data.settings?.browser_control?.browser);
    if (row.hidden) row._closeRow();
  };
  follow();
  const onSaved = event => {
    // A re-rendered page drops this copy: stop following once it is gone.
    if (!row.isConnected) return document.removeEventListener('ability-settings-saved', onSaved);
    if (event.detail?.ability === 'browser_control') follow();
  };
  document.addEventListener('ability-settings-saved', onSaved);
  return row;
}
