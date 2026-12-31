// The browser itself (docs/browser-page.md): the tinybrowser engine in a worker, so a heavy website
// never freezes the app around it. client.js starts it and passes messages both ways; the picture
// goes straight onto the page's canvas.
import { createTinyBrowser, instantiate } from '../../../vendor/tinybrowser/engine.js';
import { createRelay, hostOf } from './relay.js';
import { fileName, handOver, HAND_OVER, KEEP_DOWNLOADS } from './files.js';

const ENGINE = '/api/v3/browser/page/engine/';
const WASM = ['tinybrowser.core.wasm', 'tinybrowser.core2.wasm', 'tinybrowser.core3.wasm'];
const FONTS = ['inter', 'inter-ext', 'inter-cyrillic', 'inter-greek', 'symbols'];
const NAV_TIMEOUT = 30_000;
const MAX_TABS = 8;
const MAX_FILES = 20;
const MAX_FILE_BYTES = 100e6;

const post = (type, data = {}) => self.postMessage({ type, ...data });
const log = (text) => post('log', { text });

let browser;
let context;
let relay;
let canvas;
let paper;
let view = { width: 800, height: 600, scale: 1 };
let tabs = [];
let active = null;

// ── Files a website offers: the page stays, the file waits here until the person saves it. ──
const files = [];
let nextFile = 1;
function keepFile(name, bytes, url) {
  const file = { id: nextFile++, name, size: bytes.length, site: hostOf(url) };
  files.push({ ...file, bytes });
  while (files.length > MAX_FILES || files.reduce((sum, item) => sum + item.bytes.length, 0) > MAX_FILE_BYTES) files.shift();
  post('file', { file });
}

async function load(name) {
  const answer = await fetch(ENGINE + name);
  if (answer.ok) return answer;
  const { error } = await answer.json().catch(() => ({}));
  throw new Error(error || 'The browser could not be loaded.');
}

async function start(message) {
  canvas = message.canvas;
  paper = canvas.getContext('2d', { alpha: false });
  view = message.view;
  const [modules, fonts] = await Promise.all([
    Promise.all(WASM.map(async (name) => [name, await WebAssembly.compileStreaming(load(name))])),
    Promise.all(FONTS.map(async (name) => new Uint8Array(await (await load(name + '.woff2')).arrayBuffer()))),
  ]);
  relay = createRelay({
    agent: message.agent,
    log,
    onRefused: () => post('refused'),
    onVisit: (url, headers, bytes) => {
      const name = fileName(url, headers);
      if (name) keepFile(name, bytes, url);
      return Boolean(name);
    },
  });
  browser = await createTinyBrowser({
    instantiate,
    module: { modules: Object.fromEntries(modules) },
    fetch: relay.fetch,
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
  addTab(context.createTab());
  post('ready');
  loop().catch((error) => post('broken', { text: error?.message || String(error) }));
}

// ── Tabs ──
let nextTab = 1;
function addTab(tab) {
  const main = tab.frames().find((frame) => frame.parent === undefined)?.id ?? 0n;
  const entry = { id: nextTab++, tab, navigating: 0 };
  tab.addBinding(HAND_OVER);
  tab.addPreloadScript(KEEP_DOWNLOADS);
  tab.setEventListener(({ frame, event }) => {
    if (event.tag === 'binding' && event.val[0] === HAND_OVER) {
      const file = handOver(event.val[1]);
      if (file) keepFile(file.name, file.bytes, tab.url());
    }
    if (event.tag === 'navigated' && frame === main) entry.arrived = true;
  });
  tab.setPromptHandler((prompt) => answerPrompt(entry, prompt));
  fit(tab);
  tabs.push(entry);
  active = entry;
  touch();
  return entry;
}

function fit(tab) {
  tab.setViewport(view.width, view.height);
  tab.setDeviceScaleFactor(view.scale);
}

function closeTab(entry) {
  tabs = tabs.filter((item) => item !== entry);
  if (!entry.tab.isDisposed()) entry.tab.dispose();
  if (active === entry) active = tabs.at(-1) || addTab(context.createTab());
  touch();
}

/**
 * A website's "Are you sure?" must be answered at once, so it gets No. If the person agrees, the
 * same press is repeated (`answerYes`) and gets Yes.
 */
function answerPrompt(entry, { kind, message, defaultValue }) {
  message = String(message).slice(0, 500);
  if (kind === 'alert') {
    post('dialog', { tab: entry.id, kind, message });
    return { tag: 'accepted' };
  }
  const ready = entry.answer;
  if (ready?.kind === kind && ready.message === message) {
    entry.answer = null;
    return { tag: 'accepted', ...(kind === 'prompt' ? { val: ready.text ?? '' } : {}) };
  }
  const again = Boolean(entry.lastPress) && performance.now() - entry.lastPress.at < 2000;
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
    const wait = Math.min(inFlight ? 120 : 1000, delayMs === null ? 1000 : Math.max(delayMs, 4));
    return { busy: Boolean(inFlight) || (delayMs !== null && delayMs < 250), wait };
  } catch (error) {
    log('step: ' + error.message);
    return { busy: false, wait: 500 };
  }
}

async function loop() {
  for (;;) {
    let wait = 1000;
    let busy = false;
    for (const entry of [...tabs]) {
      if (entry.tab.isDisposed()) continue;
      if (entry.tab.isClosed()) { closeTab(entry); continue; }
      const did = step(entry);
      busy ||= did.busy;
      wait = Math.min(wait, did.wait);
    }
    for (const opened of context.takeOpenedTabs()) {
      if (tabs.length < MAX_TABS) addTab(opened.tab); else opened.tab.dispose();
    }
    const now = performance.now();
    const rest = Math.max(40, paintCost * 2);
    const recent = now - changedAt < 700;
    if ((busy || recent) && now - paintedAt >= (recent ? rest : Math.max(rest, 250))) await paint();
    if (recent) wait = Math.min(wait, rest);
    tell();
    await sleep(wait);
  }
}

async function paint() {
  if (!active || active.tab.isDisposed()) return;
  const began = performance.now();
  try {
    const { width, height, rgba } = await active.tab.render(view.width, view.height);
    if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
    paper.putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), width, height), 0, 0);
  } catch (error) { log('paint: ' + error.message); }
  paintedAt = performance.now();
  paintCost = paintCost * 0.6 + (paintedAt - began) * 0.4;
}

let told = '';
function tell() {
  if (!active || active.tab.isDisposed()) return;
  const { tab } = active;
  const state = {
    url: tab.url(), title: tab.title(), back: tab.canGoBack(), forward: tab.canGoForward(),
    loading: active.navigating > 0 || browser.bridge.inFlightCount > 0,
    tabs: tabs.map((item) => ({ id: item.id, title: item.tab.isDisposed() ? '' : item.tab.title() || item.tab.url(), active: item === active })),
  };
  const text = JSON.stringify(state);
  if (text === told) return;
  told = text;
  post('state', { state });
}

// ── Opening pages ──
async function travel(entry, run) {
  entry.stopper?.abort();
  const stopper = new AbortController();
  entry.stopper = stopper;
  entry.navigating++;
  touch();
  try {
    const result = await run({ waitUntil: 'load', timeoutMs: NAV_TIMEOUT, maxSteps: 1_000_000, maxIdleSteps: 1_000_000, signal: stopper.signal });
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

async function openPage(entry, url) {
  const host = hostOf(url);
  const open = async () => {
    entry.host = '';
    nameFor(entry, host);
    const got = await travel(entry, (options) => entry.tab.navigate(url, options));
    return { ...got, problem: got.ok ? '' : relay.visited(url)?.problem || '' };
  };
  entry.retried = url;
  const first = await open();
  if (!host || asChrome.has(host) || entry.tab.isDisposed() || first.status === 429 || first.problem) return first;
  const empty = first.reason === 'timeout' && entry.tab.text().trim().length < 40;
  const refused = first.reason === 'navigation-failed' || REFUSES.includes(first.status) || empty;
  if (!refused || robotCheck(entry.tab)) return first;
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

function input({ tag, val }) {
  const entry = active;
  if (!entry || entry.tab.isDisposed()) return;
  const at = performance.now();
  if (tag === 'pointer-down') entry.lastPress = { x: val.x, y: val.y, hit: entry.tab.hitTest(val.x, val.y), at };
  if (tag === 'key-down') entry.lastPress = { key: val, at };
  send(entry, tag, val);
}

const sameNode = (a, b) => a.node === b.node && a.frame === b.frame && a.documentGeneration === b.documentGeneration;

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
  const entry = active;
  return travel(entry, (options) => entry.tab.traverseHistory(by, options));
};

const commands = {
  open: ({ url }) => openPage(active, url),
  back: traverse(-1),
  forward: traverse(1),
  reload: () => { const entry = active; return travel(entry, (options) => entry.tab.reload(options)); },
  stop: () => { active.stopper?.abort(); active.tab.stopLoading(); touch(); },
  answerYes,
  tab: ({ id }) => { active = tabs.find((item) => item.id === id) || active; touch(); },
  newTab: () => {
    if (tabs.length >= MAX_TABS) throw new Error(`Up to ${MAX_TABS} tabs can be open.`);
    addTab(context.createTab());
  },
  closeTab: ({ id }) => { const entry = tabs.find((item) => item.id === id); if (entry) closeTab(entry); },
  size: (size) => { view = size; for (const { tab } of tabs) fit(tab); touch(); },
  save: () => ({ asChrome: [...asChrome], storage: context.exportStorageState() }),
  file: ({ id }) => {
    const file = files.find((item) => item.id === id);
    if (!file) throw new Error('This file is no longer kept. Download it again.');
    return { name: file.name, bytes: file.bytes };
  },
  selection: () => {
    const got = active.tab.evaluate(SELECTION, { timeoutMs: 500 });
    return typeof got === 'string' ? got.slice(0, 1e6) : '';
  },
  ping: () => true,
};

self.onmessage = async ({ data }) => {
  if (data.type === 'start') {
    try { await start(data); } catch (error) { post('failed', { text: error?.message || String(error) }); }
    return;
  }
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
