/* Shared scrollbar behaviour, moved from web/components/scrollbars/scrollbars.js (styles in
   scrollbars.css). A classic script, loaded once by the page, that does four jobs:

   - Hideaway (every device): a scroller carries data-wa-scrolling while it scrolls and for a
     moment after, and (mouse) while the pointer rests near the edge its bar runs along; the
     thumb is drawn only then.
   - Edge fade (every device): a vertical scroller marked data-wa-fade carries data-wa-above and
     data-wa-below while content lies past its top or bottom, also when its content grows or
     shrinks without a scroll; the styles fade that edge.
   - Marks (Chromium and Safari, every device): marks every element that scrolls with
     .wa-scroll-y (vertical) or .wa-scroll-x (sideways only); on a mouse device the marked
     ones reserve the bar's room before their content needs it. A thin or coloured native bar
     (scrollbar-width/scrollbar-color) would switch the shared thumb off in Chromium, so those
     are reset to the shared one; scrollbar-width:none stays hidden.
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

  // Edge fade.
  const faded = new Map(); // scroller -> the observer of its size and its content's
  function edges(el) {
    const {above, below} = pastEdges(el.scrollTop, el.clientHeight, el.scrollHeight);
    el.toggleAttribute('data-wa-above', above);
    el.toggleAttribute('data-wa-below', below);
  }
  function fade(el) {
    const on = el.hasAttribute('data-wa-fade') && el.isConnected;
    if (on === faded.has(el)) return;
    if (!on) {
      faded.get(el).disconnect(); faded.delete(el);
      el.removeAttribute('data-wa-above'); el.removeAttribute('data-wa-below');
      return;
    }
    const sizes = new ResizeObserver(() => edges(el));
    for (const box of [el, ...el.children]) sizes.observe(box);
    faded.set(el, sizes);
    edges(el);
  }
  document.addEventListener('scroll', (e) => { if (faded.has(e.target)) edges(e.target); }, {capture: true, passive: true});
  new MutationObserver((records) => {
    for (const r of records) {
      if (r.type === 'attributes') { fade(r.target); continue; }
      const sizes = faded.get(r.target);
      for (const n of r.addedNodes) {
        if (n.nodeType !== 1) continue;
        sizes?.observe(n);
        if (n.hasAttribute('data-wa-fade')) fade(n);
        for (const el of n.querySelectorAll('[data-wa-fade]')) fade(el);
      }
      if (sizes) edges(r.target);
      if (r.removedNodes.length) for (const el of [...faded.keys()]) if (!el.isConnected) fade(el);
    }
  }).observe(document.documentElement, {subtree: true, childList: true, attributes: true, attributeFilter: ['data-wa-fade']});
  for (const el of document.querySelectorAll('[data-wa-fade]')) fade(el);

  const skipped = el => el.classList.contains('wa-scrollbar') || el.isContentEditable
    || /^(TEXTAREA|INPUT|SELECT|IFRAME|svg|path)$/.test(el.tagName);

  if (CSS.supports('selector(::-webkit-scrollbar)')) {
    barAxis = (el) => el.classList.contains('wa-scroll-y') ? 'y' : el.classList.contains('wa-scroll-x') ? 'x' : '';
    // Only elements that were added or changed are measured again. A marked sideways
    // scroller reads overflow-x: scroll, which keeps it marked; the marks and resets below
    // change nothing on a second pass, so their own mutation records settle at once.
    function mark(el) {
      if (skipped(el)) return;
      const cs = getComputedStyle(el);
      const kind = cs.scrollbarWidth === 'none' ? '' : gutterClass(cs.overflowX, cs.overflowY);
      el.classList.toggle('wa-scroll-y', kind === 'wa-scroll-y');
      el.classList.toggle('wa-scroll-x', kind === 'wa-scroll-x');
      if (kind && cs.scrollbarWidth === 'thin') el.style.scrollbarWidth = 'auto';
      if (kind && cs.scrollbarColor !== 'auto') el.style.scrollbarColor = 'auto';
    }
    const pending = new Set();
    let timer = 0;
    function flush() {
      timer = 0;
      const roots = [...pending];
      pending.clear();
      for (const el of roots) {
        if (!el.isConnected) continue;
        mark(el);
        for (const child of el.querySelectorAll('*')) mark(child);
      }
    }
    const queue = el => { pending.add(el); timer ||= setTimeout(flush, 120); };
    new MutationObserver(records => {
      for (const r of records) {
        if (r.type === 'attributes') { if (r.target.nodeType === 1) queue(r.target); }
        else for (const n of r.addedNodes) if (n.nodeType === 1) queue(n);
      }
    }).observe(document.documentElement, {subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'style', 'hidden']});
    addEventListener('resize', () => queue(document.body));
    const start = () => queue(document.body);
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start);
    else start();
    return;
  }

  // Firefox on a touch device keeps its native overlay bars.
  if (!fine) return;

  // Firefox: the drawn thumb.
  const SIZE = 8; // --wa-scrollbar-size in scrollbars.css
  const bars = new Map(); // scroller -> {y, x} thumbs
  const scrolls = v => v === 'auto' || v === 'scroll';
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
  const pending = new Set();
  let frame = 0;
  document.addEventListener('scroll', e => {
    if (!bars.has(e.target)) return;
    pending.add(e.target);
    frame ||= requestAnimationFrame(() => { frame = 0; for (const el of pending) draw(el); pending.clear(); });
  }, {capture: true, passive: true});
  for (const type of ['input', 'load', 'transitionend']) document.addEventListener(type, queueScan, true);
  addEventListener('resize', queueScan);
  new MutationObserver(records => {
    // Thumb moves and insertions are this component's own writes.
    if (records.some(r => r.attributeName !== 'data-wa-scrolling' && !(r.target.classList?.contains('wa-scrollbar')
      || [...r.addedNodes, ...r.removedNodes].every(n => n.classList?.contains('wa-scrollbar'))
        && r.addedNodes.length + r.removedNodes.length > 0))) queueScan();
  }).observe(document.documentElement, {subtree: true, childList: true, attributes: true, characterData: true});
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', queueScan);
  else queueScan();
})();
