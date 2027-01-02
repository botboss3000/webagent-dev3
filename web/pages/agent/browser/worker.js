// The browser itself (docs/browser-page.md): the tinybrowser engine in a worker, so a heavy website
// never freezes the app around it. client.js starts it and passes messages both ways; the picture
// goes straight onto the page's canvas.
import { createTinyBrowser, instantiate } from '../../../vendor/tinybrowser/engine.js';
import { createRelay, hostOf } from './relay.js';
import { createAgent, sameNode } from './agent.js';
import { createControl } from './control.js';
import { addressOf, blank, CLOSED, createClosed, handDown, lastUsed, linked, toClose, toKeep, toSleep, visiting } from './tabs.js';
import { asksSecret, holdsSecret, shrink } from './picture.js';
import { createPointing } from './pointing.js';
import { photographed, REVEALED, WATCH_SECRETS } from './screenshot.js';
import { NOWHERE, personProblem } from './sites.js';
import { fileName, handOver, HAND_OVER, KEEP_DOWNLOADS } from './files.js';
import { createTurns } from './turns.js';
import { createSignInWatch } from './signin-watch.js';

const ENGINE = '/api/v3/browser/page/engine/';
const WASM = ['tinybrowser.core.wasm', 'tinybrowser.core2.wasm', 'tinybrowser.core3.wasm'];
const FONTS = ['inter', 'inter-ext', 'inter-cyrillic', 'inter-greek', 'symbols'];
const NAV_TIMEOUT = 30_000;
const MAX_TABS = 20;
// The engine has room for 8 pages at once and needs one to go to another website.
const MAX_AWAKE = 6;
const MAX_FILES = 20;
const MAX_FILE_BYTES = 100e6;

const post = (type, data = {}) => self.postMessage({ type, ...data });
const log = (text) => post('log', { text });

let browser;
let context;
let relay;
const turns = createTurns();
let canvas;
let paper;
let view = { width: 800, height: 600, scale: 1 };
let tabs = [];
let active = null;
/** The chat with this agent that the person has open; '' for none. Kept with the tabs, so a reload shows the same tab. */
let chatNow = '';
/** Where the person may go with this agent (sites.js), for the chat they are in. */
let rules = NOWHERE;
/** The addresses asked for, while this browser finds out what a site needs (needs.js); otherwise null. */
let asked = null;

// ── Files a website offers: the page stays, the file waits here until the person saves it. ──
const files = [];
let nextFile = 1;
function keepFile(name, bytes, url, entry) {
  const file = { id: nextFile++, name, size: bytes.length, site: hostOf(url) };
  files.push({ ...file, bytes });
  while (files.length > MAX_FILES || files.reduce((sum, item) => sum + item.bytes.length, 0) > MAX_FILE_BYTES) files.shift();
  agent.offered(file, entry);
  post('file', { file });
}

/** Sees to saving what the person signs in with (signin-watch.js); null in a website's chat. */
let signIns = null;

/** The sign-in of a website's chat (relay.js `signIn`), or null in the app. The page has it and renews it. */
let signIn = null;
const asking = [];
const askToken = (used) => new Promise((done) => { asking.push(done); post('token', { used }); });

async function load(name) {
  const get = () => fetch(ENGINE + name, signIn ? { credentials: 'omit', headers: { authorization: 'Bearer ' + signIn.token } } : {});
  let answer = await get();
  if (signIn && answer.status === 401) {
    signIn.token = await askToken(signIn.token) || signIn.token;
    answer = await get();
  }
  if (answer.ok) return answer;
  const { error } = await answer.json().catch(() => ({}));
  throw new Error(error || 'The browser could not be loaded.');
}

async function start(message) {
  canvas = message.canvas;
  paper = canvas.getContext('2d', { alpha: false });
  view = message.view;
  ({ rules } = message);
  if (message.needs) asked = new Set();
  if (message.website) signIn = { token: message.token, renew: askToken };
  const [modules, fonts] = await Promise.all([
    Promise.all(WASM.map(async (name) => [name, await WebAssembly.compileStreaming(load(name))])),
    Promise.all(FONTS.map(async (name) => new Uint8Array(await (await load(name + '.woff2')).arrayBuffer()))),
  ]);
  relay = createRelay({
    agent: message.agent,
    signIn,
    log,
    onRefused: () => post('refused'),
    onVisit: (url, headers, bytes) => {
      const name = fileName(url, headers);
      if (name) keepFile(name, bytes, url);
      return Boolean(name);
    },
    mayVisit: agent.mayVisit,
    chats: () => [...new Set([chatNow, ...tabs.map((entry) => entry.chat)])].filter(Boolean),
    onNotAllowed: () => post('outdated'),
    onAsk: (url) => { if (asked) asked.add(hostOf(url)); },
  });
  browser = await createTinyBrowser({
    instantiate,
    module: { modules: Object.fromEntries(modules) },
    fetch: turns.oneByOne(relay.fetch),
    webSocket: relay.webSocket,
    files: {},
    fonts,
    identity: 'tinybrowser',
    jsHeapLimitMib: 384,
    onWake: () => wakeLoop(),
    onError: (error) => log(String(error?.message || error)),
  });
  for (const host of message.saved?.asChrome || []) asChrome.add(host);
  const storageState = message.saved?.storage;
  context = browser.createUserContext({
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    ...(storageState ? { storageState } : {}),
  });
  signIns = signIn || asked ? null : createSignInWatch({
    entries: () => tabs,
    may: (origin, entry) => Boolean(rules.signIns) && !problemOf(origin, entry),
    cookies: () => context.getCookies(),
    send: (what) => relay.signIn({ ...what, user: message.user }),
    tell: (cards) => post('sign-ins', { cards }),
    kept: message.saved?.signIns,
  });
  restore(message.tabs || [], message.reopen);
  post('ready');
  wakeActive();
  loop().catch((error) => post('broken', { text: error?.message || String(error) }));
}

// ── Tabs ──
let nextTab = 1;
// A tab that sleeps has no page in the engine: it takes no memory, and opens again when it is selected.
const ASLEEP = {
  id: -1, url: () => 'about:blank', title: () => '', isDisposed: () => false, canGoBack: () => false, canGoForward: () => false,
  frames: () => [], setViewport() {}, setDeviceScaleFactor() {}, stopLoading() {}, dispose() {}, evaluate: () => '', hitTest: () => null, dispatchInput() {},
};

/** A tab with the engine's `tab`, or a sleeping one. */
function addTab(tab = ASLEEP, show = true) {
  // `driver` is who acts in the tab, `chat` the chat whose agent opened it (agent.js).
  // `mine`: the person opened it or acted in it last. `kept`: { url, title, ok } while it sleeps.
  // `control`, `pointing` and `unread`: control.js; `look`: the agent's name and colours, as its last call gave them.
  // `seen`: the addresses links were given for. `run`: { id, at }, the agent's run that used it last.
  const entry = { id: nextTab++, navigating: 0, driver: 'person', chat: '', mine: false, run: null, kept: null, seen: [], used: Date.now(), nextRef: 1, dialogs: [], files: [], left: '', control: null, pointing: false, unread: false, look: null };
  attach(entry, tab);
  tabs.push(entry);
  if (show) active = entry;
  touch();
  return entry;
}

function attach(entry, tab) {
  const main = tab.frames().find((frame) => frame.parent === undefined)?.id ?? 0n;
  Object.assign(entry, { tab, main, asleep: tab === ASLEEP, refs: new Map(), frames: new Map(), secrets: new Set(), host: '', revealed: false, chrome: false, loaded: '', arrived: false });
  if (entry.asleep) return;
  tab.addBinding(HAND_OVER);
  tab.addBinding(REVEALED);
  tab.addPreloadScript(KEEP_DOWNLOADS);
  tab.addPreloadScript(WATCH_SECRETS);
  tab.setEventListener(({ frame, event }) => {
    if (event.tag === 'binding' && event.val[0] === HAND_OVER) {
      const file = handOver(event.val[1]);
      if (file) keepFile(file.name, file.bytes, tab.url(), entry);
    }
    if (event.tag === 'binding' && event.val[0] === REVEALED) entry.revealed = true;
    if (event.tag === 'navigation-began') agent.began(entry, frame, event.val);
    if (event.tag === 'navigated' && frame === main) {
      entry.arrived = true;
      entry.refs = new Map();
      entry.secrets.clear();
      entry.before = null;
      entry.filled = false;
      entry.revealed = false;
    }
  });
  tab.setPromptHandler((prompt) => answerPrompt(entry, prompt));
  fit(tab);
}

/** Puts the tabs unused for longest to sleep until fewer than `most` have a page in the engine. */
function sleepUntil(most) {
  while (tabs.filter((entry) => !entry.asleep).length >= most) {
    const entry = toSleep(tabs, active, needed);
    if (!entry) return;
    entry.kept ??= { url: entry.tab.url(), title: entry.tab.title().slice(0, 300), ok: true };
    signIns?.drop(entry);
    entry.tab.dispose();
    attach(entry, ASLEEP);
  }
}

/** The tabs of the last time, not opened yet. After a website broke the browser (`reopen` false) none opens by itself. */
function restore(kept, reopen) {
  for (const { id, chat, mine, used, run, seen, control = null, look = null, url, title, ok, active: shown, inChat } of kept.slice(0, MAX_TABS)) {
    const entry = addTab(ASLEEP, false);
    Object.assign(entry, { id, chat, mine, used, run, seen, control, look, kept: { url, title, ok: ok && reopen } });
    if (shown || !active) active = entry;
    if (shown) chatNow = inChat || '';
  }
  nextTab = Math.max(0, ...tabs.map(({ id }) => id)) + 1;
  if (!active) addTab(context.createTab());
}

// ── Where the person may go (sites.js) ──
const problemOf = (url, entry) => (blank(url) ? null : personProblem(url, rules, agent.sitesOf(entry)));
const closed = (problem) => ({ ok: false, reason: 'not-allowed', problem });

/** The person was about to be led to a website that is not allowed: the page stays, and they are told. */
function stopped(problem, entry) {
  // A link that opens a new tab leaves an empty one behind.
  const left = entry ?? tabs.find((item) => item.from && Date.now() - item.openedAt < 5000 && blank(addressOf(item)));
  if (left) left.halted = problem;
  if (!left?.opening) post('stopped', { problem });
  if (left?.from && !left.opening && blank(addressOf(left))) setTimeout(() => {
    if (!tabs.includes(left) || !blank(addressOf(left)) || left.navigating) return;
    const back = left === active && tabs.find((item) => item === left.from);
    closeTab(left, CLOSED.refused());
    if (back) { active = back; touch(); }
  }, 0);
}

/** Opens the page of a sleeping tab again, unless its website is no longer allowed. */
function wake(entry) {
  const problem = problemOf(entry.kept.url, entry);
  if (problem) return closed(problem);
  entry.driver = 'person';
  return openPage(entry, entry.kept.url);
}

/** Whether another tab fits, after closing the agent's longest unused one when there are too many. */
function makeRoom() {
  if (tabs.length < MAX_TABS) return true;
  const oldest = toClose(tabs, active, (entry) => needed(entry) || agent.inUse(entry));
  if (!oldest) return false;
  closeTab(oldest, CLOSED.room(MAX_TABS));
  return true;
}

function createTab(show) {
  if (!makeRoom()) throw Object.assign(new Error(`Up to ${MAX_TABS} tabs can be open; close one first.`), { kind: 'page_tabs_full' });
  sleepUntil(MAX_AWAKE);
  return addTab(context.createTab(), show);
}

function fit(tab) {
  tab.setViewport(view.width, view.height);
  tab.setDeviceScaleFactor(view.scale);
}

/** `why` (tabs.js CLOSED) goes to the tab's agent with its next result; none when the agent closes it itself. */
function closeTab(entry, why = '') {
  if (why) closedTabs.note(entry, why);
  signIns?.drop(entry);
  handDown(tabs, entry);
  tabs = tabs.filter((item) => item !== entry);
  if (!entry.tab.isDisposed()) entry.tab.dispose();
  if (active === entry) active = lastUsed(tabs, entry.chat) || lastUsed(tabs) || addTab(context.createTab());
  touch();
}

/**
 * A website's "Are you sure?" must be answered at once, so it gets No. If the person agrees, the
 * same press is repeated (`answerYes`) and gets Yes.
 */
function answerPrompt(entry, { kind, message, defaultValue }) {
  message = String(message).slice(0, 500);
  const byAgent = entry.driver === 'agent';
  if (byAgent && entry.dialogs.length < 10 && entry.answer?.message !== message) entry.dialogs.push({ kind, message, ...(kind === 'alert' ? {} : { answered: 'No' }) });
  if (kind === 'alert') {
    post('dialog', { tab: entry.id, kind, message });
    return { tag: 'accepted' };
  }
  const ready = entry.answer;
  if (ready?.kind === kind && ready.message === message) {
    entry.answer = null;
    return { tag: 'accepted', ...(kind === 'prompt' ? { val: ready.text ?? '' } : {}) };
  }
  const again = !byAgent && Boolean(entry.lastPress) && performance.now() - entry.lastPress.at < 2000;
  post('dialog', { tab: entry.id, kind, message, defaultValue, again });
  return { tag: 'dismissed' };
}

// ── The loop: steps every tab, paints the one showing while something happens, sleeps otherwise. ──
let wakeLoop = () => {};
let changedAt = 0;
let paintedAt = 0;
let paintCost = 20;
const touch = () => { changedAt = performance.now(); wakeLoop(); };
const later = (ms) => new Promise((done) => { setTimeout(done, ms); });
const sleep = (ms) => new Promise((done) => {
  const wake = () => { clearTimeout(timer); wakeLoop = () => {}; done(); };
  const timer = setTimeout(wake, ms);
  wakeLoop = wake;
});

/** Steps one tab; returns { busy, wait } for the loop. */
function step(entry) {
  if (entry.navigating) { entry.arrived = false; return { busy: true, wait: 60 }; } // a navigation steps its own tab
  nameFor(entry, hostOf(entry.tab.url()));
  if (entry.arrived) { entry.arrived = false; retryLink(entry); }
  try {
    const { inFlight, delayMs, events } = entry.tab.step();
    if (events.length) changedAt = performance.now();
    if (!inFlight) entry.loaded = entry.tab.url();
    const wait = Math.min(inFlight ? 120 : 1000, delayMs === null ? 1000 : Math.max(delayMs, 4));
    return { busy: Boolean(inFlight) || (delayMs !== null && delayMs < 250), wait };
  } catch (error) {
    log('step: ' + error.message);
    return { busy: false, wait: 500 };
  }
}

let doing = '';
/** Tells the page what begins, before it can block the worker: what stopped it is known then (ended.js). */
function at(what) { if (what !== doing) post('at', { doing: doing = what }); }

async function loop() {
  for (;;) {
    let wait = 1000;
    let busy = false;
    for (const entry of [...tabs]) {
      if (entry.asleep || entry.tab.isDisposed()) continue;
      if (entry.tab.isClosed()) { closeTab(entry, CLOSED.page()); continue; }
      at('page');
      const did = step(entry);
      signIns?.step(entry);
      busy ||= did.busy;
      wait = Math.min(wait, did.wait);
    }
    for (const opened of context.takeOpenedTabs()) {
      const from = tabs.find((item) => item.tab.id === opened.opener) ?? active;
      if (!makeRoom()) {
        if (from.driver === 'agent') closedTabs.say(from.chat, `The page wanted to open another tab, which did not open: ${MAX_TABS} tabs are open already. Close one and try again.`);
        opened.tab.dispose();
        continue;
      }
      sleepUntil(MAX_AWAKE);
      const entry = addTab(opened.tab, from === active);
      if (from.driver === 'agent') Object.assign(entry, { driver: 'agent', chat: from.chat, fresh: true });
      else Object.assign(entry, { mine: true, from, openedAt: Date.now() });
    }
    signIns?.sweep();
    const now = performance.now();
    const rest = Math.max(40, paintCost * 2);
    const recent = now - changedAt < 700;
    const late = active?.unpictured && now - active.picturedAt > PICTURE_MS; // the last change came too soon after a picture
    if (((busy || recent) && now - paintedAt >= (recent ? rest : Math.max(rest, 250))) || late) { at('draw'); await paint(); }
    if (recent) wait = Math.min(wait, rest);
    tell();
    at('');
    await sleep(wait);
    await turns.letIn();
  }
}

/** The engine paints one picture at a time. */
let painting = Promise.resolve();
/** `before` runs right before the picture is made; when it throws there is none. */
function render(entry, before) {
  const turn = painting.then(() => { before?.(); return entry.tab.render(view.width, view.height); });
  painting = turn.catch(() => {});
  return turn.then(({ width, height, rgba }) => new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), width, height));
}

// ── Small pictures of the tabs (picture.js), for the chat; client.js keeps them. ──
const PICTURE_MS = 1000;
/** Sends the picture of `entry`, just painted on `source`; at most one a second unless `now`. */
function picture(entry, source, now = false) {
  if (blank(addressOf(entry))) return undefined;
  entry.unpictured = !now && performance.now() - (entry.picturedAt ??= -Infinity) < PICTURE_MS;
  if (entry.unpictured) return undefined;
  entry.picturedAt = performance.now();
  if (entry.filled || holdsSecret(entry.tab)) { post('picture', { tab: entry.id, picture: '' }); return undefined; }
  return shrink(source).then((made) => post('picture', { tab: entry.id, picture: made }));
}
/** The same for a tab that does not show, or shows but was not painted since. */
async function pictureOf(entry) {
  if (entry.asleep || entry.tab.isDisposed()) return;
  try {
    const image = await render(entry);
    const whole = new OffscreenCanvas(image.width, image.height);
    whole.getContext('2d').putImageData(image, 0, 0);
    await picture(entry, whole, true);
  } catch (error) { log('picture: ' + error.message); }
}

async function paint() {
  if (!active || active.tab.isDisposed()) return;
  const entry = active;
  const began = performance.now();
  if (active.asleep) { paper.fillStyle = '#fff'; paper.fillRect(0, 0, canvas.width, canvas.height); paintedAt = began; return; }
  try {
    const image = await render(entry);
    if (canvas.width !== image.width || canvas.height !== image.height) Object.assign(canvas, { width: image.width, height: image.height });
    paper.putImageData(image, 0, 0);
    picture(entry, canvas)?.catch((error) => log('picture: ' + error.message));
  } catch (error) { log('paint: ' + error.message); }
  paintedAt = performance.now();
  paintCost = paintCost * 0.6 + (paintedAt - began) * 0.4;
}

let told = '';
function tell() {
  if (!active || active.tab.isDisposed()) return;
  tellKept();
  holdPointed();
  const { tab } = active;
  const state = {
    url: addressOf(active), title: active.kept?.title ?? tab.title(), unopened: Boolean(active.kept), problem: active.kept ? problemOf(active.kept.url, active) : null, back: tab.canGoBack(), forward: tab.canGoForward(),
    agent: active.driver === 'agent', control: control.shown(active),
    loading: active.navigating > 0 || browser.bridge.inFlightCount > 0,
    tabs: tabs.map((item) => ({ id: item.id, chat: item.chat, title: item.tab.isDisposed() ? '' : item.kept?.title || item.tab.title() || addressOf(item), active: item === active })),
  };
  const text = JSON.stringify(state);
  if (text === told) return;
  told = text;
  post('state', { state });
}

let toldKept = '';
function tellKept() {
  const list = toKeep(tabs, active, chatNow);
  const text = JSON.stringify(list);
  if (text === toldKept) return;
  toldKept = text;
  post('tabs', { tabs: list });
}

// ── Opening pages ──
async function travel(entry, run) {
  entry.stopper?.abort();
  const stopper = new AbortController();
  entry.stopper = stopper;
  entry.halted = null;
  entry.navigating++;
  touch();
  try {
    const result = await run({ waitUntil: 'load', timeoutMs: NAV_TIMEOUT, maxSteps: 1_000_000, maxIdleSteps: 1_000_000, signal: stopper.signal });
    if (entry.halted) return { ...closed(entry.halted), status: null };
    return { ok: result.ok, reason: result.reason, status: entry.tab.isDisposed() ? null : entry.tab.lastResponse()?.status ?? null };
  } finally {
    entry.navigating--;
    if (entry.stopper === stopper) entry.stopper = null;
    touch();
  }
}

// The browser gives its real name. A website that will not open under it gets one more try as
// Chrome, and that is remembered for the website. Never after "too many requests" or a robot check:
// another name must not be a way around those.
const asChrome = new Set();
const REFUSES = [401, 403, 406];
const ROBOT = /captcha|are you (a )?(human|robot)|not a robot|verify (that )?you|unusual traffic|automated (access|requests|queries)|checking your browser|just a moment/i;
const robotCheck = (tab) => ROBOT.test(tab.title() + ' ' + tab.text().slice(0, 5000));

function nameFor(entry, host) {
  if (!host || entry.host === host) return;
  entry.host = host;
  const chrome = asChrome.has(host);
  if (chrome === Boolean(entry.chrome)) return;
  entry.tab.setUserAgentOverride(chrome ? 'chrome' : undefined);
  entry.chrome = chrome;
}

/** The same for a page reached by a link: the engine opened it itself, so it is opened once more. */
function retryLink(entry) {
  const url = entry.tab.url();
  const visit = relay.visited(url);
  if (!visit || visit.method !== 'GET' || !REFUSES.includes(visit.status) || entry.retried === url || robotCheck(entry.tab)) return;
  void openPage(entry, url).catch((error) => log('open again: ' + error.message));
}

function openPage(entry, url) {
  if (entry.asleep) {
    sleepUntil(MAX_AWAKE);
    attach(entry, context.createTab());
  }
  return visiting(entry, () => visitPage(entry, url));
}

async function visitPage(entry, url) {
  const byAgent = entry.driver === 'agent';
  const host = hostOf(url);
  const open = async () => {
    entry.host = '';
    nameFor(entry, host);
    entry.opening = url.split('#')[0];
    const got = await travel(entry, (options) => entry.tab.navigate(url, options)).finally(() => { entry.opening = ''; });
    return { ...got, problem: got.ok ? '' : got.problem || relay.visited(url)?.problem || '' };
  };
  entry.retried = url;
  const first = await open();
  if (!host || asChrome.has(host) || entry.tab.isDisposed() || first.status === 429 || first.problem) return first;
  const empty = first.reason === 'timeout' && entry.tab.text().trim().length < 40;
  const refused = first.reason === 'navigation-failed' || REFUSES.includes(first.status) || empty;
  if (!refused || robotCheck(entry.tab) || (byAgent && control.holder(entry) === 'person')) return first;
  asChrome.add(host);
  const second = await open();
  if (!second.ok || second.status >= 400) asChrome.delete(host);
  entry.host = '';
  return second;
}

// ── The person's mouse, touch and keyboard ──
// The engine takes special keys as WebDriver codes; a plain name would be typed as text.
const KEYS = {
  Backspace: 0xE003, Tab: 0xE004, Enter: 0xE006, Shift: 0xE008, Control: 0xE009, Alt: 0xE00A, Escape: 0xE00C, ' ': 0xE00D,
  PageUp: 0xE00E, PageDown: 0xE00F, End: 0xE010, Home: 0xE011, ArrowLeft: 0xE012, ArrowUp: 0xE013, ArrowRight: 0xE014,
  ArrowDown: 0xE015, Delete: 0xE017, Meta: 0xE03D,
};
function send(entry, tag, val) {
  if (tag.startsWith('key-')) {
    const { key, modifiers = 0 } = val;
    if (!KEYS[key] && [...key].length > 1) return; // F5, CapsLock and the like mean nothing to a page here
    val = { key: KEYS[key] ? String.fromCharCode(KEYS[key]) : key, modifiers };
  }
  entry.tab.dispatchInput({ tag, val });
  touch();
}

/** The person acts in a tab themselves. While its agent is at work that takes control (control.js). */
let personAt = -Infinity;
function theirs(entry) {
  control.stepIn(entry, 'act');
  entry.driver = 'person';
  entry.mine = true;
  entry.used = Date.now();
  personAt = performance.now();
  return entry;
}

function input({ tag, val }) {
  const entry = active;
  if (!entry || entry.asleep || entry.tab.isDisposed()) return;
  const at = performance.now();
  if (['pointer-down', 'key-down', 'insert-text'].includes(tag)) theirs(entry);
  if (tag === 'wheel') control.stepIn(entry, 'scroll');
  if (tag === 'pointer-down') entry.lastPress = { x: val.x, y: val.y, hit: entry.tab.hitTest(val.x, val.y), at };
  if (tag === 'key-down') entry.lastPress = { key: val, at };
  const pass = () => agent.byPerson(entry, tag, () => send(entry, tag, val));
  if (signIns) signIns.person(entry, tag, val, pass); else pass();
}

/** Repeats the press a website asked about, now with Yes ready; only on the very same thing. */
async function answerYes({ tab, kind, message, text }) {
  const entry = tabs.find((item) => item.id === tab);
  const last = entry?.lastPress;
  const hit = last && !last.key ? entry.tab.hitTest(last.x, last.y) : null;
  if (!last || (!last.key && !(hit && last.hit && sameNode(hit, last.hit)))) throw new Error('The page changed. Press the button again.');
  entry.answer = { kind, message, text };
  if (last.key) for (const tag of ['key-down', 'key-up']) send(entry, tag, last.key);
  else for (const tag of ['pointer-move', 'pointer-down', 'pointer-up']) send(entry, tag, { x: last.x, y: last.y, button: 0 });
  await later(1500);
  entry.answer = null;
}

/** What is marked on the page, for copying; never from a password field. */
const SELECTION = `(() => { const e = document.activeElement;
  return e && /^(INPUT|TEXTAREA)$/.test(e.tagName) && e.type !== 'password' && e.selectionEnd > e.selectionStart
    ? e.value.slice(e.selectionStart, e.selectionEnd) : String(getSelection()); })()`;

const traverse = (by) => () => {
  const entry = theirs(active);
  return travel(entry, (options) => entry.tab.traverseHistory(by, options));
};

const control = createControl({ tabs: () => tabs });
/** Whether the person sees the browser now (overlay.js): then the agent's pointer takes its time. */
let onScreen = false;

/** The agent's tabs that closed without it. */
const closedTabs = createClosed();
const agent = createAgent({
  control,
  closed: closedTabs,
  /** Shows what the agent does in the tab the person looks at: { caption, box, spot, ripple } (overlay.js). */
  shows: (entry, what) => { if (entry === active) post('act', { what }); },
  /** Gives the person `ms` to follow that, where they can see it. */
  pace: (entry, ms) => later(onScreen && entry === active ? ms : 0),
  watched: (entry) => onScreen && entry === active,
  tabs: () => tabs,
  newTab: () => createTab(false),
  closeTab: (entry) => closeTab(entry),
  // Another chat working in the background does not take the picture away, nor does the agent from a person who has control.
  show: (entry) => { if ((!chatNow || chatNow === entry.chat) && !control.holds(active)) active = entry; touch(); },
  open: openPage,
  send,
  answerYes,
  /** A picture of the tab for the agent, on screen or not. `covers()` says what to cover, or throws. */
  photograph: (entry, covers) => photographed(async (before) => {
    let wide;
    const image = await render(entry, () => { before(); wide = view.width; });
    return { image, scale: image.width / wide };
  }, covers),
  inFlight: (entry) => browser.bridge.inFlightFor(entry.tab.owner()),
  robotCheck,
  asksSecret,
  view: () => view,
  personAt: () => personAt,
  personProblem: problemOf,
  stopped,
});

// The person points at something: the agent does not take the picture away meanwhile.
const pointing = createPointing({ agent, active: () => active, touched: () => { personAt = performance.now(); } });

/** A tab that must stay as it is: a call needs it, or the person has control of it. */
const needed = (entry) => agent.busy(entry) || control.holds(entry);

/** Point is on: it holds the tab of what was chosen, until then the one that shows. */
let pointsAt = false;
function holdPointed() {
  const held = pointsAt ? pointing.chosen() ?? active : null;
  for (const entry of tabs) entry.pointing = entry === held;
}

/** Opens the tab that shows when it only waited for that; one that broke the browser waits for the person. */
function wakeActive() {
  if (active.kept?.ok && !problemOf(active.kept.url, active)) void wake(active).catch((error) => log('open again: ' + error.message));
}

/** Opens what the person asked for in the tab `into()` gives, when they may go there. */
function openFor(url, into) {
  const problem = problemOf(url, active);
  return problem ? closed(problem) : openPage(theirs(into()), url);
}
const emptyTab = () => {
  if (active.navigating || !blank(addressOf(active))) commands.newTab();
  return active;
};

const commands = {
  agent: async (args) => {
    const got = await agent.run(args);
    const its = lastUsed(tabs, args.call.session);
    if (its && its !== active) void pictureOf(its);
    if (its && !its.asleep && args.call.args.action === 'read' && got.output) signIns?.read(its);
    return got;
  },
  /** New pictures of the tabs of one chat; the sleeping ones keep theirs. */
  pictures: async ({ chat }) => { for (const entry of tabs.filter((item) => item.chat === chat)) await pictureOf(entry); },
  /** Resolves with what keeps the agent out of the tab, '' for nothing; waits `ms` at most for that. */
  async freed({ tab, ms }) {
    const held = () => { const entry = tabs.find(({ id }) => id === tab); return entry ? control.holder(entry) : ''; };
    for (const until = performance.now() + ms; held() && performance.now() < until;) await later(100);
    return held();
  },
  takeOver: () => { theirs(active); touch(); },
  /** Gives the tab `id`, or the one that shows, back to the agent. */
  handBack: ({ id } = {}) => { const entry = id ? tabs.find((item) => item.id === id) : active; if (entry) control.back(entry); touch(); },
  runs: ({ chats }) => { control.runs(chats); touch(); },
  sent: ({ chat }) => { control.sent(chat); touch(); },
  heard: ({ chat, message }) => { control.heard(chat, message); touch(); },
  screen: ({ on }) => { onScreen = on; },
  pointing: ({ on }) => { pointsAt = on; holdPointed(); touch(); },
  point: pointing.point,
  pick: (at) => { const got = pointing.pick(at); holdPointed(); return got; },
  picked: pointing.picked,
  unpick: pointing.drop,
  find: pointing.find,
  open: ({ url }) => openFor(url, () => active),
  // A link: shows its tab, or opens the address.
  visit: ({ url, chat, tab }) => {
    const there = linked(tabs, { url, chat, tab });
    if (there) return commands.tab(there);
    return openFor(url, emptyTab);
  },
  /** Where the person may go now: read again by the page (view.js). */
  rules: (next) => { ({ rules } = next); signIns?.changed(); touch(); wakeActive(); },
  /** The person's answer to the card that offers to save a sign-in: { id, yes }. */
  signIn: (answer) => signIns?.answer(answer),
  hidden: () => signIns?.hidden(),
  /** The person went to another chat: its tabs come forward, when it has any. */
  chat: ({ id }) => {
    if (id === chatNow) return { ok: true };
    chatNow = id;
    const its = id && active.chat !== id && lastUsed(tabs, id);
    if (!its) return { ok: true };
    active = its;
    touch();
    wakeActive(); // one whose site is allowed in that chat only opens once its rules are here
    return { ok: true };
  },
  /** Shows the tabs of one chat, or ('') the person's own. */
  group: ({ chat }) => commands.tab(lastUsed(tabs, chat) || active),
  back: traverse(-1),
  forward: traverse(1),
  reload: () => { const entry = theirs(active); return entry.kept ? wake(entry) : travel(entry, (options) => entry.tab.reload(options)); },
  stop: () => { active.stopper?.abort(); active.tab.stopLoading(); touch(); },
  answerYes,
  tab: ({ id }) => {
    active = tabs.find((item) => item.id === id) || active;
    active.used = Date.now();
    personAt = performance.now();
    touch();
    return active.kept ? wake(active) : { ok: true };
  },
  newTab: ({ url } = {}) => { if (url) return openFor(url, emptyTab); theirs(createTab(true)); return true; },
  closeTab: ({ id }) => {
    const entry = tabs.find((item) => item.id === id);
    if (!entry) return { ok: true };
    const shown = entry === active;
    closeTab(entry, CLOSED.person());
    return shown && active.kept ? wake(active) : { ok: true };
  },
  size: (size) => { view = size; for (const { tab } of tabs) fit(tab); touch(); },
  save: () => ({ asChrome: [...asChrome], storage: context.exportStorageState(), ...(signIns ? { signIns: signIns.keeps() } : {}) }),
  file: ({ id }) => {
    const file = files.find((item) => item.id === id);
    if (!file) throw new Error('This file is no longer kept. Download it again.');
    return { name: file.name, bytes: file.bytes };
  },
  selection: () => {
    const got = active.tab.evaluate(SELECTION, { timeoutMs: 500 });
    return typeof got === 'string' ? got.slice(0, 1e6) : '';
  },
  /** needs.js: every address asked for since the start. */
  asked: () => [...asked ?? []],
  ping: () => true,
};

self.onmessage = async ({ data }) => {
  if (data.type === 'start') {
    try { await start(data); } catch (error) { post('failed', { text: error?.message || String(error) }); }
    return;
  }
  if (data.type === 'token') { asking.shift()?.(data.token); return; }
  if (data.type === 'input') {
    try { input(data); } catch (error) { log('input: ' + error.message); }
    return;
  }
  try {
    post('done', { id: data.id, value: await commands[data.name](data.args || {}) });
  } catch (error) {
    post('done', { id: data.id, error: error?.message || String(error) });
  }
};
