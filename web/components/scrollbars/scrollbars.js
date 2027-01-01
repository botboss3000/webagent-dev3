/* Shared scrollbar behaviour, moved from web/components/scrollbars/scrollbars.js (styles in
   scrollbars.css). A classic script, loaded once by the page, that does four jobs:

   - Hideaway (every device): a scroller carries data-wa-scrolling while it scrolls and for a
     moment after, and (mouse) while the pointer rests near the edge its bar runs along; the
     thumb is drawn only then.
   - Marks (every device): marks every element that scrolls with .wa-scroll-y (vertical) or
     .wa-scroll-x (sideways only); on a mouse device in Chromium and Safari the marked ones
     reserve the bar's room before their content needs it. A thin or coloured native bar
     (scrollbar-width/scrollbar-color) would switch the shared thumb off in Chromium, so those
     are reset to the shared one; scrollbar-width:none stays hidden.
   - Edge fade (every device, on by default): a marked vertical scroller whose content does not
     fit carries data-wa-fading, and data-wa-above and data-wa-below while content lies past
     its top or bottom; the styles fade that edge. data-wa-fade="off" on a scroller or anything
     around it turns it off there (a page's meta `scrollFade: false` does that for the page);
     data-wa-fade="on" asks for it on one painted vertical scroller. Sideways scrollers keep their
     own carousel masks instead. A bar pinned to an edge (a sticky table head, the save pill) stays
     whole and the content fades beside it. The fade is a mask over the whole box, so two kinds
     are left out by themselves: a box that paints its own background, frame or shadow (a menu, a
     card), and a scroller while a fixed layer inside it is open, which the mask would cut off.
     New content (a view that was switched, a panel that opened) is measured before it is first
     painted and starts with its fade in place; a fade that comes or goes while scrolling is eased.
   - Firefox (fine pointer): Firefox offers only auto/thin widths and its overlay bars fade
     when idle, so each scroller's native bar is hidden and the same persistent thumb is
     drawn as a positioned child, keeping the scroller's own clipping and stacking. */

/** Thumb length and offset along one axis, or null when nothing overflows. */
function scrollThumb(view, content, pos, min = 24) {
  if (content <= view + 1) return null;
  const size = Math.min(view, Math.max(min, Math.round(view * view / content)));
  const ratio = Math.min(1, Math.max(0, pos / (content - view)));
  return {size, offset: Math.round((view - size) * ratio)};
}

/** The gutter class a scroller gets from its overflow values, or '' for none. */
function gutterClass(overflowX, overflowY) {
  const scrolls = v => v === 'auto' || v === 'scroll';
  if (scrolls(overflowY)) return 'wa-scroll-y';
  if (scrolls(overflowX)) return 'wa-scroll-x';
  return '';
}

/** Whether a pointer at (x, y) rests within `zone` px of the edge `rect`'s bar runs along. */
function nearBarEdge(rect, x, y, axis, zone = 16) {
  if (x < rect.left || x > rect.right || y < rect.top || y > rect.bottom) return false;
  return axis === 'y' ? x >= rect.right - zone : y >= rect.bottom - zone;
}

/** Whether a computed colour paints nothing. */
function seeThrough(colour) {
  return !colour || colour === 'transparent' || /^rgba\(.*,\s*0\)$/.test(colour) || /\/\s*0(\.0+)?%?\)$/.test(colour);
}

/** Whether a scroller draws a box of its own (background, top or bottom line, shadow), which a
    faded edge would leave see-through. */
function paintsBox(cs) {
  const line = side => parseFloat(cs[`border${side}Width`]) > 0 && !seeThrough(cs[`border${side}Color`]);
  return !seeThrough(cs.backgroundColor) || cs.backgroundImage !== 'none' || cs.boxShadow !== 'none' || line('Top') || line('Bottom');
}

/** How much of one edge of `box` its pinned parts take: 0 for none, their depth in px when together
    they are a bar across it (a table head's cells count as one), -1 when they cover only a part.
    `parts` are the rects of what can stick to that edge; one counts within `reach` px of it, and
    behind it each next one that touches the bar so far, so stacked headings stay whole together. */
function pinnedDepth(box, parts, edge, reach) {
  let depth = 0, left = Infinity, right = -Infinity;
  const near = r => edge === 'top' ? r.top - box.top : box.bottom - r.bottom;
  for (const r of [...parts].sort((a, b) => near(a) - near(b))) {
    if (r.bottom <= r.top || r.bottom <= box.top || r.top >= box.bottom) continue;
    if (near(r) >= reach && near(r) > depth + 1) break;
    depth = Math.max(depth, edge === 'top' ? r.bottom - box.top : box.bottom - r.top);
    left = Math.min(left, r.left); right = Math.max(right, r.right);
  }
  return depth && (right - left < (box.right - box.left) * 0.75 ? -1 : Math.ceil(depth));
}

/** Which edges of a scrolled box have content past them; a pixel of rounding is no content. */
function pastEdges(top, view, content) {
  return {above: top > 1, below: content - view - top > 1};
}

(() => {
  if (typeof document === 'undefined') return;
  const fine = matchMedia('(hover: hover) and (pointer: fine)').matches;
  // The scroller's own bar axis, or '' when it is not one this component styles.
  let barAxis = () => '';

  // Hideaway. The attribute is outside both observers' interest, so showing a bar never
  // re-measures anything.
  const timers = new Map();
  function show(el, ms) {
    if (!el.hasAttribute('data-wa-scrolling')) el.setAttribute('data-wa-scrolling', '');
    clearTimeout(timers.get(el));
    timers.set(el, setTimeout(() => { timers.delete(el); el.removeAttribute('data-wa-scrolling'); }, ms));
  }
  document.addEventListener('scroll', (e) => {
    show(e.target === document ? document.documentElement : e.target, 900);
  }, {capture: true, passive: true});
  if (fine) {
    let frame = 0, last = null;
    document.addEventListener('pointermove', (e) => {
      last = e;
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        for (let el = last.target instanceof Element ? last.target : null; el; el = el.parentElement) {
          const axis = barAxis(el);
          if (axis && nearBarEdge(el.getBoundingClientRect(), last.clientX, last.clientY, axis)) { show(el, 600); return; }
        }
      });
    }, {passive: true});
  }

  const skipped = el => el instanceof SVGElement || el.classList.contains('wa-scrollbar') || el.isContentEditable
    || /^(TEXTAREA|INPUT|SELECT|IFRAME)$/.test(el.tagName);
  const styled = CSS.supports('selector(::-webkit-scrollbar)');
  // Firefox: a scroller whose native bar gave way to the drawn thumb still shows a bar.
  let drawn = () => false;

  // Edge fade. Shorter boxes than this stay whole: two fades would cover most of them.
  const LEAST = 80, REACH = 32; // REACH: --wa-fade-size in scrollbars.css
  const faded = new Map(); // scroller -> the observer of its size and its content's
  const pins = new Map(); // sticky element -> the edges it sticks to
  const layers = new Set(); // fixed elements
  const onTop = el => { try { return el.matches(':modal, :popover-open'); } catch { return false; } };
  const seen = el => (el.checkVisibility ? el.checkVisibility({checkOpacity: true, checkVisibilityCSS: true}) : el.getClientRects().length > 0);
  // The top layer is outside every mask, so what it holds is no concern of the scroller's.
  function cutOff(el, layer) {
    if (!layer.isConnected || !el.contains(layer) || !seen(layer)) return false;
    for (let at = layer; at !== el; at = at.parentElement) if (onTop(at)) return false;
    return true;
  }
  // This component's own style writes are not page changes to measure again.
  const own = new Map(); // scroller -> its records still to come
  function setDepth(el, edge, px) {
    const name = `--wa-fade-${edge}-at`, value = px > 0 ? px + 'px' : '';
    if (el.style.getPropertyValue(name) === value) return;
    own.set(el, (own.get(el) || 0) + 1);
    if (value) el.style.setProperty(name, value); else el.style.removeProperty(name);
  }
  function covered(el) {
    for (const layer of layers) if (cutOff(el, layer)) return true;
    return false;
  }
  function edges(el) {
    const view = el.clientHeight, {above, below} = pastEdges(el.scrollTop, view, el.scrollHeight);
    const on = view >= LEAST && (above || below) && !covered(el);
    const depth = {top: 0, bottom: 0};
    if (on && pins.size) {
      const parts = {top: [], bottom: []};
      for (const [pin, sticks] of pins) {
        if (!pin.isConnected) { pins.delete(pin); continue; }
        if (pin.parentElement.closest('.wa-scroll-y, .wa-scroll-x') !== el) continue;
        const rect = pin.getBoundingClientRect();
        if (sticks.top) parts.top.push(rect);
        if (sticks.bottom) parts.bottom.push(rect);
      }
      const box = el.getBoundingClientRect();
      for (const edge of ['top', 'bottom']) depth[edge] = pinnedDepth(box, parts[edge], edge, REACH);
    }
    for (const edge of ['top', 'bottom']) setDepth(el, edge, on ? depth[edge] : 0);
    el.toggleAttribute('data-wa-fading', on);
    el.toggleAttribute('data-wa-above', on && above && depth.top >= 0);
    el.toggleAttribute('data-wa-below', on && below && depth.bottom >= 0);
  }
  /** Measures `el` with its fade put in place at once instead of eased in. */
  function edgesNow(el) {
    el.setAttribute('data-wa-now', '');
    edges(el);
    void getComputedStyle(el).getPropertyValue('--wa-fade-top'); // taken up while nothing is eased
    el.removeAttribute('data-wa-now');
  }
  function fade(el, cs) {
    const choice = el.closest('[data-wa-fade]')?.dataset.waFade;
    const asked = el.dataset.waFade === 'on';
    const on = el.isConnected && el.classList.contains('wa-scroll-y') && choice !== 'off'
      && el !== document.body && el !== document.documentElement && (asked || !paintsBox(cs));
    if (on === faded.has(el)) return;
    if (faded.has(el)) {
      faded.get(el).disconnect(); faded.delete(el);
      for (const name of ['data-wa-fading', 'data-wa-above', 'data-wa-below']) el.removeAttribute(name);
      for (const edge of ['top', 'bottom']) setDepth(el, edge, 0);
    }
    if (!on) return;
    // The first rows that do not fit bring their fade with them.
    const sizes = new ResizeObserver(() => (el.hasAttribute('data-wa-fading') ? edges(el) : edgesNow(el)));
    for (const box of [el, ...el.children]) sizes.observe(box);
    faded.set(el, sizes);
    edgesNow(el);
  }
  // One measure per scroller and frame, before the frame is painted.
  const due = new Set();
  let dueFrame = 0;
  function measure(el) {
    due.add(el);
    dueFrame ||= requestAnimationFrame(() => { dueFrame = 0; for (const one of due) if (faded.has(one)) edges(one); due.clear(); });
  }
  document.addEventListener('scroll', (e) => { if (faded.has(e.target)) measure(e.target); }, {capture: true, passive: true});
  // A pinned bar that slid in or out is measured again where it came to rest.
  for (const type of ['animationend', 'transitionend']) document.addEventListener(type, (e) => {
    const el = pins.has(e.target) && e.target.parentElement?.closest('.wa-scroll-y');
    if (el && faded.has(el)) measure(el);
  }, true);

  if (styled) barAxis = (el) => el.classList.contains('wa-scroll-y') ? 'y' : el.classList.contains('wa-scroll-x') ? 'x' : '';
  // Only elements that were added or changed are measured again. A marked sideways
  // scroller reads overflow-x: scroll, which keeps it marked; the marks and resets below
  // change nothing on a second pass, so their own mutation records settle at once.
  function mark(el) {
    if (skipped(el)) return;
    const cs = getComputedStyle(el);
    // Each value read costs time on every element of the page: most are done after two.
    let kind = cs.overflow === 'visible' ? '' : gutterClass(cs.overflowX, cs.overflowY);
    if (kind && cs.scrollbarWidth === 'none' && !drawn(el)) kind = '';
    el.classList.toggle('wa-scroll-y', kind === 'wa-scroll-y');
    el.classList.toggle('wa-scroll-x', kind === 'wa-scroll-x');
    if (styled && kind && cs.scrollbarWidth === 'thin') el.style.scrollbarWidth = 'auto';
    if (styled && kind && cs.scrollbarColor !== 'auto') el.style.scrollbarColor = 'auto';
    const {position} = cs;
    const sticks = position === 'sticky' && {top: cs.top !== 'auto', bottom: cs.bottom !== 'auto'};
    if (sticks && (sticks.top || sticks.bottom)) pins.set(el, sticks); else pins.delete(el);
    if (position === 'fixed') layers.add(el); else layers.delete(el);
    if (kind === 'wa-scroll-y' || faded.has(el)) fade(el, cs);
  }
  // Added elements often lie inside one another: each is looked at once in a pass.
  function markAll(list, done) {
    for (const el of list) if (!done.has(el)) { done.add(el); mark(el); }
  }
  const pending = new Set();
  let timer = 0;
  function flush() {
    timer = 0;
    const roots = [...pending];
    pending.clear();
    const done = new Set();
    for (const el of roots) if (el.isConnected && !done.has(el)) markAll([el, ...el.querySelectorAll('*')], done);
    for (const el of [...faded.keys()]) if (el.isConnected) measure(el); else { faded.get(el).disconnect(); faded.delete(el); }
    for (const el of layers) if (!el.isConnected) layers.delete(el);
  }
  // New content is marked in the frame that first paints it, before the slower pass over every change.
  // Of what is added deep inside a faded scroller (an answer being written, a table's rows) only the
  // element and its children are looked at, for a pinned heading. Very large additions wait.
  const MOST_EARLY = 6000;
  const early = new Set();
  let earlyFrame = 0;
  function markEarly() {
    earlyFrame = 0;
    const scrollers = new Set(), done = new Set();
    for (const el of early) {
      if (!el.isConnected) continue;
      const scroller = el.parentElement?.closest('[data-wa-fading]');
      const deep = scroller && scroller !== el.parentElement;
      const inside = deep ? el.children : el.getElementsByTagName('*');
      if (inside.length > MOST_EARLY) continue;
      const known = pins.size;
      markAll([el, ...inside], done);
      if (faded.has(el.parentElement)) scrollers.add(el.parentElement);
      else if (deep && pins.size > known) scrollers.add(scroller);
    }
    early.clear();
    for (const el of scrollers) edgesNow(el);
  }
  const queue = el => { pending.add(el); timer ||= setTimeout(flush, 120); };
  // A layer that opens is found before the next frame, so its first one is not cut off.
  const touched = new Set();
  let touchFrame = 0;
  function openLayers() {
    touchFrame = 0;
    let found = false;
    for (const el of touched) if (el.isConnected && (layers.has(el) || getComputedStyle(el).position === 'fixed')) { layers.add(el); found = true; }
    touched.clear();
    if (found) for (const el of faded.keys()) edges(el);
  }
  new MutationObserver(records => {
    for (const r of records) {
      if (r.attributeName === 'style' && own.has(r.target)) {
        const left = own.get(r.target) - 1;
        if (left) own.set(r.target, left); else own.delete(r.target);
        continue;
      }
      const changed = r.type === 'attributes' ? [r.target] : [...r.addedNodes].filter(n => n.nodeType === 1);
      const masked = changed.length > 0 && faded.size > 0 && r.target.closest?.('[data-wa-fading]');
      for (const n of changed) {
        queue(n);
        if (masked || layers.has(n)) touched.add(n);
        if (r.type === 'attributes') continue;
        faded.get(r.target)?.observe(n);
        early.add(n);
        earlyFrame ||= requestAnimationFrame(markEarly);
      }
      if (!r.removedNodes.length) continue;
      if (faded.has(r.target)) measure(r.target);
      if (layers.size) timer ||= setTimeout(flush, 120); // a closed layer
    }
    if (touched.size) touchFrame ||= requestAnimationFrame(openLayers);
  }).observe(document.documentElement, {subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'style', 'hidden', 'data-wa-fade']});
  addEventListener('resize', () => queue(document.body));
  const start = () => queue(document.body);
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start);
  else start();
  if (styled) return;

  // Firefox on a touch device keeps its native overlay bars.
  if (!fine) return;

  // Firefox: the drawn thumb.
  const SIZE = 8; // --wa-scrollbar-size in scrollbars.css
  const bars = new Map(); // scroller -> {y, x} thumbs
  const scrolls = v => v === 'auto' || v === 'scroll';
  drawn = (el) => bars.has(el);
  barAxis = (el) => { const bar = bars.get(el); return !bar ? '' : bar.cy ? 'y' : bar.cx ? 'x' : ''; };

  function thumb(el, axis) {
    const t = document.createElement('div');
    t.className = 'wa-scrollbar';
    t.setAttribute('aria-hidden', 'true');
    t.addEventListener('pointerdown', e => {
      if (e.button !== 0) return;
      e.preventDefault();
      t.setPointerCapture(e.pointerId);
      t.classList.add('dragging');
      const y = axis === 'y', start = y ? e.clientY : e.clientX, from = y ? el.scrollTop : el.scrollLeft;
      const view = y ? el.clientHeight : el.clientWidth, content = y ? el.scrollHeight : el.scrollWidth;
      const g = scrollThumb(view, content, from);
      const move = m => {
        const delta = (y ? m.clientY : m.clientX) - start;
        el[y ? 'scrollTop' : 'scrollLeft'] = from + delta * (content - view) / Math.max(1, view - g.size);
      };
      const end = () => { t.classList.remove('dragging'); t.removeEventListener('pointermove', move); };
      t.addEventListener('pointermove', move);
      t.addEventListener('pointerup', end, {once: true});
      t.addEventListener('pointercancel', end, {once: true});
    });
    return t;
  }

  function place(el, t, axis, enabled) {
    const y = axis === 'y';
    const g = enabled && scrollThumb(y ? el.clientHeight : el.clientWidth,
      y ? el.scrollHeight : el.scrollWidth, y ? el.scrollTop : el.scrollLeft);
    if (!g) { t.hidden = true; return; }
    // Content coordinates: the thumb rides at the visible edge of the scrolled box.
    const x0 = el.scrollLeft + (y ? el.clientWidth - SIZE : g.offset);
    const y0 = el.scrollTop + (y ? g.offset : el.clientHeight - SIZE);
    t.hidden = false;
    t.style.transform = `translate(${x0}px, ${y0}px)`;
    t.style[y ? 'height' : 'width'] = g.size + 'px';
    if (!t.isConnected) el.append(t);
  }

  function draw(el) {
    const bar = bars.get(el);
    place(el, bar.y, 'y', bar.cy);
    place(el, bar.x, 'x', bar.cx);
  }

  // Rescans every element after DOM changes (throttled), as the old component did.
  function scan() {
    // Positioned thumbs count as scrollable overflow; hide them so shrunken
    // content is measured without the previous thumb position.
    for (const [el, bar] of bars) {
      if (!el.isConnected) { bar.y.remove(); bar.x.remove(); bars.delete(el); }
      else bar.y.hidden = bar.x.hidden = true;
    }
    for (const el of document.body.querySelectorAll('*')) {
      if (skipped(el)) continue;
      let bar = bars.get(el);
      if (!bar && el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1) continue;
      const cs = getComputedStyle(el);
      const cy = scrolls(cs.overflowY), cx = scrolls(cs.overflowX);
      if (!bar) {
        // Scrollers that hide their bar on purpose (carousels) stay hidden.
        if ((!cy && !cx) || cs.scrollbarWidth === 'none') continue;
        el.style.scrollbarWidth = 'none';
        if (cs.position === 'static') el.style.position = 'relative';
        bar = {y: thumb(el, 'y'), x: thumb(el, 'x')};
        bars.set(el, bar);
        queue(el);
      }
      bar.cy = cy; bar.cx = cx;
      draw(el);
    }
  }

  let scanTimer = 0, lastScan = 0;
  function queueScan() {
    if (scanTimer) return;
    scanTimer = setTimeout(() => { scanTimer = 0; lastScan = Date.now(); scan(); },
      Math.max(0, 250 - (Date.now() - lastScan)));
  }
  const moved = new Set();
  let frame = 0;
  document.addEventListener('scroll', e => {
    if (!bars.has(e.target)) return;
    moved.add(e.target);
    frame ||= requestAnimationFrame(() => { frame = 0; for (const el of moved) draw(el); moved.clear(); });
  }, {capture: true, passive: true});
  for (const type of ['input', 'load', 'transitionend']) document.addEventListener(type, queueScan, true);
  addEventListener('resize', queueScan);
  new MutationObserver(records => {
    // Thumb moves and insertions are this component's own writes.
    if (records.some(r => !r.attributeName?.startsWith('data-wa-') && !(r.target.classList?.contains('wa-scrollbar')
      || [...r.addedNodes, ...r.removedNodes].every(n => n.classList?.contains('wa-scrollbar'))
        && r.addedNodes.length + r.removedNodes.length > 0))) queueScan();
  }).observe(document.documentElement, {subtree: true, childList: true, attributes: true, characterData: true});
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', queueScan);
  else queueScan();
})();
