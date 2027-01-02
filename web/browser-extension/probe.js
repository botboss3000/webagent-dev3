// Injected into each agent tab beside the overlay, in the extension's own script world (Chrome:
// the overlay world; Firefox: the content-script world), so page scripts cannot fake its answers.
// Two jobs, shared by both page drivers:
// - aim(el): a point where `el` itself is the topmost thing, or what covers it at every point tried.
// - watch() / changes(): counts the page's DOM changes after an agent action, so the action's
//   result waits until the page has stopped changing (core.js settle), not only until it loaded.
// - clickables() / modal(): what a read lists as a control though it has no role, and the open
//   modal dialog a read is limited to (both drivers' read).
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
  // Elements the latest read listed as clickable count as controls too, so a click on an outer
  // clickable that would press an inner one follows the same rule as for any control (aim()).
  const marked = new WeakSet();
  const interactive = node => node.nodeType === 1 && ((node.tagName === 'A' && node.hasAttribute('href'))
    || /^(BUTTON|INPUT|SELECT|TEXTAREA|SUMMARY)$/.test(node.tagName) || ROLES.has(node.getAttribute('role'))
    || marked.has(node));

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
    if (typeof node === 'string') return node;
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

  // Where a frame element shows its document: its content box (inside border and padding), and
  // whether it shows it at its own size (a frame scaled by CSS is not aimed into).
  function content(frame) {
    const r = frame.getBoundingClientRect();
    const style = frame.ownerDocument.defaultView.getComputedStyle(frame);
    const x = r.left + frame.clientLeft + parseFloat(style.paddingLeft || 0);
    const y = r.top + frame.clientTop + parseFloat(style.paddingTop || 0);
    // A transform (scale, rotation, mirroring, skew) or zoom on the frame or anything around it in
    // its page draws the frame at another size or the wrong way round: only a plain shift is aimed through.
    const sized = Math.abs(r.width - frame.offsetWidth) > 1 || Math.abs(r.height - frame.offsetHeight) > 1;
    return {x, y, scaled: sized || !shiftedOnly(frame)};
  }

  // Whether `el` and every element around it in its document (shadow hosts included) is drawn as
  // laid out, at most moved: no scale, rotation, mirroring or skew, through `transform` or the
  // separate `scale` and `rotate` properties.
  function shiftedOnly(el) {
    for (let node = el; node && node.nodeType === 1; node = node.parentNode?.nodeType === 11 ? node.parentNode.host : node.parentNode) {
      const style = node.ownerDocument.defaultView.getComputedStyle(node);
      if ((style.scale && style.scale !== 'none') || (style.rotate && style.rotate !== 'none')) return false;
      const t = style.transform;
      if (!t || t === 'none') continue;
      const m = t.match(/^matrix\(([^)]+)\)$/);
      if (!m) return false;
      const [a, b, c, d] = m[1].split(',').map(Number);
      if (a !== 1 || b !== 0 || c !== 0 || d !== 1) return false;
    }
    return true;
  }

  // Offset of `doc`'s frame inside this script's own document (same-origin frames only).
  function offset(doc) {
    let x = 0, y = 0;
    for (let win = doc.defaultView; win && win !== window; win = win.parent) {
      if (!win.frameElement) break;
      const box = content(win.frameElement);
      x += box.x; y += box.y;
    }
    return {x, y};
  }

  // What covers point `p` of `doc` in the documents around it, up to this script's own: at each
  // frame on the way the frame element itself must be topmost there. A string when it cannot be
  // told (a frame drawn at another size, or the point outside an outer window); null when clear.
  function above(doc, p) {
    let {x, y} = p;
    for (let win = doc.defaultView; win && win !== window; win = win.parent) {
      const frame = win.frameElement;
      if (!frame) return null;
      const box = content(frame);
      if (box.scaled) return 'a frame drawn at another size';
      x += box.x; y += box.y;
      const outer = frame.ownerDocument;
      const {innerWidth: w, innerHeight: h} = outer.defaultView;
      if (x < 0 || y < 0 || x >= w || y >= h) return 'the edge of the window';
      const hit = topmost(outer, x, y);
      if (hit !== frame) return hit || 'the edge of the window';
    }
    return null;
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
    // The agent's bar makes way first where this script shares its world (overlay.js clear).
    window.__webagentOverlay?.clear?.(rect);
    chosen.delete(el);
    if (!rects.length) return {hidden: true, rect};
    // The centre lands on the one control the target in effect is (sameAs): that control is pressed
    // there, and its click still bubbles to the target's own handler.
    const centre = points(rects[0])[0];
    if (centre.x >= 0 && centre.y >= 0 && centre.x < w && centre.y < h) {
      const hit = topmost(doc, centre.x, centre.y);
      const reached = hit && reaches(hit, el);
      if (reached?.inner && !reached.label && sameAs(el, reached.inner) && !above(doc, centre)) {
        chosen.set(el, reached.inner);
        return {x: centre.x + shift.x, y: centre.y + shift.y, rect};
      }
    }
    let cover = null, inner = null, first = null, fills = true, ownBar = false;
    for (const box of rects) {
      for (const p of points(box)) {
        // A point outside the window or covered means the inner control is not known to fill the target.
        if (p.x < 0 || p.y < 0 || p.x >= w || p.y >= h) { fills = false; continue; }
        const hit = topmost(doc, p.x, p.y);
        let reached = hit && reaches(hit, el);
        // Something in an outer document drawn over the frame covers the control there too.
        const over = reached && above(doc, p);
        if (over) { reached = false; fills = false; if (over.tagName === OVERLAY) ownBar = true; else cover ??= over; continue; }
        if (reached === true) return {x: p.x + shift.x, y: p.y + shift.y, rect};
        if (reached?.inner) {
          // Through a label (a checkbox whose label is a "Terms" link) pressing it would not tick the box.
          if (reached.label || (inner && inner !== reached.inner)) fills = false;
          inner ??= reached.inner;
          first ??= p;
        } else {
          fills = false;
          if (hit?.tagName === OVERLAY) ownBar = true;
          else if (hit && !cover) cover = hit;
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
    return {covered: cover ? describe(cover) : ownBar ? "the agent's own bar, which had no room to move" : 'the edge of the window', rect};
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

  // Elements a page made clickable without saying so (a div with a click handler): not a control
  // (any other role, such as main, region or presentation, does not count), not inside one and
  // holding none, a name the person can see, and an onclick attribute or a pointer cursor its
  // parent does not already have (so a pointer area counts once, as its outermost element). One
  // inside another is listed too; aim() then treats it as the outer one's inner control. Handlers
  // added in the page's own script are not visible to the extension; the cursor is the sign such
  // pages give. At most CLICKABLE_LIMIT, in document order.
  const CLICKABLE_TEXT = 80, CLICKABLE_LIMIT = 200;
  const control = el => (interactive(el) && !marked.has(el)) || el.tagName === 'LABEL' || el.isContentEditable;
  // Nothing when a secret editable area is inside (secret.js): its text would be the name.
  const ownText = el => [el, ...el.querySelectorAll('select,[contenteditable],[role]')].some(its => window.__webagentSecret?.of(its)) ? '' : el.innerText;
  const clickableName = el => clean(ownText(el)).slice(0, CLICKABLE_TEXT)
    || clean(el.getAttribute('aria-label') || el.getAttribute('title')).slice(0, CLICKABLE_TEXT);
  // What the latest clickables() call listed: a cover leaf is one only when that read did not
  // list it already. Not `marked`, which keeps every element ever listed, so a second read of the
  // same page would lose the cover's leaves.
  let listed = new Set();
  function clickables(root = document) {
    const found = [];
    for (const el of root.querySelectorAll('body *')) {
      if (found.length >= CLICKABLE_LIMIT) break;
      if (el.closest(OVERLAY) || control(el)) continue;
      const pointer = getComputedStyle(el).cursor === 'pointer'
        && getComputedStyle(el.parentElement).cursor !== 'pointer';
      if (!pointer && !el.hasAttribute('onclick')) continue;
      let around = false;
      for (let up = el.parentElement; up && !around; up = up.parentElement) around = control(up);
      if (around || [...el.querySelectorAll('*')].some(control)) continue;
      const name = clickableName(el);
      if (!name || clean(el.innerText).length > CLICKABLE_TEXT) continue;
      if (typeof el.checkVisibility === 'function' && !el.checkVisibility({visibilityProperty: true, opacityProperty: true})) continue;
      const box = el.getBoundingClientRect();
      if (box.width < 1 || box.height < 1) continue;
      found.push(el);
      marked.add(el);
    }
    listed = new Set(found);
    return found;
  }

  // Whether `el` is really in front: shown (opacity included), its box at least partly in the
  // window, and the topmost element at the centre of its visible part inside it (a closed dialog
  // kept transparent, off-screen or click-through fails this).
  // With `over`, only the part of `el` lying over that element counts (on top of the dialog).
  function onTop(el, over = null) {
    if (typeof el.checkVisibility === 'function' && !el.checkVisibility({visibilityProperty: true, opacityProperty: true})) return false;
    const box = el.getBoundingClientRect(), under = over?.getBoundingClientRect();
    const left = Math.max(box.left, 0, under?.left ?? 0), right = Math.min(box.right, innerWidth, under?.right ?? Infinity);
    const top = Math.max(box.top, 0, under?.top ?? 0), bottom = Math.min(box.bottom, innerHeight, under?.bottom ?? Infinity);
    if (right - left < 1 || bottom - top < 1) return false;
    const hit = topmost(document, (left + right) / 2, (top + bottom) / 2);
    return !!hit && (hit === el || el.contains(hit));
  }
  // The open modal dialog, if any, as {el, extras}: a <dialog> opened with showModal() (the rest of
  // the page is inert), else the aria-modal=true element that is really on top (onTop). For the
  // latter, `extras` are the positioned elements outside it that are also on top, such as a date
  // picker or option list the dialog opened at the end of <body>.
  function modal() {
    const native = [...document.querySelectorAll('dialog')].filter(el => el.matches(':modal'));
    if (native.length) return {el: native.at(-1), extras: []};
    const open = [...document.querySelectorAll('[aria-modal="true"]')].filter(node => onTop(node));
    const el = open.at(-1);
    if (!el) return null;
    const extras = [...document.querySelectorAll('body *')].filter(node => !node.contains(el) && !el.contains(node)
      && !node.closest(OVERLAY) && /^(fixed|absolute)$/.test(getComputedStyle(node).position) && onTop(node, el));
    // Only the outermost of those, so each is read once.
    return {el, extras: extras.filter(node => !extras.some(other => other !== node && other.contains(node)))};
  }

  // A fixed element drawn over the middle of the window without dialog markup (no role, no
  // aria-modal): an ad, a sign-up or consent box. It is only reported, never taken for the whole
  // page: the read lists it first and keeps the rest. It must cover at least COVER_AREA of the
  // window, leave real text outside it and lie over some of that text, so a page whose content
  // sits in a fixed wrapper (an app's root, or a fixed panel beside a fixed sidebar) is not one,
  // nor is a small floating button. Of the fixed elements around that
  // point, the outermost that passes is taken. `leaves` are short text-only
  // elements inside it in any language (a "Close" drawn as plain text), capped; each may be
  // clickable. Call after clickables(), whose elements are left to it.
  const COVER_OUTSIDE_TEXT = 40, COVER_AREA = 0.15, COVER_LEAF_TEXT = 40, COVER_LEAF_LIMIT = 12;
  // Whether page text outside `el` lies under its box (`box`): an element with text of its own,
  // neither inside `el` nor around it. At most COVER_SCAN elements are looked at.
  const COVER_SCAN = 3000;
  function hides(el, box) {
    let seen = 0;
    for (const other of document.body.querySelectorAll('*')) {
      if (++seen > COVER_SCAN) return false;
      if (el.contains(other) || other.contains(el) || other.closest(OVERLAY)) continue;
      if (![...other.childNodes].some(n => n.nodeType === 3 && n.data.trim())) continue;
      const r = other.getBoundingClientRect();
      if (r.width && r.height && r.left < box.right && r.right > box.left && r.top < box.bottom && r.bottom > box.top) return true;
    }
    return false;
  }
  function cover() {
    if (modal() || !document.body) return null;
    const x = innerWidth / 2, y = innerHeight / 2;
    const hit = topmost(document, x, y);
    if (!hit || hit.closest(OVERLAY)) return null;
    const all = clean(document.body.innerText).length;
    let el = null;
    for (let node = hit; node && node !== document.body && node !== document.documentElement; node = node.parentElement) {
      if (getComputedStyle(node).position !== 'fixed') continue;
      const inside = clean(node.innerText).length;
      const box = node.getBoundingClientRect();
      const area = Math.max(0, Math.min(box.right, innerWidth) - Math.max(box.left, 0))
        * Math.max(0, Math.min(box.bottom, innerHeight) - Math.max(box.top, 0));
      if (inside && all - inside >= COVER_OUTSIDE_TEXT && area >= COVER_AREA * innerWidth * innerHeight && hides(node, box)) el = node;
    }
    if (!el) return null;
    const leaves = [];
    for (const node of el.querySelectorAll('*')) {
      if (leaves.length >= COVER_LEAF_LIMIT) break;
      if (node.children.length || /^H[1-6]$/.test(node.tagName) || control(node) || listed.has(node) || node.closest(OVERLAY)) continue;
      let around = false;
      for (let up = node.parentElement; up && up !== el && !around; up = up.parentElement) around = control(up) || listed.has(up);
      if (around) continue;
      const text = clean(node.innerText);
      if (!text || text.length > COVER_LEAF_TEXT) continue;
      if (typeof node.checkVisibility === 'function' && !node.checkVisibility({visibilityProperty: true, opacityProperty: true})) continue;
      const box = node.getBoundingClientRect();
      if (box.width < 1 || box.height < 1) continue;
      leaves.push(node);
      marked.add(node);
    }
    return {el, leaves};
  }

  window.__webagentProbe = {aim, watch, changes, clickables, clickableName, modal, cover, chosen: el => chosen.get(el) || el};
})();
