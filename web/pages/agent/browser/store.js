// The cookies and website data of each person's browser with each agent, kept on this device only
// (docs/browser-page.md). They are encrypted with a key the browser never lets a script read out.

import { mayKeep } from './visitor.js';

const MAX_BYTES = 20e6;
const wait = (request) => new Promise((done, fail) => {
  request.onsuccess = () => done(request.result);
  request.onerror = () => fail(request.error);
});

/** What is kept where the device keeps nothing: only until this page closes. */
const meanwhile = new Map();
let opening = null;
/** { table(name, mode), key }; rejects where the device keeps nothing, such as a private window. */
function open() {
  opening ??= (async () => {
    const request = indexedDB.open('agent-browser', 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore('keys');
      request.result.createObjectStore('browsers');
    };
    const db = await wait(request);
    const table = (name, mode = 'readonly') => db.transaction(name, mode).objectStore(name);
    let key = await wait(table('keys').get('main'));
    if (!key) {
      const fresh = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
      // Two tabs may get here together: the first key wins.
      try { await wait(table('keys', 'readwrite').add(fresh, 'main')); key = fresh; }
      catch { key = await wait(table('keys').get('main')); }
    }
    return { table, key };
  })();
  opening.catch(() => { opening = null; });
  return opening;
}

/** Whether this device keeps anything at all. */
export const keeps = () => open().then(() => true, () => false);

const label = (id) => new TextEncoder().encode(id);

/** What was kept for `id`; undefined when nothing was, or it cannot be read. */
export async function readKept(id) {
  if (!await keeps()) return meanwhile.get(id);
  try {
    const { table, key } = await open();
    const kept = await wait(table('browsers').get(id));
    if (!kept) return undefined;
    const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: kept.iv, additionalData: label(id) }, key, kept.data);
    return JSON.parse(new TextDecoder().decode(plain));
  } catch { return undefined; }
}

/** Keeps `state` for `id`; a device that keeps nothing starts afresh next time. */
export async function keep(id, state) {
  if (!mayKeep(id)) return;
  if (!await keeps()) { meanwhile.set(id, state); return; }
  try {
    const { table, key } = await open();
    const plain = new TextEncoder().encode(JSON.stringify(state));
    if (plain.length > MAX_BYTES) return;
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: label(id) }, key, plain);
    if (!mayKeep(id)) return; // the visitor left meanwhile
    await wait(table('browsers', 'readwrite').put({ iv, data, at: Date.now() }, id));
  } catch { /* nothing is kept on this device */ }
}

/** Forgets everything whose id starts with `start`, that was kept before `before` and that `also` agrees to. */
export async function forgetAll(start, before = Infinity, also = () => true) {
  if (before === Infinity) for (const id of meanwhile.keys()) if (id.startsWith(start) && also(id)) meanwhile.delete(id);
  try {
    const { table } = await open();
    for (const id of await wait(table('browsers').getAllKeys())) {
      if (!id.startsWith(start) || !also(id)) continue;
      const { at = 0 } = await wait(table('browsers').get(id)) ?? {};
      if (at < before) await wait(table('browsers', 'readwrite').delete(id));
    }
  } catch { /* nothing was kept */ }
}

/** Forgets what was kept for `id`. */
export async function forget(id) {
  meanwhile.delete(id);
  try { const { table } = await open(); await wait(table('browsers', 'readwrite').delete(id)); } catch { /* nothing was kept */ }
}
