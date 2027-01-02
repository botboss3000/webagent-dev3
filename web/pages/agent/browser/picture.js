// Small pictures of tabs, for the chat's card and tab list (docs/browser-page.md, "In the chat"). None is
// made of a page with something typed in a password, code or card field.
import { isRow, isSecret, oneSign } from './agent-rules.js';

const WIDTH = 320;
const fields = (which, frames = 'true') => `JSON.stringify((() => { const out = [], rest = [], forms = []; let pages = 0; const look = (doc, at = ++pages) => {
  const named = (e) => [...(e.labels || [])].concat((e.getAttribute('aria-labelledby') || '').split(/\\s+/).map((id) => id && doc.getElementById(id))).map((l) => (l ? l.textContent : '').slice(0, 200));
  for (const e of doc.querySelectorAll('input')) if (!/^(hidden|submit|button|reset|image|checkbox|radio|range|color)$/.test(e.type)) {
    const one = { type: e.type, maxlength: e.getAttribute('maxlength') || '', pattern: e.getAttribute('pattern') || '', shown: !e.checkVisibility || e.checkVisibility({ visibilityProperty: true }) };
    if (e.form && !forms.includes(e.form)) forms.push(e.form);
    one.group = e.form ? 'form' + forms.indexOf(e.form) : at;
    if (${which}) out.push({ ...one, autocomplete: e.getAttribute('autocomplete') || '', names: [e.name, e.id, e.placeholder, e.getAttribute('aria-label'), e.title, ...named(e)].filter(Boolean) });
    else if (one.maxlength === '1' || one.pattern) rest.push(one);
  }
  for (const f of doc.querySelectorAll('iframe')) { try { if ((${frames}) && f.contentDocument) look(f.contentDocument); } catch { /* another website's */ } }
  for (const e of doc.querySelectorAll('*')) if (e.shadowRoot) look(e.shadowRoot, at);
}; look(document); return [out.slice(0, 500), rest.slice(0, 500)]; })())`;
/** Whether one of the fields that `fields` found is for a secret; the boxes of a code in one form, or in a page outside forms, count together, also the empty ones. */
const anySecret = (answer) => {
  const [found, rest] = JSON.parse(answer);
  const boxes = [...found, ...rest].filter(oneSign);
  const row = (its) => [boxes, boxes.filter(({ shown }) => shown)].some((some) => isRow(some.filter(({ group }) => group === its.group).length));
  return found.some((its) => isSecret({ ...its, hint: its.names.join(' '), boxed: oneSign(its) && row(its) }));
};

/** Whether a secret is filled in on the page of `tab`; true as well when the page cannot be asked. */
export function holdsSecret(tab) {
  try { return anySecret(tab.evaluate(fields('e.value'), { timeoutMs: 300 })); } catch { return true; }
}

/** The same for one frame of it without those inside; null when it cannot be asked. */
export function secretIn(tab, frame) {
  try { return anySecret(tab.evaluate(fields('e.value', 'false'), { timeoutMs: 1000, frame })); } catch { return null; }
}

/** `source`, a canvas, as a small JPEG in a data address. What it shows is copied before this returns. */
export async function shrink(source) {
  const small = new OffscreenCanvas(WIDTH, Math.max(1, Math.min(WIDTH * 2, Math.round((WIDTH * source.height) / source.width))));
  small.getContext('2d', { alpha: false }).drawImage(source, 0, 0, WIDTH, (WIDTH * source.height) / source.width);
  const blob = await small.convertToBlob({ type: 'image/jpeg', quality: 0.6 });
  return new FileReaderSync().readAsDataURL(blob);
}

// A page often holds a sign-in panel that is closed, and that one asks nobody for anything.
const SEEN = '{ visibilityProperty: true, opacityProperty: true }';
const EMPTY = `!e.value && e.type !== 'email' && !e.readOnly && !e.matches(':disabled') && !e.closest('[inert], [aria-hidden=true]') && e.checkVisibility(${SEEN}) && e.getBoundingClientRect().height > 0`;

/** Whether the page of `tab` shows a field for a secret that is still empty: only the person can go on there. */
export function asksSecret(tab) {
  try { return anySecret(tab.evaluate(fields(EMPTY, `f.checkVisibility(${SEEN})`), { timeoutMs: 300 })); } catch { return false; }
}
