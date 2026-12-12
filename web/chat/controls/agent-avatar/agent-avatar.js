// Agent avatar: the header control that shows the chat's agent mark (chat-header.json
// controls.agent-avatar: corners circle, rounded or square; size_px 16-48). Not a button: the
// header leaves it unpainted. The chat fills it through `showAgent(agent)`.

import { agentAvatarElement } from '../../../components/agent-avatar/agent-avatar.js';

const RADIUS = { circle: '50%', rounded: '28%', square: '0' };

export function create(settings = {}) {
  const size = Math.min(48, Math.max(16, Number(settings.size_px) || 28));
  const element = document.createElement('span');
  element.className = 'chat-agent-avatar';
  element.showAgent = (agent) => {
    const mark = agentAvatarElement(agent, size);
    mark.style.borderRadius = RADIUS[settings.corners] || RADIUS.circle;
    element.replaceChildren(mark);
  };
  element.showAgent(null);
  return element;
}
