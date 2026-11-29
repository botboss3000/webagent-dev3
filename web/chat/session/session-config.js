// Background settings of the chat session (idle pause, zoom, browser link), from
// config/web/chat/chat-session.json resolved for the mount's profile (components/chat-config).
// A missing file leaves each feature to its own defaults. No agent is named: the file owns no
// agent-overridable component, so every agent reads the app's values.
import { loadChatConfig } from '../../components/chat-config/chat-config.js';

export function loadSessionConfig(profile) {
  return loadChatConfig('chat-session.json', { profile });
}
