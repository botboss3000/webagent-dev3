// The card that offers to save a sign-in (docs/browser-sign-ins.md): over the website (view.js) and under the browser's
// card in the chat (web/chat/browser/card.js). It knows the website's name and no typed value.
const CSS = new URL('./sign-in-card.css', import.meta.url).href;
const GONE_MS = 4000;
/** The website decides when a card appears: a press meant for the page must not be a Save. */
const WAIT_MS = 600;

const node = (tag, className, text = '') => Object.assign(document.createElement(tag), { className, textContent: text });
const siteOf = (origin) => origin.replace(/^https:\/\//, '');

/** What the card says: { title, text }. */
export function wording({ origin, password, update, ownerOnly }) {
  const site = siteOf(origin);
  const what = password ? 'your user name, your password and that you are signed in' : 'that you are signed in, without your password. When the website ends that, you sign in again';
  return {
    title: update ? `Update the saved sign-in for ${site}?` : `Save this sign-in for ${site}?`,
    text: [
      update ? 'The one in your account is from before.' : `Without it the agent can’t go on at ${site} when you close the app.`,
      `Saved in your account, encrypted: ${what}.`,
      'It is kept up to date while you use the website here, where the page shows that you are signed in.',
      `Used only at ${site}, ${ownerOnly ? 'by agents of this agent’s owner and your own' : 'by your agents and the app’s'}.`,
      'You can remove it under Browser Control, Signed-in sites.',
    ].join(' '),
  };
}

/** `answer(id, yes)` gives { saved }, { refused } or { problem }. Returns { element, show(card or null) }. */
export function createSignInCard(answer) {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const element = Object.assign(node('div', 'sign-in-card'), { hidden: true });
  element.setAttribute('role', 'group');
  const words = node('div', 'sign-in-card-words');
  const title = node('strong', 'sign-in-card-title');
  const text = node('p', 'sign-in-card-text');
  const actions = node('div', 'sign-in-card-actions');
  const button = (label, kind) => Object.assign(node('button', `btn btn-sm${kind}`, label), { type: 'button' });
  const save = button('Save', ' btn-primary');
  const no = button('Not now', '');
  const close = button('Close', '');
  words.setAttribute('role', 'status');
  words.append(title, text);
  actions.append(save, no, close);
  element.append(words, actions);
  /** The card that shows; null while what came of one is said. */
  let now = null;
  /** An answer is on its way, or what came of it stands. */
  let result = false;
  let timer = 0;

  function draw(said, asks) {
    title.textContent = said.title;
    text.textContent = said.text;
    element.setAttribute('aria-label', said.title);
    save.hidden = no.hidden = !asks;
    close.hidden = asks;
    element.hidden = false;
  }
  function away() { clearTimeout(timer); now = null; result = false; element.hidden = true; title.textContent = text.textContent = ''; }

  function show(card) {
    if (card && card.id === now?.id) return;
    if (!card) { if (!result) away(); return; }
    away();
    now = card;
    save.disabled = true;
    no.disabled = false;
    timer = setTimeout(() => { save.disabled = false; }, WAIT_MS);
    save.textContent = card.update ? 'Update' : 'Save';
    draw(wording(card), true);
  }

  async function reply(yes) {
    if (!now) return;
    const { id, origin } = now;
    clearTimeout(timer);
    result = true;
    save.disabled = no.disabled = true;
    let got;
    try { got = await answer(id, yes); } catch (error) { got = { problem: error.message }; }
    if (now?.id !== id) return; // another card came meanwhile
    now = null;
    if (!yes) { away(); return; }
    if (got?.saved) timer = setTimeout(away, GONE_MS);
    draw(got?.saved ? { title: `Saved for ${siteOf(origin)}.`, text: 'You find it under Browser Control, Signed-in sites.' } : { title: 'Not saved', text: got?.problem || 'The browser was closed meanwhile.' }, false);
  }
  // A press leaves the keyboard with the website.
  element.addEventListener('mousedown', (event) => { if (event.target.closest('button')) event.preventDefault(); });
  save.addEventListener('click', () => { void reply(true); });
  no.addEventListener('click', () => { void reply(false); });
  close.addEventListener('click', away);
  return { element, show };
}
