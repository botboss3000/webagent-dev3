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
 * move, minimize, close, and dock in the app's own corner chat (a website's embed cannot dock).
 * Each row is [key, title, lucide icon, action], the session menu's own row shape. */
export function windowMenuRows(element) {
  const appWindow = element.closest('.wa-chat-window');
  if (!appWindow && document.documentElement.dataset.chatWindow !== 'yes') return null;
  const act = (action) => () => send(element, { action });
  return [
    ['window-move', 'Move window', 'move', () => moveWindow(element)],
    ['window-minimize', 'Minimize', 'minus', act('minimize')],
    ['window-close', 'Close', 'x', act('close')],
    ...(appWindow ? [['window-dock', 'Dock chat', 'panel-right', act('dock')]] : []),
  ];
}

/** Move mode from the menu: the window follows the pointer (by screen position, so it works from
 * inside the embed's iframe) or the arrow keys until a click, Enter or Escape places it. */
function moveWindow(element) {
  let origin = null;
  send(element, { action: 'move', phase: 'start' });
  let dx = 0, dy = 0;
  const move = (event) => {
    origin ??= { x: event.screenX, y: event.screenY };
    dx = event.screenX - origin.x;
    dy = event.screenY - origin.y;
    send(element, { action: 'move', phase: 'move', dx, dy });
  };
  const keys = { ArrowLeft: [-10, 0], ArrowRight: [10, 0], ArrowUp: [0, -10], ArrowDown: [0, 10] };
  const key = (event) => {
    if (keys[event.key]) {
      event.preventDefault();
      dx += keys[event.key][0];
      dy += keys[event.key][1];
      send(element, { action: 'move', phase: 'move', dx, dy });
    } else if (event.key === 'Enter' || event.key === 'Escape') {
      event.preventDefault();
      end();
    }
  };
  // The click that places the window does nothing else.
  const place = (event) => { event.preventDefault(); event.stopPropagation(); end(); };
  const end = () => {
    document.removeEventListener('pointermove', move, true);
    document.removeEventListener('keydown', key, true);
    document.removeEventListener('click', place, true);
    document.documentElement.style.cursor = '';
    send(element, { action: 'move', phase: 'end' });
  };
  document.documentElement.style.cursor = 'move';
  // Added after the menu row's own click has finished.
  setTimeout(() => {
    document.addEventListener('pointermove', move, true);
    document.addEventListener('keydown', key, true);
    document.addEventListener('click', place, true);
  }, 0);
}
