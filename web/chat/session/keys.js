// Request keys: a retry of the same action reuses its key, so the server replays its receipt
// instead of doing the action twice. `forget` ends the key once the action is settled.
export function createKeys() {
  const ids = new Map();
  return {
    keyId(key) {
      if (!ids.has(key)) ids.set(key, crypto.randomUUID());
      return ids.get(key);
    },
    forgetKey: (key) => ids.delete(key),
  };
}
