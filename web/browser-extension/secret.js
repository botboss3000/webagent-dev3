// Which fields hold a secret: a password, a one-time code, a PIN or a card (0.20.0). Their text is
// dots in what the agent reads and in the overlay's caption, and grey in a picture. The same rule as
// the browser inside the app (web/pages/agent/browser/agent-rules.js isSecret), which this plain
// script cannot import; secret.test.mjs keeps the two equal. Runs in the extension's own script
// world beside overlay.js, and in Chrome's driver for what that world cannot see (closed roots).
(() => {
  // In Firefox an extension's `globalThis` is not its `window`, where the other scripts look.
  const G = typeof window === 'object' ? window : globalThis;
  if (G.__webagentSecret) return;
  const ONCE = '(^|[^a-z0-9])one.?time|(one|1).?time.?(code|pass|pin)|(^|[^a-z])t?otp([^a-z]|$)|(verification|security|authentication|log.?in|sms|2fa|pass|otp).?code';
  const PIN_OR_CARD = String.raw`(^|[^a-z])pin([^a-z]|$)|(^|[^p])pin.?code|\bcc-(name|num|no|exp|csc|cv|type)|card.?(number|no\b)|(^|[^a-z])(cvc|cvv|csc)\d?([^a-z]|$)`;
  const JOINED = /[a-z](?=[A-Z])|[A-Z](?=[A-Z](?!code)[a-z])/g;
  const SECRET = new RegExp(`${ONCE}|${PIN_OR_CARD}|digit.?code|sms.?tan([^a-z]|$)|(m|user).?pin([^a-z]|$)|card.?num|c[oó]digo.de.(verificaci|seguridad|acceso)|code.de.(v[eé]rification|s[eé]curit)|best[aä]tigungs.?code|passwo?r?d|(^|[^a-z])(pwd|digit.?\\d|[2mt]fa([^a-z]|$)|(auth|two.?factor).?code|cc.?num|cvn)`, 'i');
  const FILLER = new Set('a access activation an and app at authenticator been backup below box by call confirm confirmation device digit digits email enter entry field for from full generated get got have here in input insert is it just last mail message mobile my new numeric of on optional our pairing phone please put received recovery required reset secret send sent sign sms temporary texted text that the this to txt type unique unlock us use validation value verify via was we were which with you your'.split(' '));
  const ORDINARY = /(^|[^a-z])(discount|promo|promotion|promotional|coupon|voucher|offer|gift|referral|referrer|invite|invitation|zip|post|postal|area|region|country|state|city|dial|dialing|dialling|calling|phone|mobile|language|currency|product|item|article|order|stock|style|colou?r|hex|bar|qr|source|tax|vat|customs|hs|airport|station|flight|booking|tracking|bank|branch|sort|swift|bic|class|course|room|group|department|cost|project|job|error|status|company|vendor|supplier|customer|partner|affiliate|member|membership|student|employee|fare|icd|procedure|diagnosis|reason|location|store|warehouse|unit|asset|tariff|rate|plan|program|programme|module|subject|section)[^a-z]*code/i;
  const onlyCode = name => {
    const words = (name.replace(JOINED, '$& ').toLowerCase().match(/[a-z]+/g) || []).filter(word => !FILLER.has(word));
    return words.length === 1 && /^(code|token)$/.test(words[0]);
  };
  // A field for one sign, and whether `count` of those on a page are the boxes of a code: a
  // crossword or a sudoku has more.
  const oneSign = ({type = '', maxlength, pattern = ''}) => /^(|text|tel|number|password)$/i.test(type)
    && (Number(maxlength) === 1 || /^\^?(\\d|\[0-9\])(\{1\})?\$?$/.test(pattern));
  const isRow = count => count >= 4 && count <= 16;
  function isSecret({type, autocomplete, hint, names = [], boxed = false}) {
    const said = hint.replace(JOINED, '$& ');
    return type === 'password' || boxed || /one-time-code|(^|\s)cc-|password/i.test(autocomplete) || SECRET.test(hint) || SECRET.test(said)
      || (/^(|text|tel|number)$/.test(type) && names.some(onlyCode) && ![autocomplete, ...names].some(name => ORDINARY.test(name.replace(JOINED, '$& '))));
  }

  // One element as the page or the DevTools tree gives it: `tag` in capitals, `attribute(name)` ('' when
  // missing), `labels` its labels' texts, `editor` for an editable element that is no field. Anything
  // else counts by its autocomplete only.
  const BUTTONS = /^(hidden|submit|button|reset|image|checkbox|radio|range|color|file)$/;
  const signOf = (tag, attribute) => tag === 'INPUT' && oneSign({type: attribute('type').toLowerCase(), maxlength: attribute('maxlength'), pattern: attribute('pattern')});
  function holds({tag, attribute, labels, editor, boxed}) {
    const type = tag === 'INPUT' ? attribute('type').toLowerCase() : '', autocomplete = attribute('autocomplete');
    if (BUTTONS.test(type)) return false;
    const named = tag === 'INPUT' || tag === 'TEXTAREA' || editor;
    const names = named ? [attribute('name'), attribute('id'), attribute('placeholder'), attribute('aria-label'), attribute('title'), ...labels()].filter(Boolean) : [];
    return isSecret({type, autocomplete, hint: names.join(' '), names: tag === 'INPUT' ? names : [], boxed: boxed()});
  }

  // ---- Elements of a live page ----
  // A field stays secret once it was seen to be one, and a password field its page turns into plain
  // letters ("show password") too, whenever that happens.
  const kept = new WeakSet();
  const attributeOf = el => name => Element.prototype.getAttribute.call(el, name) || '';
  const shadowOf = el => { try { return el.openOrClosedShadowRoot ?? el.shadowRoot; } catch { return el.shadowRoot; } };
  const shownNow = el => typeof el.checkVisibility !== 'function' || el.checkVisibility({visibilityProperty: true});
  // The boxes of each form, and of the page outside forms (null): [all, those shown].
  const inside = doc => {
    const counts = new Map();
    const look = (root, form, depth) => {
      for (const el of root.querySelectorAll('*')) {
        const shadow = shadowOf(el), sign = signOf(el.tagName, attributeOf(el));
        if (!sign && !shadow) continue;
        const its = el.closest('form') || form;
        if (sign) {
          const [all, shown] = counts.get(its) || [0, 0];
          counts.set(its, [all + 1, shown + (shownNow(el) ? 1 : 0)]);
        }
        if (shadow && depth < 20) look(shadow, its, depth + 1);
      }
    };
    look(doc, null, 0);
    return counts;
  };
  const formOf = el => {
    for (let at = el; at; at = at.getRootNode().host) { const form = at.closest('form'); if (form) return form; }
    return null;
  };
  // Counted once for all boxes of a page looked at in one go.
  let counted = {doc: null, at: 0, counts: null};
  const inRow = el => {
    const doc = el.ownerDocument;
    if (counted.doc !== doc || performance.now() - counted.at > 50) counted = {doc, counts: inside(doc), at: performance.now()};
    return (counted.counts.get(formOf(el)) || []).some(isRow);
  };
  function now(el) {
    const attribute = attributeOf(el), tag = el.tagName;
    const labels = () => [...[...(el.labels || [])].map(label => label.textContent),
      ...attribute('aria-labelledby').split(/\s+/).filter(Boolean).map(id => el.getRootNode().getElementById?.(id)?.textContent || '')].map(text => text.slice(0, 200));
    const editor = el.isContentEditable === true || /^(textbox|searchbox|combobox|spinbutton)$/.test(attribute('role').toLowerCase());
    return holds({tag, attribute, labels, editor, boxed: () => signOf(tag, attribute) && inRow(el)});
  }
  function of(el) {
    if (el?.nodeType !== 1) return false;
    if (!kept.has(el) && now(el)) kept.add(el);
    return kept.has(el);
  }
  const MAYBE = 'input,textarea,select,[contenteditable],[role]';
  // The fields of this page, its frames and open shadow roots that hold a secret or once did, for
  // Chrome's driver; it finds those in closed roots itself (inTree).
  function remembered() {
    const out = [];
    const look = (root, depth) => {
      for (const el of root.querySelectorAll('*')) {
        if (kept.has(el) || (el.matches(MAYBE) && of(el))) { out.push(el); continue; }
        if (depth >= 20) continue;
        let inner = null;
        try { inner = /^(IFRAME|FRAME)$/.test(el.tagName) ? el.contentDocument : null; } catch { /* another website's */ }
        if (inner) look(inner, depth + 1);
        if (el.shadowRoot) look(el.shadowRoot, depth + 1);
      }
    };
    look(document, 0);
    return out.slice(0, 500);
  }
  // An element's text without what is written in a secret field inside it.
  function text(el) {
    if (!el || of(el)) return '';
    if (!el.querySelector('textarea,[contenteditable],[role]')) return el.textContent;
    return [...el.childNodes].map(node => node.nodeType === 3 ? node.data : node.nodeType === 1 ? text(node) : '').join('');
  }
  if (G.document && typeof MutationObserver === 'function') {
    new MutationObserver(changes => {
      for (const {target, oldValue} of changes) if (oldValue?.toLowerCase() === 'password') kept.add(target);
    }).observe(document, {subtree: true, attributes: true, attributeFilter: ['type'], attributeOldValue: true});
  }

  // ---- Chrome's DevTools tree (DOM.getDocument with pierce) ----
  // The nodes holding a secret, in every frame of this process and every shadow root, closed ones too,
  // with the browser's own parts of such a field (a month's digits). `known(node)`: one that held a
  // secret before. Tells each element it `seen`, and for each whose name could take in what a secret
  // field holds (around one, or labelled by it) a name without: `named(node, name)`.
  function inTree(root, {seen = () => {}, known = () => false, named = () => {}} = {}) {
    const found = new Set(), around = new Set();
    const attributesOf = node => {
      const list = node.attributes || [], all = {};
      for (let at = 0; at < list.length; at += 2) all[list[at].toLowerCase()] = list[at + 1];
      return name => all[name] || '';
    };
    const textOf = node => node.nodeType === 3 ? node.nodeValue || '' : (node.children || []).map(textOf).join('');
    const parts = (node, fn) => { for (const child of [...(node.children || []), ...(node.shadowRoots || [])]) { fn(child); parts(child, fn); } };
    // What a name may say: no field's content, no script.
    const nameOf = node => {
      if (node.nodeType === 3) return node.nodeValue || '';
      if (found.has(node) || /^(TEXTAREA|SCRIPT|STYLE|SELECT)$/.test(node.nodeName)) return '';
      const attribute = attributesOf(node);
      if (attribute('aria-hidden') === 'true' || (node.attributes || []).some((name, at) => at % 2 === 0 && name === 'hidden')) return '';
      return attribute('aria-label') || (node.nodeName === 'IMG' ? ` ${attribute('alt')} ` : (node.children || []).map(nameOf).join(''));
    };
    const ofDocument = doc => {
      const fields = [], signs = new Map();
      // `scope`: what ids and `for` reach, a document or one shadow root.
      // `slots`: where each shadow host shows its own children, which count as inside those elements too.
      const slots = new Map();
      const walk = (node, scope, {host = null, label = null, editable = false, form = null, above = null}) => {
        if (node.nodeType === 1) {
          seen(node);
          const attribute = attributesOf(node), id = attribute('id');
          if (id && !scope.ids.has(id)) scope.ids.set(id, node);
          if (node.nodeName === 'LABEL') {
            label = node;
            const its = attribute('for');
            if (its) scope.labels.set(its, [...(scope.labels.get(its) || []), node]);
          }
          const own = (node.attributes || []).some((name, at) => at % 2 === 0 && name.toLowerCase() === 'contenteditable') && attribute('contenteditable').toLowerCase() !== 'false';
          editable = editable || own;
          const sign = signOf(node.nodeName, attribute);
          if (node.nodeName === 'FORM') form = node;
          if (sign) signs.set(form, (signs.get(form) || 0) + 1);
          above = {node, above};
          if (node.nodeName === 'SLOT' && host) slots.set(host, [...(slots.get(host) || []), above]);
          fields.push({node, attribute, scope, label, sign, form, above, editor: editable || /^(textbox|searchbox|combobox|spinbutton)$/.test(attribute('role').toLowerCase())});
        }
        for (const child of node.children || []) walk(child, scope, {host, label, editable, form, above});
        for (const shadow of node.shadowRoots || []) {
          if (shadow.shadowRootType === 'user-agent') parts({children: [shadow]}, part => { if (part.nodeType === 1) seen(part); });
          else walk(shadow, {ids: new Map(), labels: new Map()}, {host: node, form, above});
        }
        if (node.contentDocument) ofDocument(node.contentDocument);
      };
      walk(doc, {ids: new Map(), labels: new Map()}, {});
      const surround = at => {
        for (; at && !around.has(at.node); at = at.above) {
          around.add(at.node);
          for (const slot of slots.get(at.above?.node) || []) surround(slot);
        }
      };
      const labelsOf = ({attribute, scope, label}) => [...(label ? [label] : []), ...(scope.labels.get(attribute('id')) || []),
          ...attribute('aria-labelledby').split(/\s+/).map(id => scope.ids.get(id))
          .filter(Boolean)];
      for (const field of fields) {
        const {node, attribute, sign, form, editor} = field;
        const labels = () => labelsOf(field).map(its => textOf(its).slice(0, 200));
        if (!known(node) && !holds({tag: node.nodeName.toUpperCase(), attribute, labels, editor, boxed: () => sign && isRow(signs.get(form))})) continue;
        found.add(node);
        parts(node, part => { if (part.nodeType === 1) found.add(part); });
        surround(field.above);
      }
      for (const field of fields) {
        const {node, attribute} = field, labels = labelsOf(field);
        const owns = attribute('aria-owns').split(/\s+/).map(id => field.scope.ids.get(id));
        if (!around.has(node) && ![...labels, ...owns].some(its => around.has(its))) continue;
        const by = attribute('aria-labelledby') ? labels.slice(-attribute('aria-labelledby').split(/\s+/).length) : [];
        named(node, [by.map(nameOf).join(' '), attribute('aria-label'), labels.map(nameOf).join(' '), nameOf(node), attribute('title'), attribute('placeholder')]
          .map(name => name.replace(/\s+/g, ' ').trim().slice(0, 200)).find(Boolean) || '');
      }
    };
    if (root) ofDocument(root);
    return found;
  }
  G.__webagentSecret = {isSecret, oneSign, isRow, of, remembered, text, inTree};
})();
