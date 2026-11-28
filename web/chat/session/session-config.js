// Background settings of the chat session (idle pause, zoom, browser link), from
// config/web/chat/chat-session.json for the mount's profile. A missing file leaves each feature
// to its own defaults.
const CONFIG = '/config/web/chat/chat-session.json';
let loaded;

function merge(base, override) {
  if (override === null || override === undefined) return base;
  if (typeof override !== 'object' || Array.isArray(override)) return override;
  const merged = { ...(base || {}) };
  for (const [key, value] of Object.entries(override)) merged[key] = merge(base?.[key], value);
  return merged;
}

export async function loadSessionConfig(profile) {
  loaded ??= fetch(CONFIG, { headers: { accept: 'application/json' } }).then((response) => (response.ok ? response.json() : {})).catch(() => ({}));
  const config = await loaded;
  return merge(config.common || {}, config[profile] || {});
}
