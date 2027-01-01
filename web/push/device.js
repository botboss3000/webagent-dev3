'use strict';
// Notifications on this device, the page side (docs/push-notifications-implementation.md, "In the browser").
//   start(me)    web/shell/shell.js, for a signed-in person: the app was opened here; repeated
//                when the page becomes visible (at most every 30 seconds) and after a new
//                request token. People who never turned notifications on cost no request.
//   pause()      the sign-in gate (web/shell/sign-in/sign-in.js) on a 401, and the shell for a
//                guest: this device stops until its person signs in again.
//   signedOut()  the shell's Sign Out handler, before the reload: nothing more may arrive.
//   turnOn(), turnOff()  the Manage account section (web/pages/account/push-devices.js).
// This browser remembers, per person, the device id the server gave it, the server key it
// subscribed with, the proof value the server handed out (needed to move the device to a new
// push address) and whether the server said the device stopped (localStorage). The push
// subscription itself belongs to the service worker registration at /web/push/.

import { brand } from '../shared-assets/brand/brand.js';
import { sessionInAddress } from '../shell/agent-address.js';
import { openInChat } from '../shell/open-chat.js';

export const SCOPE = '/web/push/';
const WORKER = '/web/push/worker.js';
const ICON = '/web/shared-assets/brand/icon-192.png';
const BADGE = '/web/push/badge-96.png';
// Written by web/push/worker.js when a notification is tapped.
const OPENED_CACHE = 'webagent-push';
const OPENED_KEY = '/web/push/opened';
const REMEMBERED = 'webagent.push.';
const CHAT_ID = /^[A-Za-z0-9-]{1,64}$/;
const PAGE = /^\/(plans|notifications|(notifications|admin\/messages)\/[A-Za-z0-9-]{1,64})$/;
// Seconds before each new try of a failed opening.
const RETRIES = [5, 30, 120];
// Seconds between openings counted when the page becomes visible.
const VISIBLE_EVERY = 30;
// Seconds the service worker may take to start.
const ACTIVATE_WAIT = 10;
// Seconds after something was read until its notification here is closed.
const READ_WAIT = 2;
// Seconds before an open permission question counts as unanswered.
const ASK_WAIT = 5;
// Seconds a tapped chat or page waits for the app.
const TAPPED_FOR = 10 * 60;
// Seconds Sign Out may spend here before the page reloads.
const SIGN_OUT_WAIT = 2;
const PAUSED = 'Notifications are paused here until you sign in.';
const PAUSED_TAG = 'paused';

const wait = (seconds) => new Promise((done) => setTimeout(done, seconds * 1000));

/** An error the section turns into its own text (`code`), or shows as it is. */
function failure(code) {
  return Object.assign(Error(code), { code });
}

/** Web Push in this browser: a secure page with service workers, push and notifications. */
export function supported() {
  return Boolean(window.isSecureContext && 'serviceWorker' in navigator && 'PushManager' in window
    && 'Notification' in window);
}

/** An iPhone or iPad, also an iPad that says it is a Mac. */
export function apple() {
  return /iPhone|iPad|iPod/.test(navigator.userAgent)
    || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
}

/** Opened from the Home Screen, or as an installed app. */
export function installed() {
  return navigator.standalone === true || window.matchMedia?.('(display-mode: standalone)').matches === true;
}

const userOf = (person) => String(person?.user_id || person?.user || '');

/** What this browser remembers for `person`: `{device, key, key_id, proof, stopped}`, or null. */
export function remembered(person) {
  try {
    const entry = JSON.parse(localStorage.getItem(REMEMBERED + userOf(person)) || 'null');
    return entry && typeof entry.device === 'string' ? entry : null;
  } catch {
    return null;
  }
}

function keep(person, entry) {
  try {
    if (entry) localStorage.setItem(REMEMBERED + userOf(person), JSON.stringify(entry));
    else localStorage.removeItem(REMEMBERED + userOf(person));
  } catch {
    // Not remembered: the next opening finds the device by its push address instead.
  }
}

/** The server key in base64url as the bytes `applicationServerKey` takes. */
function keyBytes(key) {
  const base64 = String(key).replace(/-/g, '+').replace(/_/g, '/');
  const text = atob(base64 + '='.repeat((4 - (base64.length % 4)) % 4));
  return Uint8Array.from(text, (char) => char.charCodeAt(0));
}

function registration() {
  return navigator.serviceWorker.getRegistration(SCOPE).catch(() => null);
}

/** The worker of `registration` once it is active; never `navigator.serviceWorker.ready`,
 *  which waits for a worker controlling this page, and this scope controls no page. */
function activated(registration) {
  if (registration.active) return Promise.resolve(registration.active);
  const worker = registration.installing || registration.waiting;
  if (!worker) return Promise.reject(failure('worker'));
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(failure('worker')), ACTIVATE_WAIT * 1000);
    const settle = () => {
      if (worker.state === 'activated') { clearTimeout(timer); resolve(worker); }
      if (worker.state === 'redundant') { clearTimeout(timer); reject(failure('worker')); }
    };
    worker.addEventListener('statechange', settle);
    settle();
  });
}

/** Subscribe with `key`; a subscription under another key is removed first (the browser
 *  refuses a second key while the first subscription lasts). */
async function subscribe(registration, key) {
  const options = { userVisibleOnly: true, applicationServerKey: keyBytes(key) };
  try {
    return await registration.pushManager.subscribe(options);
  } catch (error) {
    const old = await registration.pushManager.getSubscription();
    if (!old) throw error;
    await old.unsubscribe();
    return registration.pushManager.subscribe(options);
  }
}

async function closeAll(registration) {
  for (const shown of await registration.getNotifications()) shown.close();
}

/** POST /push/stop, which needs no sign-in: knowing the push address is the proof. */
async function stop(endpoint, reason, keepalive = false) {
  const response = await fetch('/api/v3/push/stop', {
    method: 'POST', credentials: 'same-origin', cache: 'no-store', keepalive,
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ endpoint, reason }),
  });
  if (!response.ok) throw Error('The stop request failed (' + response.status + ')');
  return response.json();
}

let person = null;
let token = '';
let started = false;
let running = null;
let lastOpening = 0;

async function call(path, method, body) {
  const response = await fetch('/api/v3' + path, {
    method, credentials: 'same-origin', cache: 'no-store',
    headers: { 'Content-Type': 'application/json', 'x-csrf-token': token },
    body: JSON.stringify(body),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw Object.assign(Error(data.error || 'Request failed (' + response.status + ')'), { status: response.status });
  }
  return data;
}

function put(id, subscription, keyId, proof) {
  return call('/push/device', 'PUT', {
    id, subscription: subscription ? subscription.toJSON() : null, key_id: keyId, proof: proof || null,
  });
}

/** The proof value to keep: a new one in the server's answer replaces the one remembered. */
const proofOf = (answer, entry) => (typeof answer?.proof === 'string' ? answer.proof : entry?.proof || null);

/** The app was opened here: tell the server, and follow its answer. */
async function openOnce() {
  lastOpening = Date.now();
  let entry = remembered(person);
  let found = await registration();
  // Never turned on here, or stopped until the section turns it on again: no request.
  if ((!found && !entry) || entry?.stopped) return;
  found = await navigator.serviceWorker.register(WORKER, { scope: SCOPE });
  // register() alone keeps a running old worker; update() fetches a changed one.
  void found.update().catch(() => {});
  await activated(found);
  let subscription = await found.pushManager.getSubscription();
  if (!subscription && entry && Notification.permission === 'granted') {
    subscription = await subscribe(found, entry.key).catch(() => null);
  }
  if (!subscription && !entry) return;
  let answer = await put(entry?.device || null, subscription, entry?.key_id || '', entry?.proof);
  if (answer.state === 'resubscribe') {
    if (subscription) await subscription.unsubscribe().catch(() => {});
    // Remembered at once, so a failed try is repeated with the new key. The new subscription
    // has a new push address: moving the device there needs the proof value.
    entry = { device: answer.id, key: answer.key, key_id: answer.key_id, proof: proofOf(answer, entry) };
    keep(person, entry);
    subscription = await subscribe(found, entry.key);
    answer = await put(entry.device, subscription, entry.key_id, entry.proof);
  }
  if (answer.state === 'other') {
    // Another person's device here ended: close what it showed. This person's own device may
    // now take the address back.
    await closeAll(found).catch(() => {});
    if (entry) answer = await put(entry.device, subscription, entry.key_id, entry.proof);
  }
  if (answer.state === 'on' && entry) {
    keep(person, { device: answer.id, key: entry.key, key_id: entry.key_id, proof: proofOf(answer, entry) });
    for (const shown of await found.getNotifications({ tag: PAUSED_TAG }).catch(() => [])) shown.close();
    // Approvals and questions handled since (the server names the places still open),
    // and what was read on the Notifications page (`closed`).
    if (Array.isArray(answer.open)) {
      for (const shown of await found.getNotifications().catch(() => [])) {
        const over = shown.tag?.startsWith('needs:') ? !answer.open.includes(shown.tag) : answer.closed?.includes(shown.tag);
        if (over) shown.close();
      }
    }
  } else if (answer.state === 'stopped') {
    if (subscription) await subscription.unsubscribe().catch(() => {});
    if (entry) keep(person, { ...entry, stopped: true });
  }
}

/** One opening at a time; a failure is tried again after 5, 30 and 120 seconds. */
function opening(attempt = 0) {
  if (running) return running;
  running = openOnce().catch((error) => {
    // A refusal (signed out, not available here) is final; only failures are tried again.
    if (error.status && error.status < 500) return;
    if (attempt < RETRIES.length) setTimeout(() => void opening(attempt + 1), RETRIES[attempt] * 1000);
    else console.warn('push: this device could not be updated', error);
  }).finally(() => { running = null; });
  return running;
}

/** A message from this site's notification worker (worker.js): no other worker, and no page,
 *  can ask the app to open a chat or a page. */
function fromWorker(event) {
  try {
    const script = new URL(event.source?.scriptURL);
    return event.origin === window.location.origin && script.origin === window.location.origin
      && script.pathname === WORKER;
  } catch {
    return false;
  }
}

/** Open the chat or page a notification tap asked for: from the worker's message, or left in the cache. */
async function openTapped(tapped = {}) {
  let wanted = CHAT_ID.test(tapped.chat || '') ? tapped.chat : '';
  let page = PAGE.test(tapped.page || '') ? tapped.page : '';
  try {
    // has() first: open() would make an empty cache for everyone.
    const stored = (await caches.has(OPENED_CACHE)) ? await (await caches.open(OPENED_CACHE)).match(OPENED_KEY) : null;
    if (stored) {
      const entry = await stored.json().catch(() => null);
      await (await caches.open(OPENED_CACHE)).delete(OPENED_KEY);
      if (!wanted && !page && entry && Date.now() - entry.at < TAPPED_FOR * 1000) {
        if (CHAT_ID.test(entry.chat || '')) wanted = entry.chat;
        else if (PAGE.test(entry.page || '')) page = entry.page;
      }
    }
  } catch {
    // No Cache Storage here: only the worker's message counts.
  }
  if (page) {
    window.location.hash = '#' + page;
    return;
  }
  // Already open, also when the tap opened a new window at this chat.
  if (!wanted || sessionInAddress(window.location.href) === wanted) return;
  await openInChat(wanted).catch((error) => console.warn('push: the tapped chat could not open', error));
}

/** The app was opened by a signed-in person (`me` from /auth/me). */
export function start(me) {
  if (!supported() || !me?.csrf_token) return;
  person = me;
  token = me.csrf_token;
  if (!started) {
    started = true;
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState !== 'visible') return;
      void openTapped();
      if (Date.now() - lastOpening >= VISIBLE_EVERY * 1000) void opening();
    });
    let reading = 0;
    window.addEventListener('v3-notices-read', () => {
      clearTimeout(reading);
      reading = setTimeout(() => void opening(), READ_WAIT * 1000);
    });
    window.addEventListener('v3-csrf-changed', (event) => {
      token = event.detail?.token || token;
      void opening();
    });
    navigator.serviceWorker.addEventListener('message', (event) => {
      if (fromWorker(event) && event.data?.namespace === 'webagent.push') {
        void openTapped({ chat: String(event.data.chat || ''), page: String(event.data.page || '') });
      }
    });
    navigator.serviceWorker.startMessages?.();
  }
  void opening();
  void openTapped();
}

async function pauseHere() {
  const found = await registration();
  const subscription = await found?.pushManager.getSubscription().catch(() => null);
  if (!subscription) return;
  // An unreachable server is not a sign-out: it throws, and nothing ends here either.
  const answer = await stop(subscription.endpoint, 'left');
  if (!answer.on) return;
  await closeAll(found);
  await found.showNotification(brand.name, { body: PAUSED, tag: PAUSED_TAG, icon: ICON, badge: BADGE });
}

/** The app started signed out or as a guest: the device here stops until its person signs in.
 *  Its subscription and what this browser remembers stay, so that sign-in turns it on again. */
export function pause() {
  if (!supported()) return Promise.resolve();
  return pauseHere().catch((error) => console.warn('push: could not pause this device', error));
}

async function signOutHere() {
  const found = await registration();
  if (!found) return;
  await closeAll(found).catch(() => {});
  const subscription = await found.pushManager.getSubscription().catch(() => null);
  if (!subscription) return;
  const endpoint = subscription.endpoint;
  // After this the browser delivers nothing more, even while the server is down.
  await subscription.unsubscribe().catch(() => {});
  await stop(endpoint, 'signed_out', true).catch(() => {});
}

/** Sign Out in this browser, whatever the sign-out request answered; at most 2 seconds. What
 *  this browser remembers stays, so the same person's next sign-in turns it on again. */
export function signedOut() {
  if (!supported()) return Promise.resolve();
  return Promise.race([signOutHere().catch(() => {}), wait(SIGN_OUT_WAIT)]);
}

/**
 * Turn notifications on for this browser, in the design's order. Call it straight from the tap
 * handler: the permission question comes first, inside the tap. `status` is GET /push's answer
 * (the server key is loaded before the button shows); `request` is the section's API helper.
 * Resolves `{id, again}` (again: the remembered device came back without a first notification);
 * throws an Error with `code` `unanswered`, `denied` or `worker`, or the server's refusal (its
 * text, and `status`: 409 when this browser's subscription no longer works, 424 when the push
 * service did not take the first notification).
 */
export async function turnOn(me, status, request) {
  const asked = Notification.requestPermission();
  const answer = await Promise.race([asked, wait(ASK_WAIT).then(() => 'unanswered')]);
  if (answer === 'denied') throw failure('denied');
  if (answer !== 'granted') throw failure('unanswered');
  const found = await navigator.serviceWorker.register(WORKER, { scope: SCOPE });
  await activated(found);
  const subscription = await subscribe(found, status.key);
  const entry = remembered(me);
  if (entry) {
    // The device this browser had: it takes the new address and keeps its switches, when the
    // proof value it was handed still fits. Otherwise (`stopped`) it is turned on as new below.
    const revived = await request('/push/device', 'PUT', {
      id: entry.device, subscription: subscription.toJSON(), key_id: status.key_id, proof: entry.proof || null,
    }).catch(() => null);
    if (revived?.state === 'on') {
      keep(me, { device: revived.id, key: status.key, key_id: status.key_id, proof: proofOf(revived, entry) });
      return { id: revived.id, again: true };
    }
  }
  let created;
  try {
    created = await request('/push/devices', 'POST', { subscription: subscription.toJSON(), key_id: status.key_id });
  } catch (error) {
    // Refused: no device was kept, so the subscription is of no use.
    if (error.status) await subscription.unsubscribe().catch(() => {});
    throw error;
  }
  keep(me, { device: created.id, key: status.key, key_id: status.key_id, proof: proofOf(created, null) });
  return { id: created.id, again: false };
}

/** Turn notifications off for this browser: the device is removed, then the subscription. */
export async function turnOff(me, id, request) {
  await request('/push/devices/' + encodeURIComponent(id), 'DELETE');
  keep(me, null);
  const found = await registration();
  const subscription = await found?.pushManager.getSubscription().catch(() => null);
  if (subscription) await subscription.unsubscribe().catch(() => {});
}

/** Whether this browser holds a push subscription now. */
export async function subscribed() {
  if (!supported()) return false;
  const found = await registration();
  return Boolean(await found?.pushManager.getSubscription().catch(() => null));
}
