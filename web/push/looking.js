'use strict';
// Whether the person is looking at a chat right now, for push notifications
// (docs/push-notifications-implementation.md, "Looking, and when to wait"): the page is visible and focused,
// the chat is on screen, and there was a touch, key, wheel or mouse movement within the last
// three minutes. The chat's refresh sends it as `looking=<device id, or 1>`, so a notification
// waits or stays quiet for what the person already sees. It keeps its own small listener: the
// idle pause (web/chat/core/idle-pause.js) does not count mouse movement.

const RECENT_MS = 3 * 60 * 1000;
let lastInput = 0;
let listening = false;

function listen() {
  if (listening) return;
  listening = true;
  const touched = () => { lastInput = Date.now(); };
  for (const type of ['pointerdown', 'touchstart', 'keydown', 'wheel', 'mousemove']) {
    window.addEventListener(type, touched, { passive: true, capture: true });
  }
}

/** The device id this browser remembers for `me` (web/push/device.js keeps it), or ''. */
function deviceOf(me) {
  try {
    const entry = JSON.parse(localStorage.getItem('webagent.push.' + String(me?.user_id || '')) || 'null');
    return entry && typeof entry.device === 'string' && !entry.stopped ? entry.device : '';
  } catch {
    return '';
  }
}

/** Whether `element` takes up room on the screen. */
function onScreen(element) {
  if (!element?.isConnected) return false;
  const box = element.getBoundingClientRect();
  return box.width > 0 && box.height > 0 && box.bottom > 0 && box.right > 0
    && box.top < window.innerHeight && box.left < window.innerWidth;
}

/** `looking` for the chat shown in `surface`: this device's id (or '1' where notifications are
 *  not on), or '' when the person is not looking. `now` is for tests. */
export function looking(surface, me, now = Date.now()) {
  listen();
  if (document.visibilityState !== 'visible' || !document.hasFocus()) return '';
  if (!onScreen(surface) || now - lastInput > RECENT_MS) return '';
  return deviceOf(me) || '1';
}

/** For tests: an input happened at `at`. */
export function touchedAt(at) {
  listen();
  lastInput = at;
}
