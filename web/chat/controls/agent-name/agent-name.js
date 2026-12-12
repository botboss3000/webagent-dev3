// Agent name: the header control that names the chat's agent, with an optional subtitle line and
// status dot (chat-header.json controls.agent-name). Text, not a button: the header leaves it
// unpainted and the title settings style it (header.css). The chat fills it through
// `showAgent(agent)` once the agent's identity is known.

export function create(settings = {}) {
  const element = document.createElement('span');
  element.className = 'chat-agent-name';
  const name = document.createElement('span');
  name.className = 'chat-agent-name-text';
  element.append(name);
  const subtitle = typeof settings.subtitle === 'string' ? settings.subtitle.trim().slice(0, 80) : '';
  if (subtitle || settings.dot === true) {
    const line = document.createElement('span');
    line.className = 'chat-agent-name-sub';
    if (settings.dot === true) line.append(Object.assign(document.createElement('span'), { className: 'chat-agent-name-dot' }));
    if (subtitle) line.append(document.createTextNode(subtitle));
    element.append(line);
  }
  element.showAgent = (agent) => { name.textContent = agent?.name || ''; };
  return element;
}
