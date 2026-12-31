// Small pictures of tabs, for the chat's card and tab list (docs/browser-page.md, "In the chat"). None is
// made of a page with something typed in a password, code or card field.
import { isSecret } from './agent-rules.js';

const WIDTH = 320;
const FILLED = `JSON.stringify((() => { const out = []; const look = (doc) => {
  const named = (e) => [...(e.labels || [])].concat((e.getAttribute('aria-labelledby') || '').split(/\\s+/).map((id) => id && doc.getElementById(id))).map((l) => (l ? l.textContent : '').slice(0, 200));
  for (const e of doc.querySelectorAll('input')) if (e.value && !/^(hidden|submit|button|reset|image|checkbox|radio|range|color)$/.test(e.type))
    out.push({ type: e.type, autocomplete: e.getAttribute('autocomplete') || '', hint: [e.name, e.id, e.placeholder, e.getAttribute('aria-label'), ...named(e)].filter(Boolean).join(' ') });
  for (const f of doc.querySelectorAll('iframe')) { try { if (f.contentDocument) look(f.contentDocument); } catch { /* another website's */ } }
  for (const e of doc.querySelectorAll('*')) if (e.shadowRoot) look(e.shadowRoot);
}; look(document); return out.slice(0, 500); })())`;

/** Whether a secret is filled in on the page of `tab`; true as well when the page cannot be asked. */
export function holdsSecret(tab) {
  try { return JSON.parse(tab.evaluate(FILLED, { timeoutMs: 300 })).some(isSecret); } catch { return true; }
}

/** `source`, a canvas, as a small JPEG in a data address. What it shows is copied before this returns. */
export async function shrink(source) {
  const small = new OffscreenCanvas(WIDTH, Math.max(1, Math.min(WIDTH * 2, Math.round((WIDTH * source.height) / source.width))));
  small.getContext('2d', { alpha: false }).drawImage(source, 0, 0, WIDTH, (WIDTH * source.height) / source.width);
  const blob = await small.convertToBlob({ type: 'image/jpeg', quality: 0.6 });
  return new FileReaderSync().readAsDataURL(blob);
}
