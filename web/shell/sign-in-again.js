// "You were signed out": a box over the app for somebody whose account sign-in ended without their own Sign Out
// (expired, ended from another browser, password changed, suspended, ended by a release). It can't be
// closed: it goes when an account is signed in here again. docs/accounts-sign-in.md, "When a sign-in ends by itself".

// Kept in this browser while an account is signed in, and left behind when that sign-in ends by itself:
// when it began and, for an account of an agent's own, that agent's id. Nothing says who it was.
const KEY = 'app.account-sign-in';
// How often a page that shows the box asks whether somebody signed in meanwhile.
const ASK_MS = 15000;

const kept = () => { try { return localStorage.getItem(KEY); } catch { return null; } };
function keep(me) { try { localStorage.setItem(KEY, `${Date.now()} ${me.home_agent || ''}`); } catch { /* this page only */ } }
/** Called just before the person's own Sign Out. The other tabs hear it too. */
export function forgetSignIn() { try { localStorage.removeItem(KEY); } catch { /* nothing is kept */ } }

/** Whether this browser's account sign-in ended without the person's own Sign Out. */
export const signedOutByForce = () => kept() !== null;

/** What the sign-in box and the sign-in screen say. */
export const SIGNED_OUT = { title: 'You were signed out', text: 'Your sign-in here has ended. Sign in again to go on.' };

// The app's sign-in box in the middle, over the whole page and with no way past it. The page stays underneath.
// An account of an agent's own signs in there; "Use another account" goes on to the app's own accounts, so that nobody is
// kept out by an agent that is gone.
async function coverApp({ agent, onSignedIn }) {
  const { showSignIn } = await import('./sign-in/sign-in.js');
  let closed = false;
  const draw = (at, another) => showSignIn({ guest: false, agent: at, over: true, notice: SIGNED_OUT, onSignedIn, another });
  let box = await draw(agent, agent && (async () => {
    const own = await draw('');
    box.close();
    box = own;
    if (closed) box.close();
  }));
  return { close: () => { closed = true; box.close(); } };
}

// How long clearing what this browser saved may hold the page up; the page is hidden meanwhile.
const CLEAR_MS = 3000;

// Leaves the page without a part of it asking whether to stay ("unsaved changes"). Browsers run these listeners in the
// order they were added, so this one is added as the app starts, before any page's own.
let going = false;
const holdQuestions = () => window.addEventListener('beforeunload', (event) => { if (going) event.stopImmediatePropagation(); });
function leaveBy(go) {
  going = true;
  go();
}

// Somebody else signed in: nothing of the person before them stays on the page or in this browser.
async function startAfresh() {
  document.body.inert = true;
  document.documentElement.style.visibility = 'hidden';
  try { sessionStorage.removeItem('v3-builds-last-answer'); } catch { /* nothing is kept */ }
  const clear = Promise.all([
    import('../chat/core/composer-draft.js').then((drafts) => drafts.forgetDrafts()),
    import('../chat/core/conversation-cache.js').then((cache) => cache.clearConversations()),
  ]);
  try { await Promise.race([clear, new Promise((resolve) => setTimeout(resolve, CLEAR_MS))]); }
  catch { /* saved under the first person's own ids, so the app shows none of it to anybody else */ }
  finally { leaveBy(() => window.location.replace('/app')); }
}

/**
 * Watches this page's sign-in. `me` is who the page was drawn for (from /auth/me); none for a page drawn
 * signed out. `show` draws the box and answers {close}; the sign-in screen passes its own.
 */
export function watchSignIn(me, { show = coverApp } = {}) {
  const account = (who) => Boolean(who?.user_id) && who.role !== 'guest';
  // The account this page belongs to; '' for a visitor's or guest's page.
  const mine = account(me) ? me.user_id : '';
  let ended = mine ? false : signedOutByForce();
  let left = false; // the person pressed Sign Out, here or in another tab
  let notice = null;
  let timer = 0;
  let asking = null;
  let leaving = false;
  if (mine) keep(me);
  holdQuestions();

  function paint() {
    if (ended && !notice) {
      const agent = me?.home_agent || (kept() || '').split(' ')[1] || '';
      const drawn = notice = Promise.resolve(show({ agent, onSignedIn: () => check({ here: true }) }));
      drawn.catch(() => { if (notice === drawn) notice = null; }); // drawn again at the next check
      timer ||= setInterval(() => { if (!document.hidden) void check(); }, ASK_MS);
    } else if (!ended && notice) {
      void notice.then((drawn) => drawn.close(), () => {});
      notice = null;
      clearInterval(timer);
      timer = 0;
    }
  }

  // Only the server's own answer about the sign-in counts: a refusal meant for something else, a restart
  // (502, 503) and a lost connection change nothing.
  async function ask({ here = false, told = false }) {
    let response;
    let who;
    try {
      response = await ownFetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' });
      who = await response.json();
    } catch { return; }
    if (leaving) return;
    if (response.ok && account(who)) {
      if (mine ? who.user_id !== mine : ended) {
        leaving = true;
        if (mine) await startAfresh(); else leaveBy(() => window.location.reload());
        return;
      }
      if (!mine) return;
      // A tab that had not noticed the end still holds the old token, so it is handed on there too.
      if (!ended && !left && !told) return;
      ended = left = false;
      // The other tabs hear this entry change; only the tab that signed in writes it.
      if (here) keep(who);
      window.dispatchEvent(new CustomEvent('v3-csrf-changed', { detail: { token: who.csrf_token || '' } }));
      window.dispatchEvent(new Event('v3-notices-changed'));
    } else if (response.status === 401 || (response.ok && who?.role === 'guest')) {
      ended = !left && (Boolean(mine) || signedOutByForce());
    }
    paint();
  }
  async function check(why = {}) {
    // A finished sign-in is not answered by a question asked before it.
    if (why.here || why.told) await asking;
    asking ||= ask(why).finally(() => { asking = null; });
    return asking;
  }

  // Every part of the app asks the server for itself, so a refusal is heard here, in one place. So is somebody else's
  // sign-in: a write needs the request token, which every part reads from /auth/me, and this page gets none that is not
  // its own person's. Otherwise what one person typed could be saved as the other.
  const API = window.location.origin + '/api/v3/';
  const ownFetch = window.fetch.bind(window);
  window.fetch = async (...request) => {
    if (leaving) throw Error('Somebody else signed in');
    const response = await ownFetch(...request);
    if (!mine || !response.url.startsWith(API)) return response;
    if (response.status === 401 && !ended && !left) void check();
    if (response.ok && new URL(response.url).pathname === '/api/v3/auth/me') {
      const who = await response.clone().json().catch(() => null);
      if (who?.user_id !== mine) {
        void check();
        throw Error('Somebody else signed in');
      }
    }
    return response;
  };
  window.addEventListener('v3-signing-out', () => { left = true; forgetSignIn(); });
  window.addEventListener('storage', (event) => {
    if (event.key !== KEY) return;
    if (event.newValue === null) { left = true; ended = false; paint(); } else void check({ told: true });
  });
  document.addEventListener('visibilitychange', () => { if (!document.hidden && ended) void check(); });
  paint();
}
