// The Chat designer page: the agent's chat look on a sample chat (designer.js), with its welcome
// (welcome.js) under it. Only the agent's managers edit it; the catalog shows the page to them only.
import {lookHero} from '../../shared/settings-look/settings-look.js';
import {renderChatDesigner} from './designer.js';

export async function renderDesignerPage(host, request, {agentId}) {
  const page = document.createElement('div');
  const body = document.createElement('div');
  page.append(lookHero(page, 'Chat designer'), body);
  host.replaceChildren(page);
  let agent;
  try {
    agent = await request('/models/agents/' + encodeURIComponent(agentId) + '/identity');
  } catch (error) {
    body.append(Object.assign(document.createElement('p'), {className: 'card-note', textContent: 'Chat designer unavailable: ' + error.message}));
    body.firstChild.setAttribute('role', 'alert');
    return;
  }
  if (!page.isConnected) return;
  // Whether the app has a Designer agent for the message box by the click; no answer means no box.
  const designer = agent.can_manage ? request('/designer').catch(() => null) : null;
  renderChatDesigner(body, request, {agentId, canManage: agent.can_manage, levels: agent.capability_levels, identity: () => agent, designer});
}
