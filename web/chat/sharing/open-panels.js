// Where the header's Share, Request help and People buttons open their panels. `trigger` is the pressed button.
// A press on it while its panel is open closes it. One panel is open at a time.

import { openPanel } from './panel-frame.js';

let shown = null;

async function toggle(trigger, load) {
  const surface = trigger.closest('[data-chat-mount]');
  const people = surface?.chatPeople;
  if (!people?.data) return;
  const was = shown;
  was?.close();
  if (was?.trigger === trigger) return;
  const mine = shown = { trigger, close() { shown = null; } };
  const { title, fill } = await load();
  // Pressed again, or another chat opened, while the panel's code loaded.
  if (shown !== mine || surface.chatPeople !== people || !people.data) { if (shown === mine) shown = null; return; }
  const panel = openPanel({ surface, trigger, title, onClose: () => { if (shown === mine) shown = null; },
    fill: (body, close) => fill({ body, close, people, surface, client: surface.chatClient, request: surface.chatRequest }) });
  mine.close = panel.close;
}

/** Opens, or closes, the panel that makes and lists the chat's links. */
export function openSharePanel(trigger) {
  void toggle(trigger, () => import('./share-panel.js')).catch((error) => console.warn('chat:', error.message));
}

/** Opens, or closes, the panel that asks staff for help and shows how the request stands. */
export function openHelpPanel(trigger) {
  void toggle(trigger, () => import('./help-panel.js')).catch((error) => console.warn('chat:', error.message));
}

/** Opens, or closes, the panel with the people in the chat. */
export function openPeoplePanel(trigger) {
  void toggle(trigger, () => import('./people-panel.js')).catch((error) => console.warn('chat:', error.message));
}
