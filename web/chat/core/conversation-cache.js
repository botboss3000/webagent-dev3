// Keeps recently opened conversations in this browser's IndexedDB, mirroring the server's rows:
// `sessions` holds one record per conversation (history_revision, last_seq, the activity cursor
// and the message ids whose activity was already read), `chat` one row per message, and
// `activity_summaries` one row per finished activity group (counts and seq range only, never
// events). Reopening a conversation then asks the server only for what is new
// (GET /api/v3/sessions/{id}?since=&history_revision= and /activity?view=summary&after=).
// Entries are per user, at most MAX_ENTRIES conversations, and expire after MAX_AGE_MS; signing
// out clears them, a refused snapshot forgets that conversation and a rewritten history drops its
// activity rows. Without IndexedDB every call is a no-op.
import { newestSpoken, replaceable } from '../transcript/live-slot.js';

const DB = 'webagent-chat-cache', VERSION = 2, SESSIONS = 'sessions', CHAT = 'chat', ACTIVITY = 'activity_summaries';
const STORES = [SESSIONS, CHAT, ACTIVITY], MAX_ENTRIES = 30, MAX_AGE_MS = 7 * 86400000, MAX_REQUESTED = 5000;
let opening = null, waiting = false;
// Opening the database can stall with no event at all, for example queued behind another tab's
// blocked upgrade. Past OPEN_WAIT_MS (or once blocked) the chat goes on without the cache; the
// request stays queued (waiting) and, if it ever opens, becomes the cache instead of a second
// connection. Calls made while it waits skip the cache at once.
const OPEN_WAIT_MS = 3000;

function database() {
  if (!globalThis.indexedDB || waiting) return Promise.resolve(null);
  return opening ||= new Promise(resolve => {
    let request;
    try { request = indexedDB.open(DB, VERSION); } catch { resolve(null); return; }
    const giveUp = () => { clearTimeout(stalled); waiting = true; opening = null; resolve(null); };
    const stalled = setTimeout(giveUp, OPEN_WAIT_MS);
    // Version 1 kept one blob per conversation; it is dropped once and refills on the next open.
    request.onupgradeneeded = () => {
      const db = request.result;
      for (const name of [...db.objectStoreNames]) db.deleteObjectStore(name);
      db.createObjectStore(SESSIONS);
      db.createObjectStore(CHAT, {keyPath: ['owner', 'seq']});
      db.createObjectStore(ACTIVITY, {keyPath: ['owner', 'id']});
    };
    request.onsuccess = () => {
      clearTimeout(stalled);
      const db = request.result;
      // Another tab upgrading the cache closes this connection; the next call reopens it.
      db.onversionchange = () => { db.close(); opening = null; };
      if (waiting) { waiting = false; opening = Promise.resolve(db); }
      resolve(db);
    };
    request.onerror = () => { clearTimeout(stalled); waiting = false; opening = null; resolve(null); };
    request.onblocked = giveUp;
  });
}

/** Runs one transaction over every store; resolves with out.value, or null when storage is unavailable. */
async function withStores(mode, operation) {
  const db = await database();
  if (!db) return null;
  return new Promise(resolve => {
    try {
      const transaction = db.transaction(STORES, mode), out = {value: null};
      operation(Object.fromEntries(STORES.map(name => [name, transaction.objectStore(name)])), out);
      transaction.oncomplete = () => resolve(out.value);
      transaction.onerror = transaction.onabort = () => resolve(null);
    } catch { resolve(null); }
  });
}

const key = (user, id) => user + '\u0000' + id;
// Every row key [owner, x] of one conversation, whatever x is.
const rows = owner => IDBKeyRange.bound([owner], [owner, []]);
const fresh = record => !!record && Date.now() - (record.saved_at || 0) <= MAX_AGE_MS;
function forget(stores, owner) {
  stores[SESSIONS].delete(owner); stores[CHAT].delete(rows(owner)); stores[ACTIVITY].delete(rows(owner));
}

/** The cached conversation {history_revision, last_seq, messages} for this user, or null when absent or expired. */
export async function readConversation(user, id) {
  if (!user || !id) return null;
  const owner = key(user, id);
  return withStores('readonly', (stores, out) => {
    const record = stores[SESSIONS].get(owner);
    record.onsuccess = () => {
      const session = record.result;
      if (!fresh(session) || typeof session.last_seq !== 'number') return;
      const messages = stores[CHAT].getAll(rows(owner));
      messages.onsuccess = () => { out.value = {...session, messages: messages.result.map(row => row.message)}; };
    };
  });
}

/**
 * What of a read is safe to keep: the server deletes a live or kept message without announcing it,
 * and only while it is the newest that is not a run notice. Such a message and the notices after it
 * stay out of the saved copy, and its last_seq ends just before them, so the next cursor read
 * returns whatever of them still exists. `messages` are ordered by seq.
 */
export function settledCopy(messages, last_seq) {
  const at = newestSpoken(messages);
  if (at < 0 || !replaceable(messages[at])) return {messages, last_seq};
  return {messages: messages.slice(0, at), last_seq: messages[at].seq - 1};
}

/**
 * Stores {history_revision, last_seq, messages, partial} and drops conversations past the cap or
 * age. A message the server may still delete is left out (settledCopy). `partial` marks a copy holding only the newest part (a tail read, then older pages added
 * by extendConversation); its messages always run unbroken from their lowest seq to last_seq,
 * so the next cursor read (which depends only on last_seq and history_revision) stays correct.
 */
export async function saveConversation(user, id, {history_revision = 0, last_seq = 0, messages = [], partial = false} = {}) {
  if (!user || !id) return;
  const owner = key(user, id), settled = settledCopy(messages, last_seq);
  await withStores('readwrite', stores => {
    const record = stores[SESSIONS].get(owner);
    record.onsuccess = () => {
      const old = record.result || {};
      // A rewritten history moves activity anchors and ranges: its cached groups are dropped.
      const keep = old.history_revision === history_revision;
      if (!keep) stores[ACTIVITY].delete(rows(owner));
      const {activity_cursor, activity_requested} = keep ? old : {};
      stores[SESSIONS].put({history_revision, last_seq: settled.last_seq, partial: !!partial, activity_cursor, activity_requested, saved_at: Date.now()}, owner);
      stores[CHAT].delete(rows(owner));
      for (const message of settled.messages)
        if (Number.isSafeInteger(message?.seq)) stores[CHAT].put({owner, seq: message.seq, message});
    };
  });
  await withStores('readwrite', stores => {
    const entries = [], cursor = stores[SESSIONS].openCursor();
    cursor.onsuccess = () => {
      const item = cursor.result;
      if (item) { entries.push([item.key, item.value?.saved_at || 0]); item.continue(); return; }
      entries.sort((a, b) => b[1] - a[1]);
      entries.forEach(([stale, savedAt], index) => {
        if (index >= MAX_ENTRIES || Date.now() - savedAt > MAX_AGE_MS) forget(stores, stale);
      });
    };
  });
}

/**
 * Adds an older page below a saved copy: its rows and whether still older ones exist. Refused
 * (nothing written) when the copy is gone, expired or holds another history, so a page from a
 * rewritten history is never mixed in. last_seq is left alone.
 */
export async function extendConversation(user, id, {history_revision = 0, messages = [], partial = false} = {}) {
  if (!user || !id) return;
  const owner = key(user, id);
  await withStores('readwrite', stores => {
    const record = stores[SESSIONS].get(owner);
    record.onsuccess = () => {
      const session = record.result;
      if (!fresh(session) || session.history_revision !== history_revision) return;
      stores[SESSIONS].put({...session, partial: !!partial, saved_at: Date.now()}, owner);
      for (const message of messages)
        if (Number.isSafeInteger(message?.seq)) stores[CHAT].put({owner, seq: message.seq, message});
    };
  });
}

/** Forgets one conversation, for example after the server refused it. */
export async function forgetConversation(user, id) {
  if (user && id) await withStores('readwrite', stores => forget(stores, key(user, id)));
}

/** Removes every cached conversation, message and activity group (sign-out). */
export async function clearConversations() {
  await withStores('readwrite', stores => { for (const name of STORES) stores[name].clear(); });
}

/** The cached finished activity groups {cursor, requested, segments} of a conversation, or null. */
export async function readActivity(user, id) {
  if (!user || !id) return null;
  const owner = key(user, id);
  return withStores('readonly', (stores, out) => {
    const record = stores[SESSIONS].get(owner);
    record.onsuccess = () => {
      const session = record.result;
      if (!fresh(session) || !Number.isSafeInteger(session.activity_cursor)) return;
      const groups = stores[ACTIVITY].getAll(rows(owner));
      groups.onsuccess = () => {
        out.value = {cursor: session.activity_cursor, requested: session.activity_requested || [],
          segments: groups.result.map(row => row.summary)};
      };
    };
  });
}

/**
 * Replaces a conversation's cached activity: finished groups (counts and seq ranges), the cursor
 * every later change lies after, and the message ids whose groups were already read.
 */
export async function saveActivity(user, id, {cursor, requested = [], segments = []} = {}) {
  if (!user || !id || !Number.isSafeInteger(cursor)) return;
  const owner = key(user, id);
  await withStores('readwrite', stores => {
    const record = stores[SESSIONS].get(owner);
    record.onsuccess = () => {
      stores[SESSIONS].put({...record.result, activity_cursor: cursor,
        activity_requested: requested.slice(-MAX_REQUESTED), saved_at: Date.now()}, owner);
      stores[ACTIVITY].delete(rows(owner));
      for (const summary of segments) stores[ACTIVITY].put({owner, id: summary.id, summary});
    };
  });
}

/** Drops a conversation's cached activity groups and cursor, keeping its messages. */
export async function forgetActivity(user, id) {
  if (!user || !id) return;
  const owner = key(user, id);
  await withStores('readwrite', stores => {
    const record = stores[SESSIONS].get(owner);
    record.onsuccess = () => {
      if (record.result) stores[SESSIONS].put({...record.result, activity_cursor: undefined, activity_requested: undefined}, owner);
      stores[ACTIVITY].delete(rows(owner));
    };
  });
}

/**
 * Merges a delta snapshot into cached messages: cached messages older than the delta stay,
 * the delta's (newer and recently changed) messages replace or follow them. After an undo the
 * answer's `history_cut` names the first removed message: cached messages from it on go.
 */
export function mergeDelta(cachedMessages, data) {
  if (!data?.delta) return data?.messages || [];
  const fresh = data.messages || [];
  const cut = Number.isSafeInteger(data.history_cut) ? data.history_cut : Infinity;
  const first = Math.min(cut, ...fresh.map(message => message.seq));
  const ids = new Set(fresh.map(message => message.id));
  return [...cachedMessages.filter(message => message.seq < first && !ids.has(message.id)), ...fresh]
    .sort((a, b) => a.seq - b.seq);
}
