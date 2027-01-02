// Agent details: the header control with the agent's avatar, name and description in one
// (chat-header.json controls.agent-details). `avatar`, `name` and `description` switch each part;
// `subtitle` stands in place of the agent's own description; `dot` adds a status dot; corners,
// size_px and surface are the avatar's, as in agent-avatar. Text and a picture, not a button: the
// header leaves it unpainted and paints `surface` on the avatar alone (header.js), and the title
// settings style the name (header.css). The chat fills it through `showAgent(agent)`.

import { create as createAvatar } from '../agent-avatar/agent-avatar.js';

const node = (className) => Object.assign(document.createElement('span'), { className });
/** One line of a description: its first line with words. */
const firstLine = (text) => (String(text || '').split('\n').find((line) => line.trim()) || '').trim().slice(0, 160);

export function create(settings = {}) {
  const shows = (part) => settings[part] !== false;
  const element = node('chat-agent-details');
  const avatar = shows('avatar') ? createAvatar(settings) : null;
  const text = node('chat-agent-name');
  const name = node('chat-agent-name-text');
  const line = node('chat-agent-name-sub');
  const words = document.createTextNode('');
  const own = typeof settings.subtitle === 'string' ? firstLine(settings.subtitle) : '';
  if (settings.dot === true) line.append(node('chat-agent-name-dot'));
  line.append(words);
  if (shows('name')) text.append(name);
  text.append(line);
  if (avatar) element.append(avatar);
  element.append(text);
  element.showAgent = (agent) => {
    avatar?.showAgent(agent);
    name.textContent = agent?.name || '';
    words.textContent = shows('description') ? own || firstLine(agent?.description) : '';
    line.hidden = !words.textContent && settings.dot !== true;
    text.hidden = line.hidden && !shows('name');
    // With every part off it takes no space.
    element.hidden = !avatar && text.hidden;
  };
  element.showAgent(null);
  return element;
}
