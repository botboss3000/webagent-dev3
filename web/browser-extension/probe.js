// Injected into each agent tab beside the overlay, in the extension's own script world (Chrome:
// the overlay world; Firefox: the content-script world), so page scripts cannot fake its answers.
// Two jobs, shared by both page drivers:
// - aim(el): a point where `el` itself is the topmost thing, or what covers it at every point tried.
// - watch() / changes(): counts the page's DOM changes after an agent action, so the action's
//   result waits until the page has stopped changing (core.js settle), not only until it loaded.
(() => {
  if (window.__webagentProbe) return;
  const OVERLAY = 'WEBAGENT-OVERLAY';
  const clean = text => String(text || '').replace(/\s+/g, ' ').trim();

  // The element topmost at (x, y) in `doc`, inside open shadow roots too.
  function topmost(doc, x, y) {
    let hit = doc.elementFromPoint(x, y);
    while (hit?.shadowRoot) {
      const inner = hit.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === hit) break;
      hit = inner;
    }
    return hit;
  }

  // Controls a click could press instead of the target, when one sits inside it.
  const ROLES = new Set(['button', 'link', 'checkbox', 'radio', 'switch', 'tab', 'menuitem', 'menuitemcheckbox',
    'menuitemradio', 'option', 'textbox', 'searchbox', 'combobox', 'slider', 'spinbutton', 'treeitem']);
  const interactive = node => node.nodeType === 1 && ((node.tagName === 'A' && node.hasAttribute('href'))
    || /^(BUTTON|INPUT|SELECT|TEXTAREA|SUMMARY)$/.test(node.tagName) || ROLES.has(node.getAttribute('role')));

  // Whether a click on `hit` reaches `el`: `el` itself, or something inside it (across shadow
  // roots) or inside one of its labels (a custom checkbox drawn over a hidden input), with no
  // other control in between. Otherwise {inner}: the control in between, which the click would press.
  function reaches(hit, el) {
    let inner = null;
    for (let node = hit; node; node = node.parentNode || node.host) {
      if (node === el) return inner ? {inner, label: false} : true;
      if (node.tagName === 'LABEL' && node.control === el) return inner ? {inner, label: true} : true;
      if (!inner && interactive(node)) inner = node;
    }
    return false;
  }

  // What covers the control, without the page's own text (a refusal is not yet marked as page
  // content): its ARIA role when it is a known one, otherwise its tag.
  const KNOWN = new Set([...ROLES, 'dialog', 'alertdialog', 'banner', 'alert', 'status', 'region', 'navigation',
    'img', 'presentation', 'none', 'tooltip', 'menu', 'listbox', 'complementary', 'form', 'search']);
  function describe(node) {
    const role = node.getAttribute?.('role');
    if (KNOWN.has(role)) return `a ${role}`;
    const TAGS = {A: 'link', BUTTON: 'button', INPUT: 'field', SELECT: 'drop-down', TEXTAREA: 'text area', SUMMARY: 'summary'};
    return TAGS[node.tagName] ? `a ${TAGS[node.tagName]}` : `a ${String(node.tagName || 'element').toLowerCase()} element`;
  }

  // The visible boxes worth aiming at: the control's own, or its labels' when the control is
  // hidden (zero size or transparent, as in custom checkboxes).
  function boxes(el) {
    const own = [...el.getClientRects()].filter(r => r.width > 0 && r.height > 0);
    const style = el.ownerDocument.defaultView.getComputedStyle(el);
    if (own.length && style.opacity !== '0' && style.visibility !== 'hidden') return own;
    const labels = [...(el.labels || [])].flatMap(l => [...l.getClientRects()]).filter(r => r.width > 0 && r.height > 0);
    return labels.length ? labels : own;
  }

  // Points tried per box: centre first, then inward of each corner and the middle of each side.
  function points(rect) {
    const at = (fx, fy) => ({x: rect.left + rect.width * fx, y: rect.top + rect.height * fy});
    return [at(.5, .5), at(.2, .5), at(.8, .5), at(.5, .25), at(.5, .75), at(.2, .25), at(.8, .25), at(.2, .75), at(.8, .75)];
  }

  // Offset of `doc`'s frame inside the top document (same-origin frames only).
  function offset(doc) {
    let x = 0, y = 0;
    for (let win = doc.defaultView; win && win !== window; win = win.parent) {
      const frame = win.frameElement?.getBoundingClientRect();
      if (!frame) break;
      x += frame.left; y += frame.top;
    }
    return {x, y};
  }

  // Whether `el` is in effect just `inner` (a padded tab or menu item around one link): the same
  // non-empty text, no other control, no picture or other non-text content outside it (decorations
  // hidden with aria-hidden aside), and no name of its own that differs.
  function sameAs(el, inner) {
    const text = clean(inner.textContent);
    if (!text || clean(el.textContent) !== text) return false;
    const outside = node => node !== inner && !inner.contains(node);
    if ([...el.querySelectorAll('*')].some(n => outside(n) && interactive(n))) return false;
    if ([...el.querySelectorAll('img, svg, picture, video, canvas, [role=img]')]
      .some(n => outside(n) && !n.closest('[aria-hidden="true"]'))) return false;
    let own = el.getAttribute('aria-label');
    const ids = el.getAttribute('aria-labelledby');
    if (ids) own = ids.split(/\s+/).map(id => el.ownerDocument.getElementById(id)?.textContent || '').join(' ');
    return own == null || clean(own) === text;
  }

  // The inner control aim() chose to press for a target it fills (page.js clicks that one).
  const chosen = new WeakMap();

  function aim(el) {
    const doc = el.ownerDocument;
    const {innerWidth: w, innerHeight: h} = doc.defaultView;
    const rects = boxes(el);
    const shift = offset(doc);
    const outer = el.getBoundingClientRect();
    const rect = {x: outer.left + shift.x, y: outer.top + shift.y, width: outer.width, height: outer.height};
    chosen.delete(el);
    if (!rects.length) return {hidden: true, rect};
    // The centre lands on the one control the target in effect is (sameAs): that control is pressed
    // there, and its click still bubbles to the target's own handler.
    const centre = points(rects[0])[0];
    if (centre.x >= 0 && centre.y >= 0 && centre.x < w && centre.y < h) {
      const hit = topmost(doc, centre.x, centre.y);
      const reached = hit && reaches(hit, el);
      if (reached?.inner && !reached.label && sameAs(el, reached.inner)) {
        chosen.set(el, reached.inner);
        return {x: centre.x + shift.x, y: centre.y + shift.y, rect};
      }
    }
    let cover = null, inner = null, first = null, fills = true;
    for (const box of rects) {
      for (const p of points(box)) {
        // A point outside the window or covered means the inner control is not known to fill the target.
        if (p.x < 0 || p.y < 0 || p.x >= w || p.y >= h) { fills = false; continue; }
        const hit = topmost(doc, p.x, p.y);
        const reached = hit && reaches(hit, el);
        if (reached === true) return {x: p.x + shift.x, y: p.y + shift.y, rect};
        if (reached?.inner) {
          // Through a label (a checkbox whose label is a "Terms" link) pressing it would not tick the box.
          if (reached.label || (inner && inner !== reached.inner)) fills = false;
          inner ??= reached.inner;
          first ??= p;
        } else {
          fills = false;
          if (hit && !cover && hit.tagName !== OVERLAY) cover = hit;
        }
      }
    }
    // One control fills the whole target (a menu item or tab made of a single link): read() lists only
    // the outer one, so clicking it means pressing that inner control, as the person's click would.
    // Only when every point tried hit that same control through the target itself, none covered or
    // outside the window; otherwise refused (covered first, so the agent clears that).
    if (inner && fills) {
      chosen.set(el, inner);
      return {x: first.x + shift.x, y: first.y + shift.y, rect};
    }
    if (cover) return {covered: describe(cover), rect};
    if (inner) return {inner: describe(inner), rect};
    return {covered: cover ? describe(cover) : 'the edge of the window', rect};
  }

  // ---- Changes after an action -------------------------------------------------------------

  let watching = null;
  function watch() {
    watching?.observer.disconnect();
    const state = {count: 0, last: performance.now(), observer: null};
    state.observer = new MutationObserver(records => {
      // The overlay's own host changes are the agent's drawing, not the page's.
      const real = records.filter(r => r.target.nodeName !== OVERLAY
        && ![...r.addedNodes, ...r.removedNodes].every(n => n.nodeName === OVERLAY));
      if (!real.length) return;
      state.count += real.length;
      state.last = performance.now();
    });
    state.observer.observe(document, {subtree: true, childList: true, attributes: true, characterData: true});
    watching = state;
    return true;
  }
  // Null when this document has no watch (a new page since watch()).
  const changes = () => watching && {count: watching.count, quiet: Math.round(performance.now() - watching.last),
    ready: document.readyState};

  window.__webagentProbe = {aim, watch, changes, chosen: el => chosen.get(el) || el};
})();
