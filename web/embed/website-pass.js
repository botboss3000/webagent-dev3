// Signing in to the chat with the account of the website it stands on (docs/website-sign-in.md). The website's own
// server makes a short signed pass for the person signed in there; the loader fetches it from the page and hands it
// over here. Passes travel beside the loader's commands, never through them: a command that waits for a fresh pass
// would otherwise wait for one queued behind itself, and commands stay in memory.

const ASK_MS = 12000;
// A pass gives access for a while only; a new one is asked for when a tenth of that time is left.
const RENEW_AT = 0.9;
const AGAIN_MS = [10000, 30000, 60000, 120000, 300000];

/** What is said to a person whose sign-in on the website did not arrive here; no guest takes their place. */
export const NOT_CONFIRMED = 'Your sign-in on this website could not be confirmed here. Try again in a moment.';
export const SIGN_IN_THERE = 'Sign in on this website to use your account here.';

/**
 * `on`: the agent's owner has switched it on. `post(type, data)` sends to the loader. `enter(pass)` gives the pass to
 * the server and answers with the credential. `shown()` is the user ID of the person whose chat is on screen, or ''.
 * `arrived(value, same)` shows the chat of the person; `same` when it is on screen already. `clear(last)` forgets all
 * this browser keeps of the chat and of person `last`, and `restart(last)` ends the credential, clears the same and loads the chat again with nobody.
 * `hide(hidden)` takes the chat off the screen, and back. `renew()` runs attempt() as the chat's one sign-in under way.
 */
export function createWebsitePass({ on, key, post, enter, shown, arrived, clear, restart, hide, renew, store = () => localStorage, askFor = ASK_MS }) {
  const waiting = new Map();
  // Whose chat this browser has, by their ID in the app: the next person on a shared computer is another one.
  const read = () => { try { return store().getItem(key) || ''; } catch { return ''; } };
  const keep = (id) => { try { if (id) store().setItem(key, id); else store().removeItem(key); } catch { /* storage blocked: this page only */ } };
  // The person on this page came with a pass.
  let here = '';
  let timer = null;
  let failed = 0;
  let leaving = false;
  // The website says somebody signed in, and no pass has told yet whether it is the person on screen.
  let unsure = false;
  // An attempt is under way.
  let trying = false;

  function later(ms) {
    clearTimeout(timer);
    timer = setTimeout(() => { void renew().catch(() => {}); }, ms);
  }

  /** The website's answer: { pass }, { pass: null } when nobody is signed in there, or { failed: true }. */
  function ask() {
    return new Promise((resolve) => {
      const id = crypto.randomUUID();
      const done = (answer) => { clearTimeout(limit); waiting.delete(id); resolve(answer); };
      const limit = setTimeout(() => done({ failed: true }), askFor);
      waiting.set(id, done);
      post('pass-request', { id });
    });
  }

  async function forgetLast() {
    const last = read();
    keep('');
    await clear(last);
  }

  /** `taken`: another tab has written who is here now. */
  async function leave(taken = false) {
    if (leaving) return;
    leaving = true;
    clearTimeout(timer);
    const last = here || read();
    here = '';
    if (!taken) keep('');
    await restart(last);
  }

  async function enterNow() {
    clearTimeout(timer);
    const { pass } = await ask();
    if (leaving) return 'nobody';
    if (pass === null) {
      if (here) await leave();
      else if (read()) await forgetLast();
      return 'nobody';
    }
    let value = null;
    let refused = false;
    if (pass) {
      try { value = await enter(pass); } catch (error) { refused = error.status === 403; }
    }
    // Signed out on the website while the server was answering.
    if (leaving) return 'nobody';
    if (!value) {
      // Whoever signed in there is not let in here: the chat of the one before does not stay.
      if (unsure && refused) { await leave(); return 'refused'; }
      // A refusal stays one until something changes on the website or in the settings.
      if (here && !refused) later(AGAIN_MS[Math.min(failed++, AGAIN_MS.length - 1)]);
      return refused ? 'refused' : 'failed';
    }
    failed = 0;
    const id = value.user.user_id;
    const last = here || read();
    // Somebody else's chat is on screen or kept here: it goes before the new person's is drawn.
    if (shown() && shown() !== id) {
      here = id;
      unsure = false;
      keep(id);
      leaving = true;
      await restart(last);
      return 'in';
    }
    if (last && last !== id) await clear(last);
    const same = here === id;
    here = id;
    keep(id);
    later(Math.max(30000, (value.expires_at * 1000 - Date.now()) * RENEW_AT));
    await arrived(value, same);
    if (unsure) { unsure = false; hide(false); }
    return 'in';
  }

  return {
    on,
    /** Somebody came here with a pass, on this page or an earlier one, and has not signed out. */
    known: () => on && Boolean(here || read()),
    /** They are on this page now: nothing of their chat stays in the browser. */
    get here() { return Boolean(here); },
    /** They are on this page, and the website has not said since that somebody signed in. */
    get confirmed() { return Boolean(here) && !unsure; },
    /** Somebody signed in on the website: the chat on screen waits for a pass of the same person. */
    doubt() {
      if (!here || leaving) return;
      unsure = true;
      hide(true);
    },
    /** Another tab of this browser now has the chat of person `id`, or of nobody (''). */
    async elsewhere(id) { if (here ? id !== here : trying && !id) await leave(true); },
    /** The loader's answer to ask(). */
    answer(message) {
      const pass = message.pass;
      waiting.get(message.id)?.(typeof pass === 'string' && pass ? { pass } : pass === null && message.failed !== true ? { pass: null } : { failed: true });
    },
    /** 'in', 'nobody' (nobody is signed in on the website), 'refused' or 'failed'. */
    async attempt() {
      if (!on || leaving) return 'nobody';
      trying = true;
      try { return await enterNow(); } finally { trying = false; }
    },
    leave: () => leave(),
    /** Without this way in any more, a person who used it is nobody here. */
    async switchedOff() { if (!on && read()) await forgetLast(); },
    stop() { clearTimeout(timer); },
  };
}
