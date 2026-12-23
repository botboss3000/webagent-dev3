// Message text: Markdown when the page has marked and DOMPurify (chat/session/session.js loads
// them), else plain text with its line breaks. Agent replies also get maths, code-block Copy,
// and syntax colours (rich.js).
import { enrichMarkdown, fitTables, parseMarkdown } from './rich.js';

// Attributes a browser fetches by itself as soon as the element exists.
const AUTO_LOAD = ['src', 'srcset', 'poster', 'background'];

const host = name => name.replace(/\.$/, '');

/* Whether one address, resolved as a browser does, names this app's own /api/ path: same host
   (http or https, any port, a trailing dot ignored) and a decoded path under /api/, with `\`
   read as `/` (an undecodable path counts). */
function appApiAddress(raw, base) {
  const value = String(raw).replace(/[\t\n\r]/g, '').replace(/^[\u0000-\u0020]+|[\u0000-\u0020]+$/g, '');
  if (!value) return false;
  let url;
  try { url = new URL(value, base); } catch { return false; }
  if (!['http:', 'https:'].includes(url.protocol) || host(url.hostname) !== host(new URL(base).hostname)) return false;
  let path;
  try { path = decodeURIComponent(url.pathname); } catch { return true; }
  return path.replace(/\\/g, '/').replace(/^\/+/, '/').toLowerCase().startsWith('/api/');
}

// ASCII whitespace, the only separator in srcset.
const SPACE = /[\t\n\f\r ]+/;

/* Whether an auto-loaded value names this app's own /api/ path, read as one address or as a
   srcset list (each entry's address before its descriptor): message text loads no app address
   by itself; such a request is made only by a control. */
export function loadsAppApi(value, base = window.location.href) {
  const text = String(value);
  return appApiAddress(text, base)
    || text.split(',').some(entry => appApiAddress(entry.replace(/^[\t\n\f\r ]+/, '').split(SPACE)[0] || '', base));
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

function dropAppApiLoads(node, data) {
  const loads = AUTO_LOAD.includes(data.attrName)
    || (['href', 'xlink:href'].includes(data.attrName) && node.nodeName.toLowerCase() !== 'a');
  const base = window.location.href;
  if ((loads && loadsAppApi(data.attrValue, base))
    || (/url\(/i.test(data.attrValue) && cssUrls(data.attrValue).some(u => appApiAddress(u, base)))) {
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

/* Agent text is Markdown when the page has marked and DOMPurify (chat/session/session.js loads
   them); everything else, and Markdown without them, is plain text with its line breaks. */
export function fillBubble(bubble, role, text) {
  if (role === 'agent' && window.marked?.parse && window.DOMPurify?.sanitize) {
    bubble.classList.add('bubble-md');
    bubble.innerHTML = sanitize(parseMarkdown(text));
    for (const link of bubble.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
    enrichMarkdown(bubble);
    return;
  }
  bubble.textContent = String(text);
}
