// Starts, watches and stops the browser's worker (worker.js) and keeps its cookies on this device.
import { forget, keep, readKept } from './store.js';

const HANG_MS = 20_000;
const CHECK_MS = 2000;
const KEEP_MS = 5000;

/**
 * One running browser. `id` names the person and the agent, `agent` the agent and `view()` gives the
 * size of the picture. Events: `canvas`, then `ready` or `failed`; `state`, `file`, `dialog`,
 * `refused` and `log` from the worker; `crashed` when a website blocked it and it starts again.
 */
export class BrowserClient extends EventTarget {
  #options;
  #worker = null;
  #calls = new Map();
  #next = 1;
  #watch = 0;
  #keeping = 0;
  #saved;
  #ready = false;

  constructor(options) {
    super();
    this.#options = options;
    this.onHide = () => { if (document.hidden) void this.save(); };
    document.addEventListener('visibilitychange', this.onHide);
  }

  #say(type, detail = {}) { this.dispatchEvent(new CustomEvent(type, { detail })); }

  async start() {
    this.#end('restarted');
    const canvas = document.createElement('canvas');
    const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
    this.#worker = worker;
    this.#say('canvas', { canvas });
    this.#saved ??= await readKept(this.#options.id);
    if (worker !== this.#worker) return;
    worker.onmessage = ({ data }) => {
      if (worker !== this.#worker) return;
      if (data.type === 'done') return this.#answered(data);
      if (data.type === 'ready') { this.#ready = true; this.#guard(); }
      if (data.type === 'state' && !data.state.loading) this.#keepSoon();
      if (data.type === 'broken') return this.#crashed();
      if (data.type === 'failed') this.#end('failed');
      this.#say(data.type, data);
    };
    worker.onerror = (event) => {
      event.preventDefault?.();
      if (worker !== this.#worker) return;
      // One that never got ready would only fail the same way again.
      if (this.#ready) this.#crashed();
      else { this.#end('failed'); this.#say('failed', { text: 'The browser could not start on this device.' }); }
    };
    const screen = canvas.transferControlToOffscreen();
    worker.postMessage({ type: 'start', canvas: screen, view: this.#options.view(), agent: this.#options.agent, saved: this.#saved }, [screen]);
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

  #keepSoon() { this.#keeping ||= setTimeout(() => void this.save(), KEEP_MS); }

  /** Starts again with no cookies, sign-ins or website data. */
  async clear() {
    this.#end('cleared');
    this.#saved = {};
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
        else if (now - asked > HANG_MS) this.#crashed();
        return;
      }
      asked = now;
      try { await this.call('ping'); } catch { /* it is starting again */ }
      asked = 0;
    }, CHECK_MS);
  }

  #crashed() {
    this.#say('crashed');
    void this.start();
  }

  #end(reason) {
    clearInterval(this.#watch);
    clearTimeout(this.#keeping);
    this.#keeping = 0;
    this.#ready = false;
    this.#worker?.terminate();
    this.#worker = null;
    for (const call of this.#calls.values()) call.fail(new Error(reason));
    this.#calls.clear();
  }

  /** Keeps what is there and stops for good. */
  async close() {
    document.removeEventListener('visibilitychange', this.onHide);
    // A blocked worker does not answer; what was kept last stays.
    await Promise.race([this.save(), new Promise((done) => { setTimeout(done, 1500); })]);
    this.#end('closed');
  }
}
