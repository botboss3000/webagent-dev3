
import { wearLook } from '../appearance/panel-look.js';
'use strict';

// ── Tooltip: the shared "?" help badge + floating bubble ─────────────────────
//
// A small circled "?" beside a label. CLICK / TAP opens a real help bubble; a
// mouse hover also previews it. One shared floating bubble is appended to <body>
// so it can never be clipped by a panel's scroll box. This is the same
// affordance the App Settings → Deploy form grew per-field (where to find a
// value / how to choose); factored out here so any config form can reuse it.
//
// The bubble's look lives in tooltip.css beside this file (.ac-field-tip + .ac-tip-pop
// + .ac-tip-gallery + .ac-tip-lightbox) — the single source of truth, themed for
// dark + light. Don't restyle here.
//
// Usage:
//   import { tipBadge } from '../tooltip/tooltip.js';
//   label.appendChild(tipBadge('Plain-text help.'));
//   label.appendChild(tipBadge({ html: '<b>Steps…</b>', wide: true }));   // rich
//   label.appendChild(tipBadge({ html: '<b>Steps…</b>',
//                                images: ['/example/step1.png',
//                                         { src: '/example/step2.png', alt: '…' }] }));
//
// `tip` is either a plain string or an object { html, wide, images }:
//   • html   — trusted markup (numbered <ol>, <b>, <code>…). The bubble is
//              pointer-events:none, so text links inside are NOT clickable —
//              describe the navigation in words instead.
//   • wide   — widen the bubble for multi-step setup guides (else the 260px CSS
//              default, fine for one-liners).
//   • images — screenshot URLs shown as a gallery under the text; clicking one
//              opens it full-size in a shared lightbox (uses the deploy page's
//              .ac-tip-gallery / .ac-tip-lightbox styling). Presence of images
//              auto-widens the bubble and makes it interactive (is-rich).

// Hover texts are written as `title`, as in any HTML, and show in the same bubble:
//   installHoverTips();   // a document calls this once; the app's shell and the chat windows do
// A control's `title` stays in the markup and is emptied only while the pointer is on it. The styles
// load by themselves there.

import { loadStyle } from '../popover/load-style.js';

const CSS = new URL('./tooltip.css', import.meta.url).href;

let _pop = null;        // the shared floating bubble element
let _anchor = null;     // badge it currently points at
let _pinned = false;    // true when opened by click/tap (stays until dismissed)
let _lightbox = null;   // shared full-screen screenshot viewer

function _ensurePop() {
  if (_pop) return _pop;
  _pop = document.createElement('div');
  _pop.className = 'ac-tip-pop';
  _pop.setAttribute('role', 'tooltip');
  _pop.hidden = true;
  document.body.appendChild(_pop);
  // Dismiss a pinned bubble on outside click, Escape, scroll or resize.
  document.addEventListener('click', (e) => {
    if (!_pinned) return;
    if (e.target === _anchor) return;
    _hide();
  }, true);
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape') _hide(); });
  // A scroller elsewhere, such as a chat that is writing, leaves the bubble where it is.
  window.addEventListener('scroll', (e) => { if (!_pop.hidden && (!e.target.contains || e.target.contains(_anchor))) _hide(); }, true);
  window.addEventListener('resize', () => { if (!_pop.hidden) _hide(); });
  return _pop;
}

// ── Screenshot lightbox ──────────────────────────────────────────────────────
// One shared full-screen viewer (appended to <body>, above the tip bubble) that
// a help-bubble screenshot opens when clicked. Click anywhere — or press Escape
// — to close. Same element/CSS as the deploy page's tip lightbox.
function _openLightbox(src) {
  if (!_lightbox) {
    _lightbox = document.createElement('div');
    _lightbox.className = 'ac-tip-lightbox';
    _lightbox.hidden = true;
    const img = document.createElement('img');
    img.alt = '';
    _lightbox.appendChild(img);
    _lightbox.addEventListener('click', _closeLightbox);
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape') _closeLightbox(); });
    document.body.appendChild(_lightbox);
  }
  _lightbox.querySelector('img').src = src;
  _lightbox.hidden = false;
  requestAnimationFrame(() => _lightbox && _lightbox.classList.add('show'));
}
function _closeLightbox() {
  if (!_lightbox) return;
  _lightbox.classList.remove('show');
  _lightbox.hidden = true;
}

function _hide() {
  if (_anchor) _anchor.classList.remove('is-open');
  _pinned = false;
  _anchor = null;
  if (_pop) {
    _pop.hidden = true; _pop.classList.remove('show', 'is-rich'); _pop.style.maxWidth = ''; _pop.style.maxHeight = '';
    if (_pop.popover) { _pop.hidePopover(); _pop.popover = null; }
  }
}

// `text` is a hover text shown at `x`, the pointer's place over a wide element, instead of the anchor's own tip.
function _show(anchor, pinned, { text = null, x = null } = {}) {
  // A function tip is built when the bubble opens, so it shows data loaded after the anchor.
  const tip = text ?? (typeof anchor._tip === 'function' ? anchor._tip() : anchor._tip);
  if (!tip) return;
  const pop = _ensurePop();
  pop.style.whiteSpace = typeof tip === 'object' ? '' : 'pre-line';
  if (typeof tip === 'object') {
    const images = tip.images || [];
    pop.classList.toggle('is-rich', images.length > 0);
    pop.innerHTML = tip.html || '';
    if (images.length) {
      const g = document.createElement('div');
      g.className = 'ac-tip-gallery';
      images.forEach(src => {
        const url = (typeof src === 'object' && src) ? (src.src || '') : src;
        if (!url) return;
        const im = document.createElement('img');
        im.src = url;
        im.alt = (typeof src === 'object' && src.alt) || '';
        im.loading = 'lazy';
        im.title = 'Click to enlarge';
        im.onerror = () => im.remove();      // hide a not-yet-added screenshot
        // Click a thumbnail → open it full-size in the shared lightbox. stopProp
        // so the outside-click dismiss doesn't also fire on this same click.
        im.addEventListener('click', (e) => { e.preventDefault(); e.stopPropagation(); _openLightbox(url); });
        g.appendChild(im);
      });
      pop.appendChild(g);
    }
    pop.style.maxWidth = images.length ? '400px' : (tip.wide ? '340px' : '');
  } else {
    pop.textContent = tip;
    pop.style.maxWidth = '';
  }
  wearLook(pop, anchor, 'small');           // one bubble serves the chat and the app
  pop.hidden = false;                       // make it measurable before placing
  // A hover text goes over everything, and over a surface in the browser's top layer a "?" does too.
  if ((text !== null || anchor.closest('[popover], dialog')) && pop.showPopover && !pop.popover) { pop.popover = 'manual'; pop.showPopover(); }
  _anchor = anchor;
  _pinned = pinned || _pinned;
  // Light up the badge when pinned by a click, so the click visibly "lands".
  document.querySelectorAll('.ac-field-tip.is-open, .ac-tip-anchor.is-open').forEach(el => { if (el !== anchor) el.classList.remove('is-open'); });
  anchor.classList.toggle('is-open', _pinned);
  const margin = 8;
  const r = anchor.getBoundingClientRect();
  const pr = pop.getBoundingClientRect();
  // Cap height to the room below the badge so a tall image bubble scrolls inside
  // itself instead of running off the bottom of the screen.
  const roomBelow = window.innerHeight - r.bottom - margin;
  if (roomBelow < 160) pop.style.maxHeight = Math.max(120, roomBelow) + 'px';
  else pop.style.maxHeight = '';
  const pr2 = pop.getBoundingClientRect();  // re-measure after capping height
  let left = (x ?? r.left + r.width / 2) - pr2.width / 2;
  let top = r.bottom + 8;
  if (left < margin) left = margin;
  if (left + pr2.width > window.innerWidth - margin) left = window.innerWidth - margin - pr2.width;
  if (top + pr2.height > window.innerHeight - margin) top = r.top - pr2.height - 8;   // flip up
  pop.style.left = Math.round(Math.max(margin, left)) + 'px';
  pop.style.top = Math.round(Math.max(margin, top)) + 'px';
  pop.classList.add('show');
}

function _toggle(b) {
  if (_pinned && _anchor === b) _hide();
  else _show(b, true);
}

// Build a circled "?" help badge for `tip` (string or {html,wide,images}).
// Returns null when tip is empty so callers can `const t = tipBadge(x); if (t) lab.append(t)`.
export function tipBadge(tip) {
  if (!tip || (typeof tip === 'object' && !tip.html && !(tip.images || []).length)) return null;
  const b = document.createElement('span');
  b.className = 'ac-field-tip';
  b.textContent = '?';
  b.setAttribute('aria-label', typeof tip === 'object' ? 'Setup help' : ('Help: ' + tip));
  return tipAnchor(b, tip);
}

// Make an existing element (a clickable value, a name) open the shared bubble the same way the
// badge does. `tip` may also be a function returning a tip, called each time the bubble opens.
export function tipAnchor(b, tip) {
  b.classList.add('ac-tip-anchor');
  b._tip = tip;
  b.tabIndex = 0;
  b.setAttribute('role', 'button');
  // preventDefault + stopPropagation so a badge inside a <label> doesn't toggle
  // the control, and so the outside-click dismiss doesn't fight us.
  b.addEventListener('click', (e) => { e.preventDefault(); e.stopPropagation(); _toggle(b); });
  b.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); _toggle(b); }
  });
  b.addEventListener('mouseenter', () => { if (!_pinned) _show(b, false); });
  b.addEventListener('mouseleave', () => { if (!_pinned) _hide(); });
  b.addEventListener('blur', () => { if (!_pinned) _hide(); });
  return b;
}

// ── Hover texts (`title`) in the bubble ──────────────────────────────────────
const HOVER_DELAY = 350;
let _lent = null;          // {el, text, named}: the titled element under the pointer, its title emptied so the browser shows none
let _hovered = null, _hoverX = null, _hoverTimer = 0, _hoverWatch = 0, _titles = null;

/** Shows every `title` in the document, now or added later, in the shared bubble. A page calls it once. */
export function installHoverTips() {
  if (_titles) return;
  if (!document.querySelector('link[href*="/tooltip/tooltip.css"]')) void loadStyle(CSS);
  _titles = new MutationObserver(_retitled);
  document.addEventListener('pointerover', (event) => { if (event.pointerType !== 'touch') _hover(event.target, event.clientX); }, true);
  document.documentElement.addEventListener('pointerleave', () => _hover(null));
  document.addEventListener('pointerdown', _endHover, true);
  document.addEventListener('keydown', _endHover, true);
}

function _endHover() {
  clearTimeout(_hoverTimer);
  clearInterval(_hoverWatch);
  if (_hovered && _anchor === _hovered && !_pinned) _hide();
}

// Emptied, not removed: that also keeps the browser from showing the title of a parent.
function _empty() {
  _lent.el.setAttribute('title', '');
  _titles.takeRecords();
}

function _take(el) {
  const text = el.getAttribute('title');
  // A control whose only name is its title keeps that name meanwhile.
  const named = !el.hasAttribute('aria-label') && !el.hasAttribute('aria-labelledby') && !el.alt && !el.labels?.length && !el.textContent.trim();
  if (named) el.setAttribute('aria-label', text);
  _lent = { el, text, named };
  _titles.observe(el, { attributes: true, attributeFilter: ['title'] });
  _empty();
}

function _giveBack() {
  if (!_lent) return;
  const { el, text, named } = _lent;
  _titles.disconnect();
  _lent = null;
  if (named && el.getAttribute('aria-label') === text) el.removeAttribute('aria-label');
  if (el.getAttribute('title') === '') el.setAttribute('title', text);
}

// The page wrote a new title, or took it away, while the pointer is on the element.
function _retitled() {
  if (!_lent) return;
  const { el, text: old, named } = _lent, text = el.getAttribute('title');
  if (text === null) {
    if (named && el.getAttribute('aria-label') === old) el.removeAttribute('aria-label');
    _titles.disconnect();
    _lent = null;
    _endHover();
    return;
  }
  if (named && el.getAttribute('aria-label') === old) el.setAttribute('aria-label', text);
  _lent.text = text;
  _empty();
  if (text === old || _hovered !== el || _anchor !== el || _pinned) return;
  if (text) _show(el, false, { text, x: _hoverX });
  else _hide();
}

// A text the element already shows in full tells nothing new.
function _shownInFull(el, text) {
  if (text !== el.textContent.trim()) return false;
  for (let box = el, up = 0; box && up < 3; box = box.parentElement, up += 1) {
    if (box.clientWidth && (box.scrollWidth > box.clientWidth || box.scrollHeight > box.clientHeight + 1)) return false;
  }
  return true;
}

function _hover(target, x = null) {
  // A frame's title names it for a screen reader; no browser shows it.
  if (target?.localName === 'iframe' || !target?.closest) target = null;
  const titled = target?.closest('[title]') || null;
  if (titled !== _lent?.el) {
    _giveBack();
    if (titled?.getAttribute('title')) _take(titled);
  }
  // The innermost counts. A "?" or a name with a tip of its own shows that.
  const near = target?.closest('[title], .ac-tip-anchor') || null;
  const owner = near && (near.classList.contains('ac-tip-anchor') || near === _lent?.el) ? near : null;
  if (owner === _hovered && owner) return;
  const warm = _hovered && _anchor === _hovered;
  _endHover();
  _hovered = owner;
  if (!owner || owner.classList.contains('ac-tip-anchor') || _shownInFull(owner, _lent.text)) return;
  _hoverTimer = setTimeout(() => {
    if (_pinned || !owner.isConnected || !_lent?.text) return;
    _hoverX = owner.getBoundingClientRect().width > 240 ? x : null;
    _show(owner, false, { text: _lent.text, x: _hoverX });
    // A page that draws itself again takes the element away without a pointer event.
    _hoverWatch = setInterval(() => { if (!owner.isConnected) _endHover(); }, 200);
  }, warm ? 0 : HOVER_DELAY);
}
