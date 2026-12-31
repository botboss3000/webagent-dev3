// What an input would hit (B4 describe, 0.17.0), for the server's check before pay, send, delete and
// account-access inputs. Runs beside probe.js in the extension's own script world (Chrome: the
// overlay world of the element's own frame; Firefox: the content-script world), out of page
// scripts' reach. Never reports what a field holds, and reports addresses only as origin and path:
// the full addresses, with query and fragment, go only into the digests (sha256 of the server's
// nonce and the canonical JSON of the bound fields, docs/browser-extension-actions.md).
// The described element is kept by nonce (a WeakRef in this world, nothing written into the
// page), so the input's own check and the input guard (guard.js inputGuard) know it again.
(() => {
  if (window.__webagentDescribe) return;
  const LIMITS = {name: 120, text: 200, nearby: 300};
  // Invisible and direction marks a label may hide behind (name_raw_differs).
  const INVISIBLE = /[\u00AD\u034F\u061C\u115F\u1160\u17B4\u17B5\u180B-\u180F\u200B-\u200F\u202A-\u202E\u2060-\u206F\u3164\uFE00-\uFE0F\uFEFF\uFFA0]/gu;
  // Text: NFC, whitespace collapsed and trimmed, cut to `limit` characters (never inside one).
  const norm = (value, limit) => [...String(value ?? '').normalize('NFC').replace(/\s+/g, ' ').trim()].slice(0, limit).join('');
  // Keys sorted, no spaces; undefined left out (the server never sees this, only its digest).
  const canon = value => {
    if (Array.isArray(value)) return `[${value.map(canon).join(',')}]`;
    if (value && typeof value === 'object') {
      return `{${Object.keys(value).sort().filter(key => value[key] !== undefined)
        .map(key => `${JSON.stringify(key)}:${canon(value[key])}`).join(',')}}`;
    }
    return JSON.stringify(value ?? null);
  };

  // SHA-256 of a string's UTF-8 bytes, as hex. Synchronous, so Firefox's check and its input run in
  // one task (crypto.subtle only answers later).
  const K = new Uint32Array([0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb,
    0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f,
    0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2]);
  function sha256(text) {
    const bytes = new TextEncoder().encode(String(text));
    const length = ((bytes.length + 9 + 63) >> 6) << 6;
    const data = new Uint8Array(length);
    data.set(bytes);
    data[bytes.length] = 0x80;
    const view = new DataView(data.buffer);
    view.setUint32(length - 8, Math.floor(bytes.length / 0x20000000));
    view.setUint32(length - 4, (bytes.length * 8) >>> 0);
    const h = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
    const w = new Uint32Array(64);
    const rotr = (x, n) => (x >>> n) | (x << (32 - n));
    for (let at = 0; at < length; at += 64) {
      for (let i = 0; i < 16; i += 1) w[i] = view.getUint32(at + i * 4);
      for (let i = 16; i < 64; i += 1) {
        const s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
        const s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
      }
      let [a, b, c, d, e, f, g, hh] = h;
      for (let i = 0; i < 64; i += 1) {
        const t1 = (hh + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i]) >>> 0;
        const t2 = ((rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
        hh = g; g = f; f = e; e = (d + t1) >>> 0; d = c; c = b; b = a; a = (t1 + t2) >>> 0;
      }
      [a, b, c, d, e, f, g, hh].forEach((value, i) => { h[i] = (h[i] + value) >>> 0; });
    }
    return [...h].map(word => word.toString(16).padStart(8, '0')).join('');
  }

  // The writing systems present (Unicode script names, sorted); letters of any other script count
  // as "Unknown". Digits, punctuation and symbols (Common, Inherited) are not a script here.
  const SCRIPTS = ['Arabic', 'Armenian', 'Bengali', 'Cyrillic', 'Devanagari', 'Ethiopic', 'Georgian', 'Greek', 'Gujarati',
    'Gurmukhi', 'Han', 'Hangul', 'Hebrew', 'Hiragana', 'Kannada', 'Katakana', 'Khmer', 'Lao', 'Latin', 'Malayalam', 'Myanmar',
    'Sinhala', 'Tamil', 'Telugu', 'Thai', 'Tibetan'].map(name => [name, new RegExp(`\\p{Script=${name}}`, 'u')]);
  function scriptsOf(text) {
    const found = new Set();
    for (const char of String(text)) {
      if (!/\p{L}/u.test(char)) continue;
      const hit = SCRIPTS.find(([, test]) => test.test(char));
      found.add(hit ? hit[0] : 'Unknown');
    }
    return [...found].sort();
  }

  const TEXT_TYPES = new Set(['', 'text', 'search', 'email', 'tel', 'url', 'password', 'number', 'date', 'datetime-local',
    'month', 'week', 'time']);
  const fieldLike = el => el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && TEXT_TYPES.has(el.type));
  const editable = el => !!el && !el.disabled && !el.readOnly && (el.isContentEditable || fieldLike(el));

  function role(el) {
    const own = (el.getAttribute('role') || '').trim().split(/\s+/)[0];
    if (own) return own.toLowerCase();
    const type = el.type;
    switch (el.tagName) {
      case 'A': case 'AREA': return el.hasAttribute('href') ? 'link' : '';
      case 'BUTTON': case 'SUMMARY': return 'button';
      case 'SELECT': return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
      case 'TEXTAREA': return 'textbox';
      case 'INPUT':
        if (['button', 'submit', 'reset', 'image'].includes(type)) return 'button';
        if (type === 'checkbox' || type === 'radio') return type;
        if (type === 'range') return 'slider';
        if (type === 'number') return 'spinbutton';
        if (type === 'search') return 'searchbox';
        return type === 'hidden' ? '' : 'textbox';
      default: return '';
    }
  }

  // What a person may have written: fields, editable areas and text boxes. Their content is never
  // part of a description, its digests or the text around another control.
  const written = el => el.nodeType === 1 && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT|SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/.test(el.tagName)
    || (el.getAttribute('role') || '').trim().split(/\s+/)[0].toLowerCase() === 'textbox');
  // The shown text inside `root`, without anything written (above) or hidden. As innerText does,
  // inline pieces stay joined ("De<b>lete</b>" is "Delete") and a space comes only between boxes and at
  // a line break.
  function shownText(root) {
    if (!root || written(root)) return '';
    let out = '';
    const view = root.ownerDocument.defaultView;
    const walk = node => {
      for (const child of node.childNodes) {
        if (child.nodeType === 3) { out += child.nodeValue; continue; }
        if (child.nodeType !== 1 || written(child)) continue;
        if (child.tagName === 'BR') { out += ' '; continue; }
        if (child.checkVisibility && !child.checkVisibility({visibilityProperty: true})) continue;
        const display = view?.getComputedStyle(child).display || 'inline';
        const box = !/^inline/.test(display) && display !== 'contents';
        if (box) out += ' ';
        walk(child);
        if (box) out += ' ';
      }
    };
    walk(root);
    return out;
  }

  // Visible text of the element, never a field's value (a button's label is its value).
  function textOf(el) {
    if (el.tagName === 'INPUT') return ['button', 'submit', 'reset'].includes(el.type) ? el.value : '';
    return shownText(el);
  }

  // The element an input at `el` really activates (0.17.0 review): the control filling a wrapper
  // (probe.js aim), else the nearest control around it, and a label's own control. A span inside a
  // submit button is described, guarded and checked as that button.
  const ACTIVATES = 'button,a[href],area[href],summary,label,select,textarea,input:not([type=hidden]),[contenteditable]:not([contenteditable=false]),'
    + '[role=button],[role=link],[role=menuitem],[role=menuitemcheckbox],[role=menuitemradio],[role=checkbox],[role=radio],[role=switch],[role=tab],[role=option],[role=textbox],[role=searchbox],[role=combobox]';
  function activator(el) {
    // Only what the aim really chose (core.js aims before describing a ref): a card holding a link is
    // the card when its click lands on the card.
    const inner = window.__webagentProbe?.chosen?.(el) || el;
    const hit = inner.closest?.(ACTIVATES) || inner;
    return hit.tagName === 'LABEL' && hit.control ? hit.control : hit;
  }

  // The accessible name, as browsers mostly work it out: labelledby, aria-label, labels, a
  // button's value, alt, the text inside, then title or placeholder.
  function rawName(el) {
    const doc = el.ownerDocument;
    const by = el.getAttribute('aria-labelledby');
    if (by) {
      const named = by.split(/\s+/).map(id => shownText(doc.getElementById(id))).join(' ');
      if (named.trim()) return named;
    }
    const aria = el.getAttribute('aria-label');
    if (aria && aria.trim()) return aria;
    if (el.labels?.length && el.tagName !== 'BUTTON') return [...el.labels].map(shownText).join(' ');
    if (el.tagName === 'INPUT' && el.type === 'submit') return el.value || 'Submit';
    if (el.tagName === 'INPUT' && el.type === 'image') return el.alt || el.value || '';
    if (el.tagName === 'IMG') return el.alt || '';
    const text = textOf(el);
    if (text.trim()) return text;
    const inner = el.querySelector?.('img[alt]:not([alt=""]), [aria-label]');
    if (inner) return inner.getAttribute('alt') || inner.getAttribute('aria-label') || '';
    return el.getAttribute('title') || el.getAttribute('placeholder') || '';
  }

  const addressOf = href => { try { const u = new URL(href); return {host: u.host, path: u.pathname}; } catch { return null; } };
  const originPath = href => { try { const u = new URL(href); return u.origin + u.pathname; } catch { return ''; } };

  // Read through the form element's own getters, so a field named "action", "method" or
  // "elements" cannot stand in for them.
  const formGet = (form, key) => Object.getOwnPropertyDescriptor(HTMLFormElement.prototype, key).get.call(form);
  function formOf(el) {
    const form = el.form || el.closest?.('form');
    if (!form) return null;
    const action = (el.hasAttribute?.('formaction') && el.formAction) || formGet(form, 'action');
    const method = String((el.hasAttribute?.('formmethod') && el.formMethod) || formGet(form, 'method')).toLowerCase();
    const elements = [...formGet(form, 'elements')];
    const types = new Set();
    for (const field of elements) {
      if (typeof field.type === 'string' && field.type) types.add(field.type);
      for (const token of String(field.getAttribute?.('autocomplete') || '').toLowerCase().split(/\s+/)) if (token) types.add('autocomplete:' + token);
    }
    const texts = elements.filter(field => field.tagName === 'INPUT' && TEXT_TYPES.has(field.type) && field.type !== 'password');
    return {action, method, field_types: [...types].sort(), texts, form};
  }

  // Whether Enter in `field` submits its form, and with which button: one rule for describe, the input
  // guard and page.js (0.17.1), measured against Chrome. With a default button (the first submit control)
  // Enter submits from text-like, date and time fields, checkboxes, radios and ranges, unless that button
  // is disabled (also through a fieldset). Without one, only from a text-like field that is the form's
  // only field of the kinds that block it (password counts).
  const ENTER_WITH_BUTTON = new Set(['', 'text', 'search', 'email', 'tel', 'url', 'password', 'number', 'date', 'datetime-local',
    'month', 'week', 'time', 'checkbox', 'radio', 'range']);
  const ENTER_ALONE = new Set(['', 'text', 'search', 'email', 'tel', 'url', 'password', 'number']);
  const BLOCKING = new Set(['', 'text', 'search', 'email', 'tel', 'url', 'password', 'number', 'date', 'datetime-local', 'month', 'week', 'time']);
  const submitControl = c => (c.tagName === 'BUTTON' && (c.type || 'submit') === 'submit')
    || (c.tagName === 'INPUT' && (c.type === 'submit' || c.type === 'image'));
  function enterSubmit(field) {
    const form = field?.tagName === 'INPUT' ? field.form : null;
    if (!form) return {submits: false, button: null};
    // The form's controls in page order, read from the page: `elements` leaves image buttons out,
    // and an image button can be the default button. Controls outside the form with form= count too.
    // Read through the field and the prototypes: a form field named getRootNode, or an image named
    // querySelectorAll on the document, would shadow them.
    const root = Node.prototype.getRootNode.call(field);
    // By node type, not instanceof: a same-origin frame's document has its own window's Document (Firefox's
    // page.js reaches into such frames from the top document).
    const isDocument = Object.getOwnPropertyDescriptor(Node.prototype, 'nodeType').get.call(root) === 9;
    const find = (isDocument ? Document.prototype : DocumentFragment.prototype).querySelectorAll;
    const elements = [...find.call(root, 'button,input')].filter(c => c.form === form);
    const button = elements.find(submitControl) || null;
    if (button) return {submits: ENTER_WITH_BUTTON.has(field.type) && !button.matches(':disabled'), button};
    const blocking = elements.filter(c => c.tagName === 'INPUT' && BLOCKING.has(c.type)).length;
    return {submits: ENTER_ALONE.has(field.type) && blocking === 1, button: null};
  }

  // Whether pressing or clicking it submits its form: a submit button, or a field whose Enter does
  // (the form has a submit button, or this is its only text field).
  function submits(el, form) {
    if (!form) return false;
    if (el.tagName === 'BUTTON') return (el.type || 'submit') === 'submit';
    if (el.tagName === 'INPUT' && (el.type === 'submit' || el.type === 'image')) return true;
    // A text field: what its Enter does (enterSubmit). A checkbox's click stays free; its Enter is
    // `enter_submits`.
    if (el.tagName === 'INPUT' && TEXT_TYPES.has(el.type)) return enterSubmit(el).submits;
    return false;
  }

  // Text around the target: the nearest dialog, form part, list item, row or section that holds
  // more than the target's own text (a form with only its button goes on to the section with the
  // price), else a few levels up. Field values are never in it (innerText leaves them out).
  const AROUND = 'dialog,[role=dialog],[role=alertdialog],fieldset,form,li,tr,article,section,[role=group],[role=region]';
  const shown = node => norm(shownText(node), Infinity);
  function nearby(el) {
    const body = el.ownerDocument.body, own = shown(el);
    for (let box = el.parentElement; box && box !== body; box = box.parentElement) {
      if (box.matches(AROUND) && shown(box) !== own) return shown(box);
    }
    let box = el;
    for (let i = 0; i < 3 && box.parentElement && box.parentElement !== body; i += 1) box = box.parentElement;
    return shown(box);
  }

  // Whether the element sits inside a closed shadow root, where the input guard cannot follow
  // which element an event is for.
  function inClosedRoot(el) {
    for (let node = el; node;) {
      const root = node.getRootNode?.();
      if (!root || root === node || !root.host) return false;
      if (root.mode === 'closed') return true;
      node = root.host;
    }
    return false;
  }

  const marks = window.__webagentMarks ??= new Map();
  const mark = (nonce, el) => {
    marks.delete(nonce);
    marks.set(nonce, new WeakRef(el));
    while (marks.size > 20) marks.delete(marks.keys().next().value);
  };

  // `extra`: {tab, top: the tab's full address, covered, cross_origin_frame}. Returns
  // {description, digest, digest_nearby}; the description has no full address.
  function describe(target, nonce, extra = {}) {
    const el = activator(target);
    const doc = el.ownerDocument, frameUrl = doc.URL;
    let top = extra.top;
    if (top == null) { try { top = doc.defaultView.top.location.href; } catch { top = ''; } }
    const raw = rawName(el);
    const name = norm(raw, LIMITS.name), text = norm(textOf(el), LIMITS.text), around = norm(nearby(el), LIMITS.nearby);
    const folded = s => String(s).normalize('NFKC').replace(INVISIBLE, '').replace(/\s+/g, ' ').trim();
    const form = formOf(el);
    const link = el.closest?.('a[href],area[href]');
    const tag = el.tagName.toLowerCase(), elRole = role(el), type = typeof el.type === 'string' ? el.type : '';
    const sends = submits(el, form);
    // A field whose Enter submits is judged as a click on the form's default button: that button's own
    // address and method count, and its label is `submit_name` ("" when the form has none).
    const entering = enterSubmit(el);
    const enter = entering.submits ? entering.button : null;
    if (enter?.hasAttribute('formaction')) form.action = enter.formAction;
    if (enter?.hasAttribute('formmethod')) form.method = String(enter.formMethod).toLowerCase();
    const submitName = enter ? norm(rawName(enter), LIMITS.name) : '';
    const search = el.type === 'search' || elRole === 'searchbox'
      || (!!form && form.method === 'get' && form.texts.length === 1 && form.texts[0] === el);
    // Firefox (`same_task`) checks and sends in one task; Chrome needs the input guard in this frame.
    const armable = (extra.same_task === true || !!window.__webagentArm) && !extra.cross_origin_frame && !inClosedRoot(el);
    mark(nonce, el);
    const description = {
      armable, covered: !!extra.covered, cross_origin_frame: !!extra.cross_origin_frame,
      frame_origin: (() => { try { return new URL(frameUrl).origin; } catch { return ''; } })(),
      url: originPath(top || frameUrl), editable: editable(el), search_field: search, select: tag === 'select',
      tag, role: elRole, type, name, text, name_raw_differs: folded(raw) !== norm(raw, Infinity),
      icon_only: !norm(textOf(el), 1) && !!el.querySelector?.('svg,img,i,[class*="icon" i]'),
      script: scriptsOf(name + ' ' + text), submits: sends, enter_submits: entering.submits, submit_name: submitName,
      form: form ? {action_host: addressOf(form.action)?.host ?? '', action_path: addressOf(form.action)?.path ?? '',
        method: form.method, field_types: form.field_types} : null,
      link: link ? addressOf(link.href) : null,
      nearby: around,
    };
    const bound = {tab: extra.tab ?? null, top: top || '', frame: frameUrl, link: link?.href ?? null, action: form?.action ?? null,
      method: form?.method ?? null, field_types: form?.field_types ?? null, submits: sends, enter_submits: entering.submits, submit_name: submitName, tag, role: elRole, type, name, text};
    // Where a submit goes, checked again at every submit (input guard).
    const address = sha256(nonce + canon({action: bound.action, method: bound.method, field_types: bound.field_types}));
    return {description, digest: sha256(nonce + canon(bound)), digest_nearby: sha256(nonce + canon({...bound, nearby: around})), address, element: el};
  }

  // The input's own check: the same element as described (not a copy a framework put in its place)
  // and the same digest.
  // `plain` is the digest without the nearby text, which the input guard checks again at a press.
  function recheck(target, nonce, extra, withNearby) {
    const known = marks.get(nonce);
    const fresh = describe(target, nonce, extra);
    const same = known?.deref() === fresh.element;
    // describe() marked the element; the described one stays the mark when they differ.
    if (!same && known) marks.set(nonce, known);
    return {same, digest: withNearby ? fresh.digest_nearby : fresh.digest, plain: fresh.digest, address: fresh.address};
  }
  // Without the element itself, which cannot leave this world by value.
  const describeOut = (target, nonce, extra) => { const {element, address, ...out} = describe(target, nonce, extra); return out; };

  window.__webagentDescribe = {describe: describeOut, recheck, activator, enterSubmit, shownText, sha256, canon, norm, scriptsOf,
    marked: nonce => marks.get(nonce)?.deref() || null};
})();
