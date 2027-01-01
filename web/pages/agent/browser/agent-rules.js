// What the agent may do in this browser without asking (docs/browser-page.md, "The agent in this
// browser"): which websites, which fields, and which presses the person agrees to first.

/** The name of the website an address leads to; '' for anything but http and https. */
export function siteName(url) {
  try {
    const at = new URL(url);
    return /^https?:$/.test(at.protocol) ? at.hostname.toLowerCase().replace(/\.+$/, '') : '';
  } catch { return ''; }
}

/** Whether `list` holds `host` or a website it belongs to. */
export const covers = (list, host) => list.some((site) => host === site || host.endsWith('.' + site));
/** The entry that stands for every public website, in `sites` only: the agent's owner turned Unrestricted on. */
const ANY = '*';

/**
 * Why the agent may not be at `url`, or null: { reason, text, site }. `agreed` lists the websites
 * the person agreed to and is null where nobody needs to agree.
 */
export function siteProblem(url, { sites, blocked, agreed = null }) {
  const site = siteName(url);
  if (!site) return { reason: 'address', site, text: 'Only http and https addresses can be opened.' };
  if (covers(blocked, site)) return { reason: 'blocked', site, text: `${site} is on this agent's blocked sites.` };
  if (!sites.includes(ANY) && !covers(sites, site)) return { reason: 'not_allowed', site, text: `${site} is not on this agent's allowed sites; ask for it with request_site.` };
  if (agreed && !covers(agreed, site)) return { reason: 'ask', site, text: `The person has not agreed to ${site} yet; open it with navigate and they are asked.` };
  return null;
}

// Buttons whose press can cost money, send something or remove something. The words help only in
// these languages, so a control without a name, a form that posts, and any form inside a frame are
// asked about too.
const WORDS = [
  'pay', 'buy', 'purchase', 'order', 'check ?out', 'donate', 'transfer', 'withdraw', 'send', 'submit', 'post', 'publish',
  'share', 'reply', 'delete', 'remove', 'erase', 'cancel', 'close account', 'deactivate', 'unsubscribe', 'subscribe',
  'sign ?up', 'register', 'create account', 'change (password|email)', 'reset', 'authori[sz]e', 'grant', 'allow access',
  'confirm', 'book', 'reserve', 'bid', 'apply', 'invite', 'sign ?out', 'log ?out',
  'pagar', 'comprar', 'enviar', 'eliminar', 'borrar', 'confirmar', 'payer', 'acheter', 'commander', 'envoyer', 'supprimer',
  'confirmer', 'bezahlen', 'kaufen', 'bestellen', 'senden', 'löschen', 'bestätigen', 'excluir', 'paga', 'acquista', 'invia',
  'elimina', 'conferma',
];
const RISKY = new RegExp(`(^|[^\\p{L}])(${WORDS.join('|')})($|[^\\p{L}])`, 'iu');

/** A control in words for the person; a website can give it one name and paint another on it. */
export function said({ name, shown }) {
  if (name && shown && !name.includes(shown) && !shown.includes(name)) return `“${name}” (the page shows “${shown}”)`;
  return name || shown ? `“${name || shown}”` : 'a control without a name';
}

/**
 * Why pressing the control `about` (agent.js `describe`) needs the person's yes, or ''. `enter`
 * means the Enter key inside a field, which sends the field's form.
 */
export function reasonToAsk(about, enter = false) {
  if (!about) return 'it is not clear what this key will press';
  const { name, shown, form } = about;
  if (enter) {
    if (form?.search || about.role === 'searchbox' || about.type === 'search') return '';
    if (!form) return 'it is not clear what Enter will send';
    if (form.unknown) return 'it is in a part of the page from another address';
    return form.method === 'post' || !form.button || RISKY.test(form.button) ? 'it sends a form' : '';
  }
  if (!name && !shown) return 'the control has no name';
  if ([name, shown].some((text) => text.length <= 80 && RISKY.test(text))) return 'it may pay, send, delete or change an account';
  if (form?.unknown && ['button', 'input'].includes(about.tag) && /^(submit|image)$/.test(about.type)) return 'it is in a part of the page from another address';
  return about.submits && !form.search && form.method === 'post' ? 'it sends a form' : '';
}

/** Whether a field is for a password, a one-time code or a card: the agent never types there. */
export function isSecret({ type, autocomplete, hint }) {
  return type === 'password' || /one-time-code|(^|\s)cc-|password/i.test(autocomplete)
    || /card.?(number|no\b)|\b(cvc|cvv|csc)\d?\b|\botp\b|one.?time.?(code|pass)|pass(word|code)|(verification|security|authentication|login|sms|2fa).?code/i.test(hint);
}
