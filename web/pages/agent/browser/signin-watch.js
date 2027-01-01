// When the worker looks for a sign-in, and its way to the server (docs/browser-sign-ins.md). The rules are
// signin.js's. What the person typed goes from here straight to the app's server after their Save: never to
// the page around the browser, a website, a log or the agent.
import { createSignIns, LOOK, originOf, seen, STAND_MS } from './signin.js';

/** A page counts as signed in once it has asked for nothing this long: some hide the form while they still check it. */
export const QUIET_MS = 1500;
const LOOK_MS = 500;
/** How often a saved session is compared with the one in the browser. */
const RENEW_MS = 10_000;
/** The second look at a change. */
const AGAIN_MS = STAND_MS + 100;
const TYPED_MS = 300;
const KEYS = ['key-down', 'insert-text'];

/**
 * `entries()` are worker.js's tabs; `may(origin, entry)` whether the agent may be there and a sign-in can be worth
 * saving at all; `cookies()` the engine's; `send(body)` asks the server and gives { status, body }; `tell(cards)` hears
 * which cards stand, without any typed value; `kept` is what `keeps()` gave the last time.
 */
export function createSignInWatch({ entries, may, cookies, send, tell, kept, now = Date.now, wait = (ms) => new Promise((done) => { setTimeout(done, ms); }) }) {
  const entryOf = (tab) => entries().find(({ id }) => id === tab);
  const rules = createSignIns({ kept, now, may: (origin, tab) => { const entry = entryOf(tab); return Boolean(entry) && may(origin, entry); } });
  /** Cards the server agreed to: { id, tab, origin, password, update, ownerOnly }. */
  let cards = [];
  /** Website → 'all' where the server said no, 'session' where a session without a password was offered or is not needed. Until the rules change. */
  const quiet = new Map();
  /** Origin → when it was compared last. */
  const compared = new Map();
  /** Websites whose newer session is on its way: one at a time, so they arrive in order. */
  const sending = new Set();
  let told = '[]';

  const look = (entry) => { try { return seen(entry.tab.evaluate(LOOK, { timeoutMs: 300 }), entry.tab.url()); } catch { return null; } };
  const loaded = (entry) => !entry.navigating && entry.loaded === entry.tab.url();
  const fine = (entry) => (entry.tab.lastResponse()?.status ?? 200) < 400;

  function show() {
    cards = cards.filter(({ id, tab }) => rules.stands(tab, id));
    const text = JSON.stringify(cards);
    if (text !== told) { told = text; tell(cards.map(({ saved, ...card }) => card)); }
  }

  function keepTyped(entry) {
    entry.typedAt = 0;
    const origin = originOf(entry.tab.url());
    if (!origin || !may(origin, entry)) { rules.drop(entry.id); return; }
    const page = look(entry);
    if (page) rules.typed(entry.id, page);
  }

  async function announce(card, entry) {
    let answer = null;
    try { answer = await send({ action: 'ask', origin: card.origin }); } catch { /* asked again after the next sign-in */ }
    const about = answer?.status === 200 ? answer.body : null;
    // One that signs in by itself is better than this session alone.
    if (about) quiet.set(card.origin, about.offer ? 'session' : 'all');
    if (!about?.offer || (!card.password && about.signs_in)) rules.drop(entry.id);
    else if (rules.stands(entry.id, card.id)) cards.push({ ...card, saved: about.saved ?? null, update: Boolean(about.saved), ownerOnly: about.owner_only === true });
    show();
  }

  function check(entry, agent = false) {
    agent &&= !rules.holds(entry.id);
    const page = look(entry);
    if (!page) return;
    const asks = page.passwords.length > 0 || page.code;
    if (asks || !loaded(entry)) entry.quietSince = 0; else entry.quietSince ||= now();
    const shown = cards.some(({ tab }) => tab === entry.id);
    if (!shown && !agent && !asks && !(entry.quietSince && now() - entry.quietSince >= QUIET_MS)) return;
    if (quiet.get(originOf(page.url)) === 'all') { rules.drop(entry.id); return; }
    const before = rules.holdsCard(entry.id);
    const card = rules.offer(entry.id, page, { ok: loaded(entry) && fine(entry), cookies: cookies(), agent });
    if (card && !before) void announce(card, entry);
  }

  async function renew(origin) {
    const there = entries().filter((entry) => !entry.asleep && originOf(entry.tab.url()) === origin);
    // One that is on its way, or shows an error, says nothing: the next time.
    if (sending.has(origin) || !there.length || !there.every((entry) => loaded(entry) && fine(entry))) return;
    const looks = there.map(look);
    const newer = looks.every(Boolean) && rules.renew(origin, looks, cookies(), there[0].id);
    if (!newer) return;
    let answer = null;
    sending.add(origin);
    try { answer = await send({ action: 'renew', ...newer }); } catch { /* the next time */ }
    sending.delete(origin);
    if (answer?.status === 200 ? answer.body?.renewed !== true : [400, 403].includes(answer?.status)) rules.stop(origin, newer.version);
    else if (answer?.status !== 200) rules.unsent(origin, newer.version);
  }

  const TEXT = { gone: 'The page changed meanwhile, so nothing was saved.', failed: 'The sign-in could not be saved, and nothing of it is kept. Sign in again to be asked once more.' };

  return {
    /** The person does something in `entry`, which `pass` hands on to the page. */
    person(entry, tag, val, pass) {
      const typed = KEYS.includes(tag);
      // What was typed is read before something can send it away.
      if (entry.typedAt && (tag === 'pointer-down' || val?.key === 'Enter')) keepTyped(entry);
      pass();
      if (typed && val?.key !== 'Enter') entry.typedAt ||= now();
    },
    /** Called for every open tab whenever the worker looks after it. */
    step(entry) {
      if (entry.navigating) return;
      if (entry.typedAt && now() - entry.typedAt >= TYPED_MS) keepTyped(entry);
      if (rules.holds(entry.id) && now() - (entry.lookedAt ?? 0) >= LOOK_MS) { entry.lookedAt = now(); check(entry); }
      const origin = originOf(entry.tab.url());
      if (rules.renews(origin) && now() - (compared.get(origin) ?? 0) >= (rules.changing(origin) ? AGAIN_MS : RENEW_MS)) { compared.set(origin, now()); void renew(origin); }
      if (cards.length) show();
    },
    /** The agent has just read the page. */
    read(entry) { const origin = originOf(entry.tab.url()); if (origin && !quiet.has(origin) && may(origin, entry)) check(entry, true); },
    /** The person's answer to a card: { saved }, { refused } or { problem } in words. */
    async answer({ id, yes }) {
      const card = cards.find((each) => each.id === id);
      const entry = card && entryOf(card.tab);
      if (!entry) { show(); return { problem: TEXT.gone }; }
      if (!yes) { rules.refuse(id); show(); return { refused: true }; }
      const its = rules.take(id, entry.tab.url(), cookies());
      show();
      if (!its) return { problem: TEXT.gone };
      const { origin, login } = its;
      let answer = null;
      try { answer = await send({ action: 'save', replaces: card.saved, origin, cookies: its.cookies, login }); } catch { /* said below */ }
      if (answer?.status !== 200 || !answer.body?.saved) return { problem: [403, 409].includes(answer?.status) && answer.body?.error || TEXT.failed };
      rules.saved(its, answer.body.version);
      return { saved: true };
    },
    /** The page is hidden or closes: the newest session goes out as soon as it has stood long enough. */
    async hidden() {
      const all = () => Promise.all([...new Set(entries().filter((entry) => !entry.asleep).map((entry) => originOf(entry.tab.url())))].filter(rules.renews).map(renew));
      await all();
      await wait(AGAIN_MS);
      await all();
    },
    drop(entry) { entry.typedAt = 0; rules.drop(entry.id); show(); },
    /** Where the agent may be has changed. */
    changed() { quiet.clear(); rules.sweep(); show(); },
    /** Nothing stands longer than it may, also where no tab is looked after. */
    sweep() { rules.sweep(); show(); },
    keeps: rules.keeps,
  };
}
