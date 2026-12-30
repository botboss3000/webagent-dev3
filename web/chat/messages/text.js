// Message text: Markdown when the page has marked and DOMPurify (chat/session/session.js loads
// them), else plain text with its line breaks. Agent replies also get maths, code-block Copy,
// and syntax colours (rich.js).
import { enrichMarkdown, fitTables, parseMarkdown } from './rich.js';

// Attributes a browser fetches by itself as soon as the element exists.
const AUTO_LOAD = ['src', 'srcset', 'poster', 'background'];

const host = name => name.replace(/\.$/, '');

/* Whether a decoded, normalised app path (exact case, `/` separators) is one a message may load:
   an attachment's content (/api/v3/sessions/<id>/attachments/<id>/content, as attachments-row.js
   and notice-rows.js build it) or a /web/ static asset. A `.` or `..` segment is never allowed. */
function allowedAppPath(path) {
  const parts = path.split('/');
  if (parts[0] !== '' || parts.slice(1).some(part => part === '.' || part === '..')) return false;
  if (parts[1] === 'web') return parts.length > 2 && parts.slice(2).every(Boolean);
  return parts.length === 8 && parts[1] === 'api' && parts[2] === 'v3' && parts[3] === 'sessions' && parts[4] !== ''
    && parts[5] === 'attachments' && parts[6] !== '' && parts[7] === 'content';
}

/* Whether one address, resolved as a browser does, loads this app's own origin outside the allowed
   forms (allowedAppPath): same host (http or https, any port, a trailing dot ignored), its path
   decoded, `\` read as `/` and repeated leading slashes as one; compared in its exact case, as the
   server routes (`/WEB/x` is not an asset and is dropped). An undecodable path
   counts; a fragment-only reference (`#f`) loads nothing and is kept. */
function appApiAddress(raw, base) {
  const value = String(raw).replace(/[\t\n\r]/g, '').replace(/^[\u0000-\u0020]+|[\u0000-\u0020]+$/g, '');
  if (!value || value.startsWith('#')) return false;
  let url;
  try { url = new URL(value, base); } catch { return false; }
  if (!['http:', 'https:'].includes(url.protocol) || host(url.hostname) !== host(new URL(base).hostname)) return false;
  let path;
  try { path = decodeURIComponent(url.pathname); } catch { return true; }
  return !allowedAppPath(path.replace(/\\/g, '/').replace(/^\/+/, '/'));
}

// ASCII whitespace, the only separator in srcset.
const SPACE = /[\t\n\f\r ]+/;

/* Whether an auto-loaded value loads this app's own origin outside the allowed forms (an
   attachment's content, a /web/ asset), read as one address or as a srcset list (each entry's
   address before its descriptor): message text loads no other app address by itself. */
export function loadsAppApi(value, base = window.location.href, list = false) {
  const text = String(value);
  // A srcset is read only as its entries: the whole list is no address, and under the allow-list it would never pass.
  if (list) return text.split(',').some(entry => appApiAddress(entry.replace(/^[\t\n\f\r ]+/, '').split(SPACE)[0] || '', base));
  return appApiAddress(text, base);
}

/* Every `url(...)` address in an attribute value (quoted or not). */
export function cssUrls(value) {
  // One pass with indexOf, so no input makes it slow; trimming and quotes are handled here.
  const text = String(value);
  const lower = text.toLowerCase();
  const found = [];
  let at = 0;
  for (;;) {
    const open = lower.indexOf('url(', at);
    if (open < 0) break;
    const close = text.indexOf(')', open + 4);
    if (close < 0) break;
    found.push(text.slice(open + 4, close).trim().replace(/^(["'])([\s\S]*)\1$/, '$2'));
    at = close + 1;
  }
  return found;
}

/* Whether an attribute's url(...) values load this app's own origin outside the allowed forms. A url()
   read as CSS (SVG fill, mask, filter, ...) decodes CSS escapes (`\61` is `a`), so a value with a
   backslash anywhere could read differently there than here: it counts as loading (text attributes
   such as alt and title are not judged). */
export function cssLoadsAppApi(value, base = window.location.href) {
  // CSS escapes also work in the function name (`\75rl(` is `url(`), so any backslash counts.
  const text = String(value);
  return text.includes('\\') || (/url\(/i.test(text) && cssUrls(text).some(u => appApiAddress(u, base)));
}

// Attributes that are only text: never read as CSS or as an address.
const TEXT_ATTRS = ['alt', 'title', 'aria-label', 'aria-description'];

/* Whether the backslash rule (cssLoadsAppApi) judges this attribute: not text attributes, not data-*
   (data-tex carries TeX, full of backslashes, and the browser never reads data-* as CSS or an
   address) and not a link's href, which loads only when the person clicks it. */
const cssRead = (node, name) => !TEXT_ATTRS.includes(name) && !name.startsWith('data-')
  && !(name === 'href' && node.nodeName.toLowerCase() === 'a');

function dropAppApiLoads(node, data) {
  const loads = AUTO_LOAD.includes(data.attrName)
    || (['href', 'xlink:href'].includes(data.attrName) && node.nodeName.toLowerCase() !== 'a');
  const base = window.location.href;
  if ((loads && loadsAppApi(data.attrValue, base, data.attrName === 'srcset'))
    || (cssRead(node, data.attrName) && cssLoadsAppApi(data.attrValue, base))) {
    data.keepAttr = false;
  }
}

/* DOMPurify for message Markdown: no inline styles or style sheets, no SVG image filters, and
   app-address loads removed while parsing (before any element can fetch). */
export function sanitize(html) {
  const purify = window.DOMPurify;
  purify.addHook('uponSanitizeAttribute', dropAppApiLoads);
  try { return purify.sanitize(html, { FORBID_ATTR: ['style'], FORBID_TAGS: ['style', 'feImage', 'feimage'] }); }
  finally { purify.removeHook('uponSanitizeAttribute', dropAppApiLoads); }
}

/* Fills `target` with Markdown when the page has marked and DOMPurify, else plain text. */
export function fillText(target, text) {
  if (window.marked?.parse && window.DOMPurify?.sanitize) {
    target.innerHTML = sanitize(window.marked.parse(String(text), { gfm: true, breaks: true }));
    for (const link of target.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
    fitTables(target);
  } else target.textContent = String(text);
}

/* Every bubble is Markdown when the page has marked and DOMPurify (chat/session/session.js loads
   them): agent replies with the maths extensions, user messages plain GFM with line breaks and no
   maths typesetting. Both get code-block Copy buttons and fitted tables; without the libraries the
   text stays plain with its line breaks. */
export function fillBubble(bubble, role, text) {
  if (window.marked?.parse && window.DOMPurify?.sanitize) {
    const agent = role === 'agent';
    bubble.classList.add('bubble-md');
    bubble.innerHTML = sanitize(agent ? parseMarkdown(text) : window.marked.parse(String(text), { gfm: true, breaks: true }));
    for (const link of bubble.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
    enrichMarkdown(bubble, { math: agent });
    return;
  }
  bubble.textContent = String(text);
}
