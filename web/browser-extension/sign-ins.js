// Saving a sign-in the person makes in an agent tab of their own browser (docs/browser-sign-ins.md): the
// background's part. What they typed stays in this memory and leaves it only after their Save, straight to
// the app's server; when the background stops it is gone. The rules are those of the browser inside the app.
import {createSignIns, originOf, seen} from '../pages/agent/browser/signin.js';

// A page counts as signed in once it has asked for nothing this long.
export const QUIET_MS = 1500;

/**
 * `ask(call, body)` asks the server and gives {status, body}; `show(tab, card)` draws the card ({id, site, user, update})
 * in the extension's own layer on the page, or takes it away (null); `stop(tab)` ends the watching of the page;
 * `say(tab, text)` tells the person how a Save went; `consent({site, user, update})` whether this login may be sent
 * (Firefox: asked in the extension's own window).
 */
export function createSignInCards({ask, show, say, stop = () => {}, consent = async () => true, now = Date.now}) {
  // Tab -> {origin, call, quiet, card, saving}: pages where the server lets a login be saved.
  const armed = new Map();
  // Websites answered with "Not now".
  const refused = new Set();
  const rules = createSignIns({now, sessions: false, may: (origin, tab) => armed.get(tab)?.origin === origin});
  const hide = (tab, its) => { if (its?.card) { its.card = null; show(tab, null); } };
  const draw = (tab, {origin, card}) => show(tab, {id: card.id, site: origin.slice('https://'.length), user: card.user, update: Boolean(card.saved)});

  function drop(tab) {
    const its = armed.get(tab);
    rules.drop(tab);
    hide(tab, its);
    armed.delete(tab);
    if (its) stop(tab);
  }

  /** The person has control of `tab`, which shows `url`, and the agent did `call` there last: whether the page is watched. */
  async function arm(tab, url, call) {
    const origin = originOf(url), its = armed.get(tab);
    if (!origin || !call || refused.has(origin)) { drop(tab); return false; }
    if (its?.origin === origin && its.call === call) return its.agreed;
    drop(tab);
    const next = {origin, call, quiet: 0, card: null, saving: false, agreed: null};
    armed.set(tab, next);
    next.agreed = ask(call, {action: 'ask', origin}).then(({status, body}) => status === 200 && body?.offer === true, () => false);
    const agreed = await next.agreed;
    if (armed.get(tab) !== next) return false;
    if (!agreed) drop(tab);
    return agreed;
  }

  async function offer(tab, its, {id, user}) {
    const mine = its.card = {id, user, saved: null, shown: false};
    const answer = await ask(its.call, {action: 'ask', origin: its.origin}).catch(() => null);
    if (armed.get(tab) !== its || its.card !== mine || !rules.stands(tab, id)) return;
    if (answer?.status !== 200 || !answer.body?.offer) { drop(tab); return; }
    Object.assign(mine, {saved: answer.body.saved ?? null, shown: true});
    draw(tab, its);
  }

  async function save(tab, its, url) {
    const {card, origin, call} = its;
    // Once: until this one is through, nothing else the page shows counts.
    its.saving = true;
    hide(tab, its);
    const agreed = await consent({site: origin.slice('https://'.length), user: card.user, update: Boolean(card.saved)}).catch(() => false);
    const taken = agreed && armed.get(tab) === its && rules.take(card.id, url(), []);
    let text = '';
    if (!agreed) refused.add(origin);
    else if (!taken?.login) text = 'The page changed meanwhile, so nothing was saved.';
    else {
      const answer = await ask(call, {action: 'save', origin, replaces: card.saved, login: taken.login}).catch(() => null);
      text = answer?.status === 200 && answer.body?.saved ? 'Saved. You can remove it under Signed-in sites.'
        : [403, 409].includes(answer?.status) && answer.body?.error || 'The sign-in could not be saved, and nothing of it is kept.';
    }
    if (armed.get(tab) === its) drop(tab);
    if (text) say(tab, text);
  }

  /**
   * What the extension's own layer on the page of `tab` tells: `typed`, `press` and `look` with what the page shows,
   * `save` and `refuse` with a card's number. `mine`: the person typed there, or their browser filled a field in;
   * `fresh`: the first word of a new page; `status`: how the website answered for it. `url()` is the tab's address as
   * the browser has it, `loaded` whether it is complete.
   */
  function hear(tab, {kind, look, id, mine, fresh, status}, url, loaded) {
    const its = armed.get(tab);
    if (!its || its.saving) return null;
    if (kind === 'save') return its.card?.shown && its.card.id === id ? save(tab, its, url) : null;
    if (kind === 'refuse') {
      if (its.card?.id === id) { refused.add(its.origin); drop(tab); }
      return null;
    }
    // The address the look itself was taken at: the tab may be on another page by now.
    let at = '';
    try { at = String(JSON.parse(look).url); } catch { return null; }
    if (originOf(url()) !== its.origin) { drop(tab); return null; }
    if (originOf(at) !== its.origin) return null;
    const page = seen(look, at);
    if (!page) return null;
    const filled = page.passwords.length === 1 && page.passwords[0].value;
    if (mine === true && (kind === 'typed' || (kind === 'press' && filled))) rules.typed(tab, page);
    if (!rules.stands(tab, its.card?.id)) hide(tab, its);
    if (kind !== 'look' || !rules.holds(tab)) return null;
    if (fresh) { its.quiet = 0; if (its.card?.shown) draw(tab, its); }
    if (page.passwords.length || page.code || !loaded) its.quiet = 0; else its.quiet ||= now();
    if (!its.card && !(its.quiet && now() - its.quiet >= QUIET_MS)) return null;
    const card = rules.offer(tab, page, {ok: loaded && !(status >= 400), cookies: []});
    if (!rules.stands(tab, its.card?.id)) hide(tab, its);
    return card && !its.card ? offer(tab, its, card) : null;
  }

  return {
    arm, hear, drop,
    /** Control goes back to the agent, or the link ends: nothing stays. */
    clear() { for (const tab of [...armed.keys()]) drop(tab); },
    /** Nothing stands longer than it may. */
    sweep() { rules.sweep(); for (const [tab, its] of armed) if (its.card && !rules.stands(tab, its.card.id)) hide(tab, its); },
    holds: tab => rules.holds(tab),
  };
}
