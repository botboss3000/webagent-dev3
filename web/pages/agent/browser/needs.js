// Finds out which other addresses a site asks for (docs/browser-visitors.md): opens it once in a browser of its
// own on this page, without the cookies or tabs of the person's browser, so it sees what a visitor would.
import { NOWHERE } from './sites.js';

const START_MS = 40_000;
/** A page is done once it asked for nothing new for this long, and after a while in any case. */
const QUIET_MS = 4000;
const MOST_MS = 20_000;
const later = (ms) => new Promise((done) => { setTimeout(done, ms); });
const PROBLEMS = {
  not_allowed: 'This site is not saved as an allowed site yet. Save first, then check it.',
  blocked: 'This site is blocked, so it was not opened.',
  dns: 'There is no website at this address.',
  limit: 'Too much was loaded in a short time. Try again in a minute.',
};

/** Every host that `site` asked for when it was opened with the agent; fails with a text for the person. */
export async function findNeeds({ agent, site, blocked = [], signal }) {
  const canvas = document.createElement('canvas');
  const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
  const calls = new Map();
  let next = 1;
  let over = () => {};
  const ended = new Promise((_, fail) => { over = (text) => fail(new Error(text)); });
  ended.catch(() => {});
  const stop = () => over('Stopped.');
  signal?.addEventListener('abort', stop);
  const call = (name, args) => Promise.race([ended, new Promise((done, fail) => {
    const id = next++;
    calls.set(id, { done, fail });
    worker.postMessage({ id, name, args });
  })]);
  try {
    const ready = new Promise((done) => {
      worker.onmessage = ({ data }) => {
        if (data.type === 'ready') done();
        if (data.type === 'failed') over(data.text || 'The browser could not start on this device.');
        if (data.type === 'broken') over('The site stopped the browser. Try again.');
        if (data.type === 'refused') over('You have no browser with this agent. Save “Browser page” as its browser first.');
        if (data.type !== 'done') return;
        const its = calls.get(data.id);
        calls.delete(data.id);
        if (data.error === undefined) its?.done(data.value); else its?.fail(new Error(data.error));
      };
    });
    worker.onerror = (event) => { event.preventDefault?.(); over('The browser could not start on this device.'); };
    const screen = canvas.transferControlToOffscreen();
    // Tall, so that pictures further down are asked for too.
    worker.postMessage({ type: 'start', needs: true, canvas: screen, view: { width: 1280, height: 3000, scale: 1 }, agent, website: false, token: '', rules: { ...NOWHERE, sites: [site], blocked }, tabs: [], reopen: false }, [screen]);
    const late = setTimeout(() => over('The browser took too long to start. Try again.'), START_MS);
    try { await Promise.race([ready, ended]); } finally { clearTimeout(late); }
    const until = setTimeout(() => over('The site took too long. Try again.'), START_MS + MOST_MS);
    try {
      const got = await call('open', { url: 'https://' + site });
      const problem = got.problem?.reason ?? got.problem;
      if (problem) throw new Error(PROBLEMS[problem] || 'The site could not be opened. Try again later.');
      const began = Date.now();
      let asked = [];
      let changed = began;
      while (Date.now() - changed < QUIET_MS && Date.now() - began < MOST_MS) {
        await Promise.race([later(500), ended]);
        const now = await call('asked');
        if (now.length !== asked.length) changed = Date.now();
        asked = now;
      }
      if (!asked.length) throw new Error('The site could not be opened. Try again later.');
      return asked;
    } finally { clearTimeout(until); }
  } finally {
    signal?.removeEventListener('abort', stop);
    worker.terminate();
  }
}
