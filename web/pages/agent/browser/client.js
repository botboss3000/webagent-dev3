// Starts, watches and stops the browser's worker (worker.js) and keeps its cookies on this device.
import { door } from './door.js';
import { endedText } from './ended.js';
import { forget, forgetAll, keep, readKept } from './store.js';

const HANG_MS = 20_000;
const CHECK_MS = 2000;
const KEEP_MS = 5000;
const PICTURES_MS = 10_000;
/** How long the tabs of an app window that never came back are kept. */
const WINDOW_MS = 30 * 24 * 3600_000;

/**
 * This window of the app: { id, from }. It stays the same over a reload. A copy of a window starts
 * with the same id in its storage, but the lock on it is taken: it gets its own, and the tabs `from` the other.
 */
let known = null;
const thisWindow = () => (known ??= (async () => {
  const KEY = 'agent-browser-window';
  let from = '';
  try { from = sessionStorage.getItem(KEY) || ''; } catch { /* nothing is kept here */ }
  const hold = (id) => new Promise((done) => {
    if (!navigator.locks) { done(true); return; }
    navigator.locks.request(`${KEY} ${id}`, { ifAvailable: true }, (lock) => { done(Boolean(lock)); return lock && new Promise(() => {}); }).catch(() => done(true));
  });
  if (from && await hold(from)) return { id: from, from };
  const id = crypto.randomUUID();
  await hold(id);
  try { sessionStorage.setItem(KEY, id); } catch { /* the next start is a new window */ }
  return { id, from };
})());

const tabsId = (id, ...of) => JSON.stringify([...JSON.parse(id), 'open page', ...of]);
/** The tabs this window has kept of the browser `id`, also when it does not run. */
export async function readTabs(id) {
  const { id: here, from } = await thisWindow();
  await forgetAll(tabsId(id).slice(0, -1) + ',', Date.now() - WINDOW_MS);
  const own = await readKept(tabsId(id, here));
  if (Array.isArray(own)) return own;
  const tabs = (from && from !== here ? await readKept(tabsId(id, from)) : undefined) ?? await readKept(tabsId(id));
  // Another window's tabs: what the person has control of there is not given back here.
  return Array.isArray(tabs) ? tabs.map(({ control, ...tab }) => tab) : [];
}

/**
 * One running browser. `id` names the person and the agent, `agent` the agent, `view()` gives the
 * size of the picture and `rules()` reads where the person may go (sites.js), before anything opens. The open tabs are kept too, with a small picture of each, encrypted like the cookies, for each app window. Events: `canvas`, then `ready` or `failed`; `state`, `tabs`, `file`, `dialog`,
 * `refused`, `stopped`, `outdated`, `sign-ins` and `log` from the worker; `crashed` when it had to be ended and starts again, with `text` that says why (ended.js).
 */
export class BrowserClient extends EventTarget {
  #options;
  #worker = null;
  #calls = new Map();
  #next = 1;
  #watch = 0;
  #keeping = 0;
  #saved;
  #tabs;
  /** Tab → its small picture. */
  #pictures = new Map();
  #picturing = 0;
  #writing = Promise.resolve();
  #ready = false;
  #closing = false;
  /** What the worker last said it began, and when: a blocked worker can not say it afterwards. */
  #at = { doing: '', from: 0 };

  constructor(options) {
    super();
    this.#options = options;
    this.onHide = () => { if (document.hidden) { void this.save(); this.#keepPictures(); this.call('hidden').catch(() => {}); } };
    document.addEventListener('visibilitychange', this.onHide);
  }

  #say(type, detail = {}) { this.dispatchEvent(new CustomEvent(type, { detail })); }

  /** After a website broke it, `reopen` is false: the tabs come back, and none opens by itself. */
  async start({ reopen = true } = {}) {
    this.#end('restarted');
    const canvas = document.createElement('canvas');
    const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
    this.#worker = worker;
    this.#say('canvas', { canvas });
    let rules;
    try { rules = await this.#options.rules(); } catch (error) {
      if (worker === this.#worker) { this.#end('failed'); this.#say('failed', { text: error.message }); }
      return;
    }
    this.#saved ??= await readKept(this.#options.id);
    const tabs = this.#tabs ?? await readTabs(this.#options.id);
    const { website } = door();
    const token = website ? await door().token() : '';
    if (worker !== this.#worker || this.#closing) return;
    if (!this.#tabs) for (const { id, picture } of tabs) if (picture) this.#pictures.set(id, picture);
    this.#tabs = tabs.map(({ picture, ...tab }) => tab);
    worker.onmessage = ({ data }) => {
      if (worker !== this.#worker) return;
      if (data.type === 'at') { this.#at = { doing: data.doing, from: Date.now() }; return; }
      if (data.type === 'done') return this.#answered(data);
      if (data.type === 'token') { void this.#renew(worker, data.used); return; }
      if (data.type === 'ready') { this.#ready = true; this.#guard(); }
      if (data.type === 'state' && !data.state.loading) this.#keepSoon();
      if (data.type === 'tabs') { this.#tabs = data.tabs; void this.#keepTabs(); this.#say('tabs'); return; }
      if (data.type === 'picture') { this.#pictured(data); return; }
      if (data.type === 'broken') return this.#crashed({ how: 'engine', text: data.text });
      if (data.type === 'failed') this.#end('failed');
      this.#say(data.type, data);
    };
    worker.onerror = (event) => {
      event.preventDefault?.();
      if (worker !== this.#worker) return;
      // One that never got ready would only fail the same way again.
      if (this.#ready) this.#crashed({ how: 'worker', text: event.message });
      else { this.#end('failed'); this.#say('failed', { text: 'The browser could not start on this device.' }); }
    };
    const screen = canvas.transferControlToOffscreen();
    worker.postMessage({ type: 'start', canvas: screen, view: this.#options.view(), agent: this.#options.agent, user: JSON.parse(this.#options.id)[0], website, token, rules, saved: this.#saved, tabs: this.#tabs, reopen }, [screen]);
  }

  /** The worker's sign-in was refused: it gets the renewed one, but not once this browser is being closed. */
  async #renew(worker, used) {
    const token = await door().token(used).catch(() => '');
    if (worker === this.#worker) worker.postMessage({ type: 'token', token: this.#closing ? '' : token });
  }

  #answered({ id, value, error }) {
    const call = this.#calls.get(id);
    this.#calls.delete(id);
    if (error === undefined) call?.done(value); else call?.fail(new Error(error));
  }

  /** Runs one of the worker's commands. */
  call(name, args) {
    if (!this.#ready) return Promise.reject(new Error('The browser is still starting.'));
    return new Promise((done, fail) => {
      const id = this.#next++;
      this.#calls.set(id, { done, fail });
      this.#worker.postMessage({ id, name, args });
    });
  }

  input(tag, val) { if (this.#ready) this.#worker.postMessage({ type: 'input', tag, val }); }

  /** Keeps cookies and website data, so neither a restart nor a reload signs the person out. */
  async save() {
    clearTimeout(this.#keeping);
    this.#keeping = 0;
    if (!this.#ready) return;
    try { this.#saved = await this.call('save'); } catch { return; }
    await keep(this.#options.id, this.#saved);
  }

  // Each app window has its own tabs. The ones kept without a window are those of the window that
  // changed last: a new window starts with them.
  #tabsId(...of) { return tabsId(this.#options.id, ...of); }
  /** The open tabs as they are kept, each with its `picture` when there is one. */
  tabs() { return this.#tabs && this.#tabs.map((tab) => ({ ...tab, picture: this.#pictures.get(tab.id) || '' })); }
  #pictured({ tab, picture }) {
    if (this.#pictures.get(tab) === picture) return;
    this.#pictures.set(tab, picture);
    this.#say('tabs');
    this.#picturing ||= setTimeout(() => this.#keepPictures(), PICTURES_MS);
  }
  // Only this window's: a page that moves by itself does not make it the window that changed last.
  #keepPictures() {
    if (!this.#picturing) return;
    clearTimeout(this.#picturing);
    this.#picturing = 0;
    this.#writing = this.#writing.then(async () => keep(this.#tabsId((await thisWindow()).id), this.tabs()));
  }
  #keepTabs() {
    this.#writing = this.#writing.then(async () => {
      const { id } = await thisWindow();
      const open = new Set(this.#tabs.map((tab) => tab.id));
      for (const tab of this.#pictures.keys()) if (!open.has(tab)) this.#pictures.delete(tab);
      const tabs = this.tabs();
      await keep(this.#tabsId(id), tabs); // also none: this window has closed them
      await (tabs.length ? keep(this.#tabsId(), tabs) : forget(this.#tabsId()));
    });
    return this.#writing;
  }

  #keepSoon() { this.#keeping ||= setTimeout(() => void this.save(), KEEP_MS); }

  /** Starts again with no tabs, cookies, sign-ins or website data. */
  async clear() {
    this.#end('cleared');
    this.#saved = {};
    this.#tabs = [];
    this.#pictures.clear();
    this.#say('tabs');
    await this.#writing;
    await forgetAll(this.#tabsId().slice(0, -1));
    await this.#keepTabs();
    await forget(this.#options.id);
    await this.start();
  }

  /** A website stuck in its own script blocks the worker: after 20 seconds it is ended and starts again. */
  #guard() {
    let asked = 0;
    let last = Date.now();
    this.#watch = setInterval(async () => {
      // A phone or a hidden tab can be put to sleep whole; that is not the website's fault.
      const now = Date.now();
      const slept = now - last > 3 * CHECK_MS;
      last = now;
      if (asked) {
        if (document.hidden || slept) asked = now;
        // One that began something else since then is not stuck, only slow.
        const since = Math.max(asked, this.#at.from);
        if (now - since > HANG_MS) this.#crashed({ how: 'stuck', ms: now - since, doing: this.#at.doing, since: now - this.#at.from });
        return;
      }
      asked = now;
      try { await this.call('ping'); } catch { /* it is starting again */ }
      asked = 0;
    }, CHECK_MS);
  }

  #crashed(why) {
    const text = endedText(why);
    console.warn('[browser] restarted', why);
    this.#end(text, true);
    this.#say('crashed', { text });
    void this.start({ reopen: false });
  }

  #end(reason, restarted = false) {
    clearInterval(this.#watch);
    clearTimeout(this.#keeping);
    this.#keeping = 0;
    this.#ready = false;
    this.#at = { doing: '', from: 0 };
    this.#worker?.terminate();
    this.#worker = null;
    for (const call of this.#calls.values()) call.fail(Object.assign(new Error(reason), { restarted }));
    this.#calls.clear();
  }

  /** Keeps what is there and stops for good. */
  async close() {
    this.#closing = true;
    document.removeEventListener('visibilitychange', this.onHide);
    // A blocked worker does not answer; what was kept last stays.
    await Promise.race([this.save(), new Promise((done) => { setTimeout(done, 1500); })]);
    this.#keepPictures();
    await this.#writing;
    this.#end('closed');
  }
}
