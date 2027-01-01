import { agentPagePath } from '../../shell/agent-address.js';

/** The Automations page notice when the chosen agent has Automation switched off. */
export function automationOff(id, canManage, abilities) {
  if (!canManage) return null;
  const row = (abilities || []).find(ability => ability.id === 'automation');
  if (!row || row.visibility !== 'off') return null;
  return {
    text: 'Automation is switched off for this agent.',
    link: 'Switch it on in the agent\u2019s Abilities page',
    href: agentPagePath(id, 'abilities'),
  };
}

/**
 * Keep `notice` in step with the agent chosen: show where to switch Automation on for its
 * manager, and hide it otherwise. A reply for an earlier choice never replaces a newer one.
 */
export function watchOffNotice(notice, fetchAbilities) {
  let token = 0;
  return async (id, canManage) => {
    const mine = ++token;
    notice.hidden = true;
    notice.replaceChildren();
    if (!canManage) return;
    let abilities;
    try {
      abilities = await fetchAbilities(id);
    } catch {
      return;
    }
    if (mine !== token) return;
    const found = automationOff(id, canManage, abilities);
    if (!found) return;
    const link = document.createElement('a');
    link.textContent = found.link;
    link.href = found.href;
    notice.append(found.text + ' ', link);
    notice.hidden = false;
  };
}
