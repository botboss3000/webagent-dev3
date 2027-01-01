// The person's own sign-in on a website, until they say whether it is saved (docs/browser-sign-ins.md). Runs in the
// worker: what they typed stays in its memory and leaves it only through `take`, after their Save. Nothing here sends.
import { siteName } from './agent-rules.js';

/** How long typed values and a card last. */
export const HOLD_MS = 5 * 60_000;
/** How long a change of cookies must stand before it is sent: meanwhile a sign-out reaches the page. */
export const STAND_MS = 1500;
const MAX_COOKIES = 150;
const MAX_TEXT = 1000;
const MAX_URL = 2048;

const CODE = /one.?time|\botp\b|\bpin\b|(verification|security|authentication|login|sms|2fa|pass).?code|\bcc-|card.?(number|no\b)|\b(cvc|cvv|csc)\d?\b/i;
const NEW = /new.?pass|confirm|repeat|again/i;

/**
 * What the page shows of a sign-in, as JSON: { url, passwords, user, code, signOut, signIn }. Only its main frame is
 * asked. A field is { selector, value, hint }; `selector` is '' when nothing names just that field.
 */
export const LOOK = `JSON.stringify((() => {
  const shows = (e) => e.checkVisibility({ visibilityProperty: true, opacityProperty: true }) && e.getBoundingClientRect().height > 0;
  const only = (s, e) => { try { const all = document.querySelectorAll(s); return all.length === 1 && all[0] === e; } catch { return false; } };
  const named = (e) => [e.id && '#' + CSS.escape(e.id), e.name && 'input[name="' + CSS.escape(e.name) + '"]', e.autocomplete && 'input[autocomplete="' + CSS.escape(e.autocomplete) + '"]', e.type && 'input[type="' + e.type + '"]'].find((s) => s && s.length < 300 && only(s, e)) || '';
  const hint = (e) => [e.getAttribute('autocomplete'), e.name, e.id, e.placeholder, e.getAttribute('aria-label'), ...[...(e.labels || [])].map((l) => l.textContent.slice(0, 200))].filter(Boolean).join(' ').slice(0, 600);
  const field = (e) => ({ selector: named(e), value: e.value, hint: hint(e) });
  const inputs = [...document.querySelectorAll('input')].filter(shows);
  const passwords = inputs.filter((e) => e.type === 'password');
  const texts = inputs.filter((e) => /^(text|email|tel|number)$/.test(e.type));
  const code = texts.some((e) => /one-time-code|\\botp\\b|(verification|security|authentication|login|sms|2fa|pass).?code/i.test(hint(e)));
  const first = passwords[0];
  const near = first ? texts.filter((e) => e.form === first.form && e.compareDocumentPosition(first) & 4) : texts;
  const isUser = (e) => e.type === 'email' || /user|e-?mail|login/i.test([e.id, e.name, e.autocomplete].join(' '));
  const user = near.filter(isUser).at(-1);
  const words = [...document.querySelectorAll('a, button, [role=button], [role=menuitem], input[type=submit]')].slice(0, 3000)
    .map((e) => (e.getAttribute('aria-label') || e.textContent || e.value || '').replace(/\\s+/g, ' ').trim()).filter((t) => t && t.length < 40);
  const says = (re) => words.some((t) => re.test(t));
  return { url: location.href, passwords: passwords.slice(0, 5).map(field), user: user ? field(user) : null, code,
    signOut: says(/^(sign|log) ?(out|off)\\b|^(abmelden|ausloggen|cerrar sesi[oó]n|salir|(se )?d[eé]connexion|se d[eé]connecter|esci|disconnetti|sair|terminar sess[aã]o|uitloggen|afmelden)\\b/i),
    signIn: says(/^(sign|log) ?in\\b|^(anmelden|einloggen|iniciar sesi[oó]n|(se )?connexion|se connecter|accedi|entrar|inloggen|aanmelden)\\b/i) };
})())`;

const text = (value, most = MAX_TEXT) => (typeof value === 'string' && value && value.length <= most && !value.includes('\0') ? value : '');

/** The https origin of `url`, or ''. */
export function originOf(url) {
  try {
    const at = new URL(url);
    return at.protocol === 'https:' && !at.username && !at.password && at.href.length <= MAX_URL ? at.origin : '';
  } catch { return ''; }
}

/** The cookies of `all` (the engine's storage state) a visit to `origin` can use, in the fields the server browser takes. */
export function cookiesFor(all, origin, now = Date.now()) {
  const host = siteName(origin);
  return all.filter(({ domain, hostOnly, expires = -1, partitionKey }) => {
    const its = domain.toLowerCase().replace(/^\./, '');
    const exact = hostOnly ?? !domain.startsWith('.');
    return !partitionKey && its && (host === its || (!exact && its.includes('.') && host.endsWith('.' + its))) && (expires < 0 || expires * 1000 > now);
  }).slice(0, MAX_COOKIES).map(({ name, value, domain, hostOnly, path, expires = -1, httpOnly, secure, sameSite }) => ({
    name, value, path, httpOnly, secure,
    domain: hostOnly === false && !domain.startsWith('.') ? '.' + domain : domain,
    ...(['Strict', 'Lax', 'None'].includes(sameSite) ? { sameSite } : {}), ...(expires > 0 ? { expires } : {}),
  }));
}

/** A password somebody signs in with, when it is the only one shown: no code, card or new password. */
function signInPassword({ passwords }) {
  const [it] = passwords;
  return passwords.length === 1 && it.selector && text(it.value) && !CODE.test(it.hint) && !NEW.test(it.hint) ? it : null;
}

/** What makes two lists of cookies the same session; a moved expiry counts by the hour. */
const sessionOf = (cookies) => JSON.stringify(cookies.map(({ name, value, domain, path, expires }) => [name, value, domain, path, expires && Math.floor(expires / 3600)]));

const shielded = (cookies) => cookies.filter(({ httpOnly }) => httpOnly).map(({ name, domain, path }) => JSON.stringify([name, domain, path]));

/** LOOK's answer about the page at `url`, or null. A page can answer what it likes, so its address is never taken from it. */
export function seen(answer, url) {
  try {
    const { passwords, user, code, signOut, signIn } = JSON.parse(answer);
    return { url, passwords: passwords.map((each) => ({ selector: String(each.selector), value: String(each.value), hint: String(each.hint) })),
      user: user && { selector: String(user.selector), value: String(user.value), hint: String(user.hint) }, code: code === true, signOut: signOut === true, signIn: signIn === true };
  } catch { return null; }
}

/**
 * `may(origin, tab)`: whether the card may be shown and the sign-in saved there now: the agent's websites and what the
 * server said of the person. Every look is from `seen`; `tab` any key of a tab. `kept` is what `keeps()` gave the last time.
 */
export function createSignIns({ may, kept = null, now = Date.now }) {
  /** Tab → { origin, url, user, password, twoPages, at }. */
  const held = new Map();
  /** Tab → { id, tab, origin, login, look, at }. */
  const cards = new Map();
  /** Websites answered with "Not now", by origin. */
  const refused = new Set(kept?.refused);
  /** Origin → { version, shielded, sent, changed, since }: saved ones that are kept up to date. */
  const renewing = new Map(kept?.renewing?.map(([origin, its]) => [origin, { ...its, sent: '', changed: '', since: 0 }]));
  /** Origin → how often a password was typed there: an answer that comes later than the next one counts for nothing. */
  const rounds = new Map();
  let next = 1;

  const drop = (tab) => { held.delete(tab); cards.delete(tab); };
  function fresh(tab) {
    for (const store of [held, cards]) if (now() - (store.get(tab)?.at ?? now()) >= HOLD_MS) store.delete(tab);
    return held.get(tab);
  }

  /** The person typed something in `tab`. */
  function typed(tab, look) {
    const origin = originOf(look.url);
    // It may be another account now: only a new card starts the renewing again.
    if (look.passwords.length) { renewing.delete(origin); rounds.set(origin, (rounds.get(origin) ?? 0) + 1); }
    let it = fresh(tab);
    if (it && it.origin !== origin) { drop(tab); it = undefined; }
    if (!origin || refused.has(origin) || !may(origin, tab)) { drop(tab); return; }
    const password = signInPassword(look);
    const user = look.user?.selector && text(look.user.value) && !CODE.test(look.user.hint) ? { selector: look.user.selector, value: look.user.value } : null;
    const url = look.url.split('#')[0];
    if (password) {
      const before = !user && it?.user ? it : null;
      cards.delete(tab);
      held.set(tab, { origin, url: before?.url ?? url, user: user ?? before?.user ?? null, password: { selector: password.selector, value: password.value }, twoPages: Boolean(before && (before.twoPages || !before.password)), at: now() });
    } else if (look.passwords.length || it?.password) {
      // A new password, or one shown in plain letters now: what was held may no longer be what they sign in with.
      // A code asked for at the same address is the next step.
      if (look.passwords.length || (it.url === url && !look.code)) drop(tab);
    } else if (user) held.set(tab, { origin, url, user, password: null, twoPages: false, at: now() });
  }

  /** No sign-in is asked for any more, and the page does not offer one either. */
  const settled = (look) => !look.passwords.length && !look.code && (look.signOut || !look.signIn);

  /**
   * Whether the page that `tab` shows now brings a card: { id, tab, origin, password, update }, or null. `agent`: the
   * agent just read it. `state`: { ok, cookies }, ok when it loaded without an error.
   */
  function offer(tab, look, { ok, cookies, agent = false }) {
    const origin = originOf(look.url);
    const it = fresh(tab);
    const shown = cards.get(tab);
    if (shown && (shown.origin !== origin || !may(origin, tab) || !settled(look) || (!shown.login && !look.signOut))) drop(tab);
    else if (shown) return said(shown);
    if (!origin || !ok || !may(origin, tab) || !settled(look)) return null;
    const signed = it?.password;
    if (!signed && !(agent && look.signOut && !renewing.has(origin))) return null;
    if (!cookiesFor(cookies, origin, now()).length || refused.has(origin)) { held.delete(tab); return null; }
    // The server browser signs in only on the website's own address, so a password of another one is of no use.
    const login = signed && it.origin === origin && it.user ? it : null;
    if (!login && !look.signOut) return null;
    const card = { id: next++, tab, origin, login, at: now() };
    held.delete(tab);
    cards.set(tab, card);
    return said(card);
  }
  const said = ({ id, tab, origin, login }) => ({ id, tab, origin, password: Boolean(login) });

  /** The card with that number, when it still stands for the page `url` of its tab and the website is still allowed. */
  function standing(id, url) {
    const card = [...cards.values()].find((each) => each.id === id);
    if (!card) return null;
    fresh(card.tab);
    if (!cards.has(card.tab)) return null;
    if (originOf(url) !== card.origin || !may(card.origin, card.tab)) { drop(card.tab); return null; }
    return card;
  }

  /** The person pressed Save: what goes to the server, or null when the card no longer stands. Nothing stays here. */
  function take(id, url, cookies) {
    const card = standing(id, url);
    if (!card) return null;
    drop(card.tab);
    const its = cookiesFor(cookies, card.origin, now());
    if (!its.length) return null;
    const { login } = card;
    return {
      origin: card.origin, cookies: its, round: rounds.get(card.origin),
      login: login && { url: login.url, user: login.user, password: login.password, two_pages: login.twoPages },
    };
  }

  /** The server kept what `take` gave: its session is renewed from now on. */
  function saved({ origin, cookies, round }, version) {
    if (rounds.get(origin) !== round) return;
    renewing.set(origin, { version, shielded: shielded(cookies), sent: sessionOf(cookies), changed: '', since: 0 });
  }

  /**
   * Newer cookies to send for `origin`, { origin, version, cookies }, or null. `looks` are of every open page there: one that
   * looks signed out ends the renewing. A change is sent once it has stood for STAND_MS.
   */
  function renew(origin, looks, all, tab) {
    const its = renewing.get(origin);
    if (!its) return null;
    const cookies = cookiesFor(all, origin, now());
    const have = new Set(shielded(cookies));
    const out = looks.some((look) => look.passwords.length || (look.signIn && !look.signOut)) || its.shielded.some((each) => !have.has(each));
    if (out || !may(origin, tab) || !cookies.length) { renewing.delete(origin); return null; }
    const session = sessionOf(cookies);
    if (session === its.sent) { its.changed = ''; return null; }
    if (session !== its.changed) { its.changed = session; its.since = now(); return null; }
    if (now() - its.since < STAND_MS) return null;
    its.sent = session;
    its.changed = '';
    return { origin, version: its.version, cookies };
  }

  return {
    typed, offer, take, saved, renew, drop,
    /** "Not now": nothing is kept, and the website is not asked about again. Returns its origin. */
    refuse(id) {
      const card = [...cards.values()].find((each) => each.id === id);
      if (!card) return '';
      drop(card.tab);
      refused.add(card.origin);
      return card.origin;
    },
    /** The server has no such sign-in any more: it was removed. */
    stop(origin, version) { if (renewing.get(origin)?.version === version) renewing.delete(origin); },
    /** The newer cookies did not arrive: they are sent again the next time. */
    unsent(origin, version) { const its = renewing.get(origin); if (its?.version === version) its.sent = ''; },
    /** Whether a change waits to be seen again. */
    changing: (origin) => Boolean(renewing.get(origin)?.changed),
    renews: (origin) => renewing.has(origin),
    /** What the device keeps of it, with the cookies: no typed value and no card. */
    keeps: () => ({ refused: [...refused], renewing: [...renewing].map(([origin, { version, shielded: names }]) => [origin, { version, shielded: names }]) }),
    /** Browsing data was cleared, or another person is here. */
    clear() { for (const each of [held, cards, refused, renewing]) each.clear(); },
    /** Wipes what stood too long, or belongs to websites that are no longer allowed. */
    sweep() {
      for (const tab of new Set([...held.keys(), ...cards.keys()])) {
        fresh(tab);
        if ([held, cards].some((store) => store.has(tab) && !may(store.get(tab).origin, tab))) drop(tab);
      }
    },
    holds: (tab) => held.has(tab) || cards.has(tab),
    holdsCard: (tab) => cards.has(tab),
    /** Whether the card with that number still stands in its tab. */
    stands: (tab, id) => cards.get(tab)?.id === id,
  };
}
