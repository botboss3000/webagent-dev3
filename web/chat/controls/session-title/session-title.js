// Session title: the header control that names the open session. A press opens the session
// shelf (chat/session/shelf.js); the chat updates the label when a session attaches.

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-session-title';
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.title = 'Sessions';
  const label = document.createElement('span');
  label.className = 'chat-session-title-label';
  label.textContent = 'Main Chat';
  button.append(label);
  button.addEventListener('click', () => {
    button.dispatchEvent(new CustomEvent('chat:session-shelf', { bubbles: true }));
  });
  return button;
}
