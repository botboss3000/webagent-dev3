// Window controls: grip (move), minimize, close and dock as chat header controls, so an agent's
// header can carry the corner window's buttons instead of the bar above the chat. Each sends a
// bubbling `chat:window` event; the window (chat/widget/window.js) acts on it, and the embed
// forwards it to the website's window. Outside a corner window they are hidden (header.css).

import { icon } from '../../../components/icon/icon.js';

const GRIP = '<svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true" fill="currentColor">'
  + [5, 9, 13].map((y) => `<circle cx="6.5" cy="${y}" r="1.4"/><circle cx="11.5" cy="${y}" r="1.4"/>`).join('') + '</svg>';

const ACTIONS = {
  grip: { label: 'Move chat window', glyph: () => GRIP },
  minimize: { label: 'Minimize chat', glyph: () => icon('minus', 18) },
  close: { label: 'Close chat', glyph: () => icon('close', 18) },
  dock: { label: 'Dock chat', glyph: () => icon('expand', 18) },
};

const send = (element, detail) => element.dispatchEvent(new CustomEvent('chat:window', { bubbles: true, detail }));

/** Creates the button for one window action: grip, minimize, close or dock. */
export function createWindowControl(action) {
  const spec = ACTIONS[action];
  const button = document.createElement('button');
  button.type = 'button';
  button.className = `chat-head-btn chat-window-btn chat-window-${action}`;
  button.title = spec.label;
  button.setAttribute('aria-label', spec.label);
  button.innerHTML = spec.glyph();
  if (action !== 'grip') {
    button.addEventListener('click', () => send(button, { action }));
    return button;
  }
  // The grip drags by screen position: inside the embed's iframe the client position moves with
  // the window, the screen position does not. Arrow keys move it 10 px.
  button.style.touchAction = 'none';
  button.style.cursor = 'move';
  button.addEventListener('pointerdown', (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    button.setPointerCapture(event.pointerId);
    const x = event.screenX, y = event.screenY;
    send(button, { action: 'move', phase: 'start' });
    const move = (ev) => send(button, { action: 'move', phase: 'move', dx: ev.screenX - x, dy: ev.screenY - y });
    const end = () => {
      button.removeEventListener('pointermove', move);
      button.removeEventListener('pointerup', end);
      button.removeEventListener('pointercancel', end);
      send(button, { action: 'move', phase: 'end' });
    };
    button.addEventListener('pointermove', move);
    button.addEventListener('pointerup', end);
    button.addEventListener('pointercancel', end);
  });
  button.addEventListener('keydown', (event) => {
    const keys = { ArrowLeft: [-10, 0], ArrowRight: [10, 0], ArrowUp: [0, -10], ArrowDown: [0, 10] };
    if (!keys[event.key]) return;
    event.preventDefault();
    const [dx, dy] = keys[event.key];
    send(button, { action: 'move', phase: 'start' });
    send(button, { action: 'move', phase: 'move', dx, dy });
    send(button, { action: 'move', phase: 'end' });
  });
  return button;
}

/** The window rows a header's session menu shows first inside a corner window (null elsewhere):
 * move, minimize, close, and dock in the app's own corner chat (a website's embed cannot dock); a
 * side panel stays at its edge, so it has only close, and a chat inside a box of the page has none.
 * Each row is [key, title, lucide icon, action], the session menu's own row shape. */
export function windowMenuRows(element) {
  const appWindow = element.closest('.wa-chat-window');
  if (!appWindow && document.documentElement.dataset.chatWindow !== 'yes') return null;
  if (!appWindow && 'embedInline' in document.documentElement.dataset) return null;
  const act = (action) => () => send(element, { action });
  const inPanel = appWindow ? appWindow.dataset.panel : document.documentElement.dataset.embedPanel;
  if (inPanel) return [['window-close', 'Close', 'x', act('close')]];
  return [
    ['window-move', 'Move window', 'move', () => moveWindow(element)],
    ['window-minimize', 'Minimize', 'minus', act('minimize')],
    ['window-close', 'Close', 'x', act('close')],
    ...(appWindow ? [['window-dock', 'Dock chat', 'panel-right', act('dock')]] : []),
  ];
}

/** Move mode from the menu: the window (chat/widget/window.js) runs it on its own page, where the
 * pointer is never measured from inside a moving frame. */
function moveWindow(element) {
  send(element, { action: 'move-mode' });
}
