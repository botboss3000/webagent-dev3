// The content-script driver's page side (Firefox, desktop and Android, which have no debugger
// API). Injected only into the agent's own tabs, into the extension's isolated script world:
// page scripts cannot see `__webagentPage`, its element refs or the overlay. The agent's input
// arrives as untrusted DOM events, so the overlay never mistakes it for the user's take-over.
(() => {
  if (window.__webagentPage) return;
  // The overlay (overlay.js, injected next) reports the user's take-over through this.
  window.__webagentUser = payload => { chrome.runtime.sendMessage({type: 'overlay-user', payload}).catch(() => {}); };

  const INTERACTIVE = new Set(['button', 'link', 'textbox', 'searchbox', 'combobox', 'checkbox', 'radio',
    'menuitem', 'menuitemcheckbox', 'menuitemradio', 'tab', 'option', 'switch', 'slider', 'spinbutton',
    'listbox', 'treeitem']);
  const MODAL_NOTE = '(The rest of the page is hidden behind this dialog: it cannot be used until the dialog closes.)';
  const COVER_NOTE = '[cover] Something is drawn over the middle of the page and is not marked as a dialog (an ad, a sign-up or consent box); it is listed first and the page behind it follows. Short texts in it marked "may be clickable" may close or answer it.';
  const COVER_REST = '[page] The page behind it:';
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK', 'WEBAGENT-OVERLAY']);
  const INPUT_ROLES = {button: 'button', submit: 'button', reset: 'button', image: 'button', checkbox: 'checkbox',
    radio: 'radio', range: 'slider', number: 'spinbutton', search: 'searchbox'};
  const FRAMES = /^(IFRAME|FRAME|OBJECT|EMBED)$/;
  const clean = text => String(text || '').replace(/\s+/g, ' ').trim();

  // Refs: numbers per element, kept while the document lives. Each document starts at its own
  // random base, so a ref from a page the tab has left does not hit a control on the new one.
  const refs = new Map(), ids = new WeakMap();
  let next = (1 + Math.floor(Math.random() * 9000)) * 1000;
  const refOf = element => {
    if (!ids.has(element)) { ids.set(element, next); refs.set(next, new WeakRef(element)); next += 1; }
    return ids.get(element);
  };
  const element = ref => {
    const found = refs.get(ref)?.deref();
    if (!found?.isConnected) throw new Error(`ref ${ref} is no longer on the page; read again`);
    return found;
  };

  function role(el) {
    const explicit = clean(el.getAttribute('role')).split(' ')[0];
    if (explicit) return explicit;
    const tag = el.tagName;
    if (tag === 'A' || tag === 'AREA') return el.hasAttribute('href') ? 'link' : '';
    if (tag === 'BUTTON' || tag === 'SUMMARY') return 'button';
    if (tag === 'INPUT') {
      const type = (el.type || 'text').toLowerCase();
      return type === 'hidden' ? '' : INPUT_ROLES[type] || 'textbox';
    }
    if (tag === 'TEXTAREA') return 'textbox';
    if (tag === 'SELECT') return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
    if (tag === 'OPTION') return 'option';
    if (/^H[1-6]$/.test(tag)) return 'heading';
    if (tag === 'IMG') return 'image';
    if (el.isContentEditable && !el.parentElement?.isContentEditable) return 'textbox';
    return '';
  }

  function name(el, kind) {
    const doc = el.ownerDocument;
    const labelledBy = clean(el.getAttribute('aria-labelledby')).split(' ').filter(Boolean)
      .map(id => clean(window.__webagentSecret.text(doc.getElementById(id)))).filter(Boolean).join(' ');
    if (labelledBy) return labelledBy;
    const aria = clean(el.getAttribute('aria-label'));
    if (aria) return aria;
    if (el.labels?.length) {
      const label = clean([...el.labels].map(l => window.__webagentSecret.text(l)).join(' '));
      if (label) return label;
    }
    if (el.tagName === 'IMG' || (el.tagName === 'INPUT' && el.type === 'image')) return clean(el.alt || el.title);
    if (el.tagName === 'INPUT' && ['button', 'submit', 'reset'].includes(el.type)) {
      return clean(el.value) || (el.type === 'submit' ? 'Submit' : el.type === 'reset' ? 'Reset' : '');
    }
    if (['textbox', 'searchbox', 'combobox', 'spinbutton', 'slider', 'listbox'].includes(kind)) {
      return clean(el.placeholder || el.title || el.getAttribute('aria-placeholder'));
    }
    return clean(window.__webagentSecret.text(el)).slice(0, 200) || clean(el.title);
  }

  function value(el, kind) {
    if (el.tagName === 'SELECT') return clean([...el.selectedOptions].map(o => o.textContent).join(', '));
    if (!['textbox', 'searchbox', 'spinbutton', 'slider', 'combobox'].includes(kind)) return null;
    if (el.isContentEditable) return null;
    const text = el.value;
    if (text == null) return null;
    return String(text);
  }

  function state(el) {
    const out = [];
    const aria = name => el.getAttribute('aria-' + name);
    if (el.checked === true || aria('checked') === 'true') out.push('checked');
    if (el.selected === true || aria('selected') === 'true') out.push('selected');
    if (aria('expanded') === 'true' || (el.tagName === 'SUMMARY' && el.parentElement?.open)) out.push('expanded');
    if (el.disabled === true || aria('disabled') === 'true') out.push('disabled');
    if (el.ownerDocument.activeElement === el) out.push('focused');
    return out;
  }

  // Left out of reads: what is hidden from assistive technology or not rendered at all. An
  // element with `display: contents` has no box of its own but shows its children.
  function hidden(el) {
    if (el.getAttribute('aria-hidden') === 'true' || el.inert) return true;
    const display = el.ownerDocument.defaultView.getComputedStyle(el).display;
    if (display === 'contents') return false;
    return display === 'none' || (typeof el.checkVisibility === 'function' && !el.checkVisibility());
  }

  // The page as text lines, like the accessibility tree Chrome's driver reads: controls as
  // `[ref] role "name"`, headings as `# name`, and the rest of the visible text. Frames from the
  // same origin are read too; others show only their host.
  function read() {
    const lines = [], names = [];
    // Shared with Chrome's read (probe.js): unmarked clickable elements, and the open modal.
    const clickable = new Set(window.__webagentProbe.clickables());
    const shut = window.__webagentProbe.modal();
    const over = shut ? null : window.__webagentProbe.cover();
    const leaves = new Set(over?.leaves || []);
    let skip = null;
    const walk = (node, depth) => {
      if (depth > 200) return;
      if (node.nodeType === Node.TEXT_NODE) {
        const text = clean(node.data);
        if (text) lines.push(text);
        return;
      }
      if (node.nodeType !== Node.ELEMENT_NODE || SKIP.has(node.tagName) || hidden(node) || node === skip) return;
      if (window.__webagentSecret.of(node)) {
        // Whatever role its page gave it: nothing it holds follows, neither as text nor as options.
        const its = role(node), kind = INTERACTIVE.has(its) ? its : 'textbox', label = name(node, 'textbox');
        const ref = refOf(node), states = state(node);
        const dots = node.tagName === 'INPUT' || node.tagName === 'TEXTAREA' ? '•'.repeat(node.value.length) : '•••';
        names.push([ref, `${kind} "${label}"`]);
        lines.push(`[${ref}] ${kind} "${label}"` + (dots ? ` value="${dots}"` : '') + (states.length ? ` (${states.join(', ')})` : ''));
        return;
      }
      if (leaves.has(node)) {
        const ref = refOf(node), label = window.__webagentProbe.clickableName(node);
        names.push([ref, `may be clickable "${label}"`]);
        lines.push(`[${ref}] may be clickable "${label}"`);
        return;
      }
      if (clickable.has(node)) {
        const ref = refOf(node), label = window.__webagentProbe.clickableName(node);
        names.push([ref, `clickable "${label}"`]);
        lines.push(`[${ref}] clickable "${label}"`);
        // Clickables inside it are listed by themselves.
        if (![...clickable].some(other => other !== node && node.contains(other))) return;
        for (const child of node.childNodes) if (child.nodeType === Node.ELEMENT_NODE) walk(child, depth + 1);
        return;
      }
      const kind = role(node);
      if (kind === 'presentation' || kind === 'none') { /* its children still count */ } else if (INTERACTIVE.has(kind)) {
        const label = name(node, kind);
        const ref = refOf(node);
        const shown = value(node, kind), states = state(node);
        names.push([ref, `${kind} "${label}"`]);
        lines.push(`[${ref}] ${kind} "${label}"` + (shown ? ` value="${shown}"` : '')
          + (states.length ? ` (${states.join(', ')})` : ''));
        // A list of options lists its items as well.
        if (kind !== 'listbox') return;
        for (const child of node.childNodes) walk(child, depth + 1);
        return;
      } else if (kind === 'heading') {
        const label = name(node, kind);
        if (label) {
          // Its text is the name; only the controls inside it (an accordion's button) are kept.
          lines.push('# ' + label);
          const at = lines.length;
          for (const child of node.childNodes) walk(child, depth + 1);
          lines.splice(at, Infinity, ...lines.slice(at).filter(line => /^\[\d+\] /.test(line)));
          return;
        }
      } else if (kind === 'image' || kind === 'img') {
        const label = name(node, 'image');
        if (label) lines.push(`[image] ${label}`);
        return;
      }
      if (FRAMES.test(node.tagName)) {
        let inner = null;
        try { inner = node.contentDocument; } catch { /* another origin */ }
        if (inner?.body) walk(inner.body, depth + 1);
        else if (node.src || node.data) {
          try { lines.push(`[frame] ${new URL(node.src || node.data, location.href).host}`); } catch { /* no address */ }
        }
        return;
      }
      const assigned = node.tagName === 'SLOT' ? node.assignedNodes({flatten: true}) : [];
      const children = node.shadowRoot ? node.shadowRoot.childNodes : assigned.length ? assigned : node.childNodes;
      for (const child of children) walk(child, depth + 1);
    };
    if (shut) {
      walk(shut.el, 0);
      for (const extra of shut.extras) walk(extra, 0);
      lines.push(MODAL_NOTE);
    } else if (over) {
      lines.push(COVER_NOTE);
      walk(over.el, 0);
      lines.push(COVER_REST);
      skip = over.el;
      walk(document.body, 0);
    } else if (document.body) {
      walk(document.body, 0);
    }
    return {lines, names};
  }

  // A point where the control itself is topmost (probe.js), or what covers it.
  function point(ref) {
    const el = element(ref);
    // Instant, so aim() measures where the control ends up, also on pages that scroll smoothly.
    el.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
    return window.__webagentProbe.aim(el);
  }

  // The address of the document the control belongs to: the click goes to the control itself,
  // never to whatever frame is drawn over it.
  const frameAt = ref => element(ref).ownerDocument.URL;

  function mouse(el, type, x, y) {
    const Kind = type.startsWith('pointer') ? PointerEvent : MouseEvent;
    el.dispatchEvent(new Kind(type, {bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y,
      button: 0, buttons: type.endsWith('down') ? 1 : 0, view: el.ownerDocument.defaultView,
      ...(Kind === PointerEvent ? {pointerId: 1, pointerType: 'mouse', isPrimary: true} : {})}));
  }

  // ---- Describe and bound input (B4, 0.17.0) ----
  // Firefox's input is page events this script sends itself, so its check runs in the same task as
  // the input (describe.js recheck, then the events, with no wait between): the page has no turn to
  // swap the element in between. Each input method takes the binding as its last argument.
  const CHANGED = 'changed: the target is not the element described, or the page around it changed; nothing more was sent. Describe it again';
  const PRESSED = 'changed: the press reached the control and the page changed under it, so the rest was not let through; read the page to see what it opened';
  const NOT_ARMED = 'not_armed: the input cannot be guarded here (a frame of another process, a closed part of the page, or a page without the extension\'s script); nothing was sent. Ask the person to do it themselves';
  const within = (node, el) => { for (let n = node; n; n = n.parentNode || n.host) if (n === el) return true; return false; };
  function targetOf(target) {
    if (target.ref != null) return element(target.ref);
    if (target.focused) {
      const el = focused();
      return el && FRAMES.test(el.tagName) ? {cross: true} : el || document.body;
    }
    const hit = document.elementFromPoint(target.x, target.y);
    if (!hit || hit.closest('webagent-overlay')) return {none: true};
    return FRAMES.test(hit.tagName) ? {cross: true} : hit;
  }
  function describe(target, nonce, extra) {
    const el = targetOf(target);
    if (el.cross || el.none) {
      return {description: {armable: false, covered: !!(extra.covered || el.none), cross_origin_frame: !!el.cross}, digest: null, digest_nearby: null};
    }
    return window.__webagentDescribe.describe(el, nonce, {...extra, same_task: true});
  }
  // Throws unless the element the input goes to is (inside) the one described, unchanged. The full
  // digest is checked before the input's first event; later events of it (typed chunks) need the same
  // element, and a submitting Enter also the same plain digest, as the text around may change with
  // the typing (a character counter).
  const begun = new Map();
  function checkBound(bound, into, submitting = false) {
    if (!bound) return;
    // Any other error in the check (a page that broke what it reads) is a refusal too, never a pass.
    try { checkBoundOnce(bound, into, submitting); } catch (error) {
      throw new Error([NOT_ARMED, CHANGED].includes(error?.message) ? error.message : CHANGED);
    }
  }
  function checkBoundOnce(bound, into, submitting) {
    const el = targetOf(bound.target);
    if (el.cross || el.none) throw new Error(NOT_ARMED);
    const {expect} = bound, D = window.__webagentDescribe;
    const started = begun.get(expect.nonce);
    const fresh = D.recheck(el, expect.nonce, {...bound.extra, same_task: true}, !started && expect.with_nearby === true);
    const target = D.marked(expect.nonce);
    if (!fresh.same || (into && !within(into, target))) throw new Error(CHANGED);
    if (started ? submitting && fresh.plain !== started : fresh.digest !== expect.digest) throw new Error(CHANGED);
    if (!started) begun.set(expect.nonce, fresh.plain);
    while (begun.size > 20) begun.delete(begun.keys().next().value);
  }

  // Right before the activating step (click(), a submit, a key's effect), after events already went
  // out: the same element, the same plain digest. A refusal now says the press arrived (0.17.1).
  function activating(bound, into = null) {
    if (!bound) return;
    try { checkBound(bound, into, true); } catch { throw new Error(PRESSED); }
  }

  // After the aim (point() aims again): the element the events go to is the marked one, inside it, its
  // label or (a label) its control.
  function usedBound(bound, el) {
    if (!bound) return;
    const mark = window.__webagentDescribe.marked(bound.expect.nonce);
    if (!mark || !(within(el, mark) || el.control === mark || [...(mark.labels || [])].includes(el))) throw new Error(CHANGED);
  }

  function click(ref, bound) {
    checkBound(bound);
    const {x, y, covered, inner, hidden} = point(ref);
    // The control itself, or the single control that fills it (probe.js aim).
    const el = window.__webagentProbe.chosen(element(ref));
    // core.js refuses these before clicking; the page may have moved since.
    if (covered || inner || hidden) throw new Error('The control is covered or has moved; read the page again');
    usedBound(bound, el);
    for (const type of ['pointerover', 'mouseover', 'pointerdown', 'mousedown']) mouse(el, type, x, y);
    if (typeof el.focus === 'function') el.focus({preventScroll: true});
    for (const type of ['pointerup', 'mouseup']) mouse(el, type, x, y);
    activating(bound);
    // click() keeps the browser's own activation: links follow, checkboxes toggle, forms submit.
    el.click();
  }

  // A tap on the control as page events (0.13.0): touch pointer events, touch events where this
  // Firefox can make them, then, as a browser does after a tap the page did not cancel, the mouse
  // events and click() for the browser's own activation. A page that cancels touchstart or
  // touchend has handled the tap itself: nothing more is sent, so its action does not run twice.
  function touch(ref, bound) {
    checkBound(bound);
    const {x, y, covered, inner, hidden} = point(ref);
    const el = window.__webagentProbe.chosen(element(ref));
    if (covered || inner || hidden) throw new Error('The control is covered or has moved; read the page again');
    usedBound(bound, el);
    const view = el.ownerDocument.defaultView;
    const pointer = type => el.dispatchEvent(new PointerEvent(type, {bubbles: true, cancelable: true, composed: true,
      clientX: x, clientY: y, button: 0, buttons: type === 'pointerdown' ? 1 : 0, view, pointerId: 2,
      pointerType: 'touch', isPrimary: true}));
    let touches = null;
    try {
      touches = [new view.Touch({identifier: 2, target: el, clientX: x, clientY: y})];
    } catch { /* this Firefox makes no touch events (desktop default) */ }
    // True when the page cancelled it.
    const touchEvent = (type, list) => !!touches && !el.dispatchEvent(new view.TouchEvent(type, {bubbles: true,
      cancelable: true, composed: true, touches: list, targetTouches: list, changedTouches: touches, view}));
    pointer('pointerover'); pointer('pointerdown');
    let handled = touchEvent('touchstart', touches);
    if (typeof el.focus === 'function') el.focus({preventScroll: true});
    pointer('pointerup');
    handled = touchEvent('touchend', []) || handled;
    if (handled) return {handled: true};
    for (const type of ['mouseover', 'mousedown', 'mouseup']) mouse(el, type, x, y);
    activating(bound);
    el.click();
    return {handled: false};
  }

  // The pointer moved onto the control, as page events: Firefox gives extensions no real mouse,
  // so CSS :hover does not apply, while menus that open on mouse events do.
  function hover(ref) {
    const {x, y, covered, inner, hidden} = point(ref);
    const el = window.__webagentProbe.chosen(element(ref));
    if (covered || inner || hidden) throw new Error('The control is covered or has moved; read the page again');
    for (const type of ['pointerover', 'pointerenter', 'mouseover', 'mouseenter', 'pointermove', 'mousemove']) {
      const Kind = type.startsWith('pointer') ? PointerEvent : MouseEvent;
      el.dispatchEvent(new Kind(type, {bubbles: !type.endsWith('enter'), cancelable: !type.endsWith('enter'), composed: true,
        clientX: x, clientY: y, view: el.ownerDocument.defaultView,
        ...(Kind === PointerEvent ? {pointerId: 1, pointerType: 'mouse', isPrimary: true} : {})}));
    }
  }

  // A wheel turn at the control (or the middle of the window) as a page event, which never
  // scrolls by itself: unless the page cancels it, the element a wheel there would move is
  // scrolled too. Says which happened.
  function wheel(ref, dx, dy) {
    let x = innerWidth / 2, y = innerHeight / 2, el;
    if (ref != null) {
      const at = point(ref);
      if (at.covered || at.inner || at.hidden) throw new Error('The control is covered or has moved; read the page again');
      ({x, y} = at); el = window.__webagentProbe.chosen(element(ref));
    } else el = document.elementFromPoint(x, y) || document.documentElement;
    const passed = el.dispatchEvent(new WheelEvent('wheel', {bubbles: true, cancelable: true, composed: true,
      clientX: x, clientY: y, deltaX: dx, deltaY: dy, deltaMode: 0, view: el.ownerDocument.defaultView}));
    if (!passed) return {cancelled: true};
    let target = el;
    const moves = node => {
      const style = getComputedStyle(node);
      return (dy && /(auto|scroll)/.test(style.overflowY) && node.scrollHeight > node.clientHeight)
        || (dx && /(auto|scroll)/.test(style.overflowX) && node.scrollWidth > node.clientWidth);
    };
    // The control's own document: inside a same-origin frame that is the frame, not the tab.
    const doc = el.ownerDocument, own = doc.defaultView;
    while (target && target !== doc.documentElement && target !== doc.body && !moves(target)) target = target.parentElement;
    if (target && target !== doc.documentElement && target !== doc.body) target.scrollBy(dx, dy);
    else own.scrollBy(dx, dy);
    return {cancelled: false};
  }

  // The focused control, inside same-origin frames too.
  function focused() {
    let el = document.activeElement;
    while (el && FRAMES.test(el.tagName)) {
      let inner = null;
      try { inner = el.contentDocument; } catch { break; }
      if (!inner?.activeElement) break;
      el = inner.activeElement;
    }
    return el;
  }

  function focus(ref) {
    const el = element(ref);
    if (typeof el.focus === 'function') el.focus({preventScroll: true});
  }

  const choosing = new WeakMap();
  function prepareType(ref, clear) {
    const el = element(ref);
    choosing.delete(el);
    focus(ref);
    if (clear && typeof el.select === 'function') el.select();
    else if (clear && el.isContentEditable) {
      const doc = el.ownerDocument, range = doc.createRange();
      range.selectNodeContents(el);
      const selection = doc.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    }
    return window.__webagentSecret.of(el);
  }

  // Typed text: the editing command where the control takes it (the page sees the same
  // beforeinput/input events as from typing), otherwise the value plus an input event.
  function insertText(text, bound) {
    const el = focused();
    if (!el) throw new Error('No control has focus; type with a ref');
    checkBound(bound, el);
    if (el.tagName === 'SELECT') {
      // Typed text picks the first option it starts, counting every chunk since prepareType.
      const typed = (choosing.get(el) || '') + text;
      choosing.set(el, typed);
      const option = [...el.options].find(o => clean(o.textContent).toLowerCase().startsWith(clean(typed).toLowerCase()));
      if (!option) throw new Error(`No option of this drop-down starts with "${typed}"`);
      if (!option.selected) {
        el.value = option.value;
        el.dispatchEvent(new Event('input', {bubbles: true}));
        el.dispatchEvent(new Event('change', {bubbles: true}));
      }
      return;
    }
    if (el.ownerDocument.execCommand('insertText', false, text)) return;
    if (!('value' in el)) throw new Error('This control does not take typed text');
    const start = el.selectionStart ?? el.value.length, end = el.selectionEnd ?? el.value.length;
    el.value = el.value.slice(0, start) + text + el.value.slice(end);
    el.setSelectionRange?.(start + text.length, start + text.length);
    el.dispatchEvent(new InputEvent('input', {bubbles: true, inputType: 'insertText', data: text}));
  }

  const editable = el => el && (el.isContentEditable || el.tagName === 'TEXTAREA'
    || (el.tagName === 'INPUT' && !['button', 'submit', 'reset', 'checkbox', 'radio', 'image', 'range'].includes(el.type)));

  function tabbable(doc) {
    return [...doc.querySelectorAll('a[href],button,input,select,textarea,[tabindex],[contenteditable=""],[contenteditable=true],summary')]
      .filter(el => !el.disabled && el.tabIndex >= 0 && !hidden(el));
  }

  // A key: the page gets keydown/keyup, and when it does not cancel the keydown, the key's usual
  // effect follows (submit, newline, delete, focus move, activation or scrolling).
  function key(name, bound) {
    const el = focused() || document.body;
    checkBound(bound, el, name === 'Enter');
    const keyName = name === 'Space' ? ' ' : name;
    const init = {key: keyName, code: name, bubbles: true, cancelable: true, composed: true};
    let go = el.dispatchEvent(new KeyboardEvent('keydown', init));
    // Bound: a keydown the page moved the focus away in activates nothing; otherwise checked again
    // before its effect.
    if (go && bound && focused() !== el) go = false;
    if (go) activating(bound, el);
    if (go) {
      const doc = el.ownerDocument, typing = editable(el);
      if (name === 'Enter') {
        // A button-like input is clicked, in a form or not, as Chrome does.
        if (el.tagName === 'INPUT' && ['submit', 'image', 'reset', 'button'].includes(el.type)) el.click();
        else if (el.tagName === 'INPUT' && el.form) {
          // The same rule as describe (enterSubmit): with the default button, so its formaction counts,
          // and nothing where Chrome's Enter submits nothing.
          const {submits, button} = window.__webagentDescribe.enterSubmit(el);
          // As Chrome: a click on the default button (its click handlers run, a cancelled click submits
          // nothing, the form goes out once with it as submitter); without one, the form itself. Called through
          // the prototypes, as a field named "requestSubmit" or "click" would shadow the methods.
          if (submits && button) HTMLElement.prototype.click.call(button);
          else if (submits) HTMLFormElement.prototype.requestSubmit.call(el.form);
        }
        else if (typing) doc.execCommand(el.isContentEditable ? 'insertParagraph' : 'insertText', false, '\n');
        else if (typeof el.click === 'function' && el !== doc.body) el.click();
      } else if (name === 'Space') {
        if (typing) doc.execCommand('insertText', false, ' ');
        else if (el !== doc.body && typeof el.click === 'function') el.click();
        else window.scrollBy(0, innerHeight * 0.8);
      } else if (name === 'Backspace') {
        if (typing) doc.execCommand('delete');
      } else if (name === 'Tab') {
        const list = tabbable(doc), at = list.indexOf(el);
        list[(at + 1) % list.length]?.focus();
      } else if (!typing) {
        const page = innerHeight * 0.8;
        const scroll = {ArrowDown: [0, 40], ArrowUp: [0, -40], ArrowRight: [40, 0], ArrowLeft: [-40, 0],
          PageDown: [0, page], PageUp: [0, -page]}[name];
        if (scroll) window.scrollBy(...scroll);
        if (name === 'Home') window.scrollTo(scrollX, 0);
        if (name === 'End') window.scrollTo(scrollX, document.documentElement.scrollHeight);
      }
    }
    el.dispatchEvent(new KeyboardEvent('keyup', init));
  }

  function scroll(dy) {
    // The element under the middle of the window scrolls, as a wheel there would.
    let target = document.elementFromPoint(innerWidth / 2, innerHeight / 2);
    while (target && target !== document.documentElement) {
      const style = getComputedStyle(target);
      if (/(auto|scroll)/.test(style.overflowY) && target.scrollHeight > target.clientHeight) break;
      target = target.parentElement;
    }
    if (target && target !== document.documentElement && target !== document.body) target.scrollBy(0, dy);
    else window.scrollBy(0, dy);
  }

  // Dialogs dialogs.js answered in the page's own world, until the next result takes them. A page
  // can send this event itself, but only its own text arrives: the same as page text.
  let dialogs = [], popups = 0;
  document.addEventListener('webagent-dialog', event => {
    try {
      const {type, message} = JSON.parse(event.detail);
      if (['alert', 'confirm', 'prompt'].includes(type)) dialogs = [...dialogs, {type, message, url: location.href}].slice(-5);
      if (type === 'popup') popups = Math.min(popups + 1, 5);
    } catch { /* not ours */ }
  });

  let personHas = false, rootWatch = null;
  function markPerson() {
    rootWatch?.disconnect(); rootWatch = null;
    document.documentElement.toggleAttribute('data-webagent-user', personHas);
  }
  // How far the page has loaded, for the drivers' settle: readiness, the document (its time
  // origin), and a sign that changes while it still builds (elements and visible text).
  const loadState = () => ({ready: document.readyState, doc: performance.timeOrigin,
    text: (document.body?.innerText || '').trim().length,
    shape: document.getElementsByTagName('*').length + ':' + (document.body?.innerText || '').length});

  window.__webagentPage = {
    loadState,
    readyState: () => document.readyState,
    watch: () => window.__webagentProbe.watch(),
    changes: () => window.__webagentProbe.changes(),
    scrollY: () => scrollY,
    overlay: (method, args) => {
      // Marks the take-over for dialogs.js, which leaves the person's dialogs alone.
      if (method === 'user') {
        // A page that has only started loading has no root element yet: the latest value is set
        // on it the moment it appears, before any script of the page runs.
        personHas = args[0] === true;
        if (document.documentElement) markPerson();
        else if (!rootWatch) {
          rootWatch = new MutationObserver(() => { if (document.documentElement) markPerson(); });
          rootWatch.observe(document, {childList: true});
        }
      }
      return window.__webagentOverlay?.[method]?.(...args);
    },
    takeDialogs: () => { const taken = dialogs; dialogs = []; return taken; },
    takePopups: () => { const taken = popups; popups = 0; return taken; },
    read, point, frameAt, click, touch, hover, wheel, focus, prepareType, insertText, key, scroll, describe,
    // browser_test's read-only tools (testing.js), beside this script.
    test: (name, args) => window.__webagentTest[name](...args),
    recheck: bound => { begun.delete(bound.expect.nonce); checkBound(bound); begun.delete(bound.expect.nonce); return true; },
  };
})();
