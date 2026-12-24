// Whether the person holds a chat control (chat-shell.json `held`, docs/web-chat-config.md, Controls
// per member level), for places that no list lays out. Without an answer nothing is hidden here:
// the server refuses what the level does not have.
export function holds(element, key) {
  const held = element?.closest?.('[data-chat-mount]')?.chatHeld;
  return !held || held.has(key);
}
