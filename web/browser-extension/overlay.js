// Injected into each agent tab by the page driver (never into the user's other tabs), in its
// own script world: page scripts cannot see `__webagentOverlay` or the `__webagentUser` signal.
// Shows the agent's pointer, click ripples and typing, and hands control to the user as
// soon as they click or type themselves. Its host is aria-hidden so page reads skip it,
// and it ignores pointer events except on its own buttons.
(() => {
  if (window.__webagentOverlay) return;
  // Made in a document without the page's custom elements: in Firefox a page that defines this name could
  // otherwise open the closed layer with attachInternals, read it and rewrite it.
  const host = document.implementation.createHTMLDocument('').createElement('webagent-overlay');
  host.setAttribute('aria-hidden', 'true');
  // !important: page CSS (`* {opacity: 0 !important}`) cannot hide or move it, the picture's cover
  // included (masked() checks its computed style too).
  host.style.cssText = 'all:initial !important;position:fixed !important;inset:0 !important;z-index:2147483647 !important;'
    + 'pointer-events:none !important;display:block !important;opacity:1 !important;visibility:visible !important;';
  const root = host.attachShadow({mode: 'closed'});
  root.innerHTML = `<style>
    :host{--accent:#7c5cff;--on-accent:#fff;--bar:#1f1d2b;--ink:#fff}
    .cursor{position:fixed;left:0;top:0;width:22px;height:22px;transition:transform .35s cubic-bezier(.3,.7,.4,1);transform:translate(-40px,-40px);filter:drop-shadow(0 1px 2px rgba(0,0,0,.5))}
    .ripple{position:fixed;width:28px;height:28px;margin:-14px 0 0 -14px;border-radius:50%;border:3px solid var(--accent);animation:r .5s ease-out forwards}
    @keyframes r{from{transform:scale(.3);opacity:1}to{transform:scale(1.6);opacity:0}}
    .outline{position:fixed;border:2px solid var(--accent);border-radius:4px;transition:all .2s;pointer-events:none;display:none}
    .bar{position:fixed;left:50%;bottom:16px;transform:translateX(-50%);max-width:min(92vw,560px);display:flex;gap:10px;align-items:center;
      padding:8px 12px;border-radius:12px;background:var(--bar);color:var(--ink);font:13px/1.35 system-ui,sans-serif;box-shadow:0 4px 16px rgba(0,0,0,.35);pointer-events:none}
    .bar button{pointer-events:auto}
    .bar.top{top:16px;bottom:auto}
    .dot{width:22px;height:22px;border-radius:50%;background:var(--accent);color:var(--on-accent);flex:none;display:grid;place-items:center;font-weight:600;font-size:12px}
    .bar.user .dot{box-shadow:0 0 0 2px var(--bar),0 0 0 4px #3fb950}
    .text{flex:1 1 auto;min-width:3em;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
    /* Shrinks before anything else: Take over always stays whole on the screen. */
    .setting{flex:0 1 auto;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px;padding:2px 6px;border-radius:6px;border:1px solid var(--accent)}
    button{font:inherit;border:1px solid var(--accent);background:transparent;color:inherit;border-radius:8px;padding:4px 10px;cursor:pointer;flex:none;
      -webkit-tap-highlight-color:transparent}
    button:hover{background:var(--accent);color:var(--on-accent)}
    button:active{transform:scale(.97)}
    button:focus-visible{outline:2px solid var(--ink);outline-offset:2px}
    @media (max-width:480px),(pointer:coarse){.bar{bottom:8px;gap:8px;padding:6px 8px}.bar.top{top:8px;bottom:auto}button{min-height:44px;padding:0 12px}}
    [hidden]{display:none!important}
    .mask{position:fixed;background:#8a8a8a;pointer-events:auto}
    .shot{visibility:hidden!important}
    .signin{position:fixed;inset:16px auto auto 50%;margin:0;border:0;transform:translateX(-50%);width:min(92vw,420px);box-sizing:border-box;padding:12px 14px;border-radius:12px;
      background:#1f1d2b;color:#fff;font:13px/1.4 system-ui,sans-serif;box-shadow:0 4px 16px rgba(0,0,0,.35);pointer-events:auto}
    .signin.waits{display:none}
    .signin b{display:block;font-size:14px;overflow-wrap:anywhere}
    .signin p{margin:4px 0 10px}
    .signin div{display:flex;gap:8px;justify-content:flex-end;flex-wrap:wrap}
    /* Fixed colours: a page can change the agent's (--ink and the others) and so hide what the card says. */
    .signin button{color:#fff;border-color:#7c5cff}
    .signin .save,.signin button:hover{background:#6a4be8;color:#fff}
  </style>
  <svg class="cursor" viewBox="0 0 24 24"><path d="M3 2l7 19 2.5-7.5L20 11z" style="fill:var(--accent)" stroke="#fff" stroke-width="1.5"/></svg>
  <div class="outline"></div>
  <div class="masks"></div>
  <div class="bar"><span class="dot">W</span><span class="text">WebAgent is ready</span><span class="setting" hidden></span><button type="button" class="take" title="Stop the agent and use this page yourself">Take over</button><button type="button" class="back" hidden>Hand back to agent</button></div>
  <div class="signin" popover="manual" hidden><b></b><p></p><div><button type="button" class="no">Not now</button><button type="button" class="save">Save</button></div></div>`;
  const cursor = root.querySelector('.cursor'), outline = root.querySelector('.outline');
  const bar = root.querySelector('.bar'), text = root.querySelector('.text'), handBack = root.querySelector('.back');
  const take = root.querySelector('.take');
  // The agent's own input arrives as trusted events too; it announces each one first.
  // Each announcement is a window [from, until] (0.14.0): the person's input from before a later
  // announcement stays the person's, as guard.js agentWindow judges a frame's report.
  let touched = false; // The person typed in a field of this page since they took over.
  let windows = [], userControl = false, agentName = 'WebAgent';
  const notify = message => { try { window.__webagentUser?.(message); } catch {} };
  const setUser = on => {
    userControl = on;
    if (!on) touched = false;
    bar.classList.toggle('user', on);
    handBack.hidden = !on;
    take.hidden = on;
    if (!on) { watchSignIn(false); showCard(null); }
    text.textContent = on ? `You have control. ${agentName} waits.` : `${agentName} is working here`;
  };
  // Judged by when the input happened, not when the page got round to it (0.14.0, as guard.js's
  // frame watch): a busy page handles the agent's announced input after the window.
  const takeOver = event => {
    const at = Date.now() - (performance.now() - event.timeStamp);
    if (!event.isTrusted || userControl || windows.some(([from, until]) => at >= from - 5 && at <= until)) return;
    if (event.composedPath().includes(host)) return;
    setUser(true);
    notify('took-over');
  };
  for (const type of ['pointerdown', 'keydown', 'wheel']) window.addEventListener(type, takeOver, true);
  // The button gives up focus at once: a focused control inside the aria-hidden overlay would
  // put the overlay into page reads.
  handBack.addEventListener('click', event => {
    handBack.blur();
    if (event.isTrusted) { setUser(false); notify('resume'); }
  });
  // Take over (0.14.0): works whatever the page holds, a frame that fills it included, where the
  // person's own clicks may not be noticed. Only the person's own click counts.
  take.addEventListener('click', event => {
    take.blur();
    if (event.isTrusted && !userControl) { setUser(true); notify('took-over'); }
  });
  // ---- The person's own sign-in (sign-ins.js, docs/browser-sign-ins.md) ----
  // Only while they have control, on a page the background names, and only their own input counts. What
  // the page shows of a sign-in goes to the extension's background, never to the page.
  const card = root.querySelector('.signin');
  let looking = null, typing = null, standing = null, fresh = false;
  const tell = message => notify('sign-in:' + JSON.stringify(message));
  // Their own typing in this page, or what their browser filled in: not what a page brings along.
  const theirs = () => { try { return touched || !!document.querySelector('input:autofill'); } catch { return touched; } };
  const lookNow = kind => {
    try {
      const status = performance.getEntriesByType('navigation')[0]?.responseStatus;
      tell({kind, look: window.__webagentSignInLook(), mine: theirs(), fresh, status});
      fresh = false;
    } catch { /* the page is in no state to be read */ }
  };
  const flush = () => { if (typing) { clearTimeout(typing); typing = null; lookNow('typed'); } };
  const byPerson = event => {
    const at = Date.now() - (performance.now() - event.timeStamp);
    return event.isTrusted && userControl && !windows.some(([from, until]) => at >= from - 5 && at <= until);
  };
  // On Android a key often has no name. A closed shadow root shows only the element it is in.
  const WRITES = new Set(['Backspace', 'Delete', 'Dead', 'Process', 'Unidentified']);
  const isField = el => !!el?.matches?.('input, textarea') || !!el?.localName?.includes('-');
  const noticed = event => {
    if (!byPerson(event) || event.composedPath().includes(host)) return;
    if (event.type === 'paste' || (event.type === 'keydown' && (event.key.length === 1 || WRITES.has(event.key)))) touched ||= isField(event.composedPath()[0]);
    if (!looking) return;
    // Read before the page can send it away.
    if (event.type === 'pointerdown') { if (typing) flush(); else lookNow('press'); }
    else if (event.key === 'Enter') { clearTimeout(typing); typing = null; lookNow('typed'); }
    else typing ||= setTimeout(() => { typing = null; if (looking) lookNow('typed'); }, 300);
  };
  for (const type of ['pointerdown', 'keydown', 'paste']) window.addEventListener(type, noticed, true);
  function watchSignIn(on) {
    if (Boolean(looking) === (on === true)) return;
    clearInterval(looking); clearTimeout(typing);
    typing = null;
    fresh = on === true;
    looking = on === true ? setInterval(() => lookNow('look'), 500) : null;
  }
  // Whether the person sees the card as it is. Chrome says so itself (`isVisible`: nothing over it, even what
  // lets a press through). Firefox does not, so there Save only opens the extension's own window, which asks again.
  const SEES = 'isVisible' in (window.IntersectionObserverEntry?.prototype || {});
  let inSight = false, raised = 0;
  const sight = SEES && new IntersectionObserver(list => { inSight = list.at(-1).isVisible; if (!inSight && standing) standing.clear = performance.now(); },
    {threshold: 1, trackVisibility: true, delay: 100});
  const place = () => { const r = card.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join(); };
  const uncovered = () => inSight && document.documentElement.lastElementChild === host && drawnPlain() && !document.activeViewTransition
    && [host, document.documentElement].every(el => { const its = getComputedStyle(el); return ['scale', 'rotate', 'translate'].every(name => !its[name] || its[name] === 'none'); });
  // The topmost layer, above a toast or a dialog the website shows there, whose invisible backdrop also counts as cover.
  const raise = () => {
    if (performance.now() - raised < 1000 && card.matches(':popover-open')) return;
    raised = performance.now();
    try { card.hidePopover(); } catch { /* not shown yet */ }
    try { card.showPopover(); } catch { /* the page is going */ }
  };
  const guard = () => {
    if (!standing) return;
    if (document.documentElement.lastElementChild !== host) document.documentElement.append(host);
    // An open dialog of the website makes everything outside it deaf: the card waits until it is closed.
    const dialog = !!document.querySelector(':modal');
    if (dialog !== card.classList.contains('waits')) { card.classList.toggle('waits', dialog); raised = 0; }
    if (dialog) { standing.clear = performance.now(); return; }
    // Moving the layer above closed the card, in every browser; only Chrome also tells when something covers it.
    if (!card.matches(':popover-open') || (SEES && !inSight)) raise();
    const at = place();
    // Moved under the pointer counts as new.
    if (!uncovered() || at !== standing.place) Object.assign(standing, {clear: performance.now(), place: at});
  };
  const inPlainSight = () => uncovered() && place() === standing.place && performance.now() - standing.clear >= 600;
  function showCard(its) {
    clearInterval(standing?.timer);
    standing = its && {id: its.id, clear: performance.now(), timer: setInterval(guard, 150)};
    card.hidden = !its;
    if (sight) { sight.disconnect(); inSight = false; if (its) sight.observe(card); }
    if (!its) { if (card.matches(':popover-open')) card.hidePopover(); return; }
    raised = 0;
    raise();
    guard();
    card.querySelector('b').textContent = its.update ? `Update the saved sign-in for ${its.site}?` : `Save this sign-in for ${its.site}?`;
    card.querySelector('p').textContent = `The user name ${String(its.user).slice(0, 80)} and its password go to your account, so that ${agentName} can go on there when this browser is closed. You can remove them under Signed-in sites.`;
  }
  // Only the person's own press counts, on a card that stood in plain sight for a moment: not one that was on
  // its way when the card came, or that a page drew for under a cover.
  const answer = kind => event => {
    event.currentTarget.blur();
    if (!standing || !byPerson(event)) return;
    if (kind === 'save' && SEES && !inPlainSight()) {
      card.querySelector('p').textContent = 'Nothing was saved: this card only just appeared, or something on the page lies over it. Close what covers it and press Save again.';
      return;
    }
    const {id} = standing;
    showCard(null);
    tell({kind, id});
  };
  card.querySelector('.save').addEventListener('click', answer('save'));
  card.querySelector('.no').addEventListener('click', answer('refuse'));
  // ---- Screenshot cover (mask, masked, unmask below) ----
  const layer = root.querySelector('.masks');
  // While the picture is taken the agent's own bar, pointer and outline are hidden.
  const hideOwn = on => root.querySelectorAll('.cursor,.outline,.bar,.ripple,.signin').forEach(el => el.classList.toggle('shot', on));
  let masked = null, maskTimer = null;
  const related = (a, b) => a === b || a.endsWith('.' + b);
  // `allowed`: {sites, blocked} where sites are the entries this agent may use and was agreed to.
  const mayShow = (where, allowed) => {
    if (!/^https?:$/.test(where.protocol)) return where.href === 'about:blank' || where.href === 'about:srcdoc' ? 'inherit' : false;
    const name = where.hostname.toLowerCase().replace(/\.$/, ''), last = name.split('.').at(-1);
    // `=host` entries are the agent's blocked sites (guard.js BLOCKED_MARK): the host and its subdomains only.
    if (allowed.blocked.some(app => app && (app.startsWith('=') ? related(name, app.slice(1))
      : related(name, app) || related(app, name)))) return false;
    if (name.includes(':') || /^(\d|0x)/.test(last)) return false;
    return allowed.sites.some(site => site === '*' || related(name, site));
  };
  const TOP_LAYER = ':modal, :popover-open, :fullscreen';
  // The next box up as it is drawn: the slot it is shown in first (closed ones too where the
  // browser lets the extension see them), then its parent, then the shadow root's host.
  const up = at => {
    let slot = null;
    try { slot = at.openOrClosedAssignedSlot ?? at.assignedSlot; } catch { slot = at.assignedSlot; }
    return slot || at.parentElement || at.getRootNode()?.host || null;
  };
  const inTopLayer = el => {
    for (let at = el; at; at = up(at)) {
      try { if (at.matches(TOP_LAYER)) return true; } catch { /* an old engine */ }
    }
    return false;
  };
  // Shadow roots, closed ones too where the browser lets the extension see them (Firefox's
  // content scripts: openOrClosedShadowRoot; Chrome checks closed roots in driver-cdp.js).
  const shadowOf = el => { try { return el.openOrClosedShadowRoot ?? el.shadowRoot; } catch { return el.shadowRoot; } };
  // Whether a frame's inside is drawn at its layout size and place: no scale, turn, skew, 3D or
  // zoom on it or anything above it, in its own document (a plain translation is fine). Otherwise
  // inner positions cannot be mapped onto the window, and the whole frame is covered.
  const plain = el => {
    const rect = el.getBoundingClientRect();
    if (Math.abs(rect.width - el.offsetWidth) > 0.5 || Math.abs(rect.height - el.offsetHeight) > 0.5) return false;
    for (let at = el; at; at = up(at)) {
      const style = getComputedStyle(at);
      if (style.transform !== 'none' && !/^matrix\(1, 0, 0, 1, [-\d.e]+, [-\d.e]+\)$/.test(style.transform)) return false;
      if ((style.scale && style.scale !== 'none') || (style.rotate && style.rotate !== 'none')) return false;
      if (style.zoom && style.zoom !== '1' && style.zoom !== 'normal') return false;
    }
    return true;
  };
  function secrets(allowed) {
    const boxes = [];
    let refused = null;
    const add = (rect, x, y) => {
      if (rect.width <= 0 || rect.height <= 0) return;
      boxes.push({x: x + rect.left - 2, y: y + rect.top - 2, width: rect.width + 4, height: rect.height + 4});
    };
    const scan = (rootNode, x, y, top, depth) => {
      if (depth > 20) { refused = 'the page nests frames too deep to check'; return; }
      // Walked by its own document: Firefox's script walks nothing of a frame's document otherwise.
      const walker = (rootNode.ownerDocument || rootNode).createTreeWalker(rootNode, 1);
      for (let el = walker.currentNode; el; el = walker.nextNode()) {
        if (el === host) continue;
        const shadow = el.nodeType === 1 ? shadowOf(el) : null;
        if (shadow) scan(shadow, x, y, top, depth + 1);
        const frame = /^(IFRAME|FRAME|OBJECT|EMBED)$/.test(el.tagName);
        // Passwords, one-time codes, PINs and cards: their text is never captured (secret.js).
        const secret = !frame && window.__webagentSecret.of(el);
        if (!frame && !secret) continue;
        const rect = el.getBoundingClientRect();
        if (top && inTopLayer(el)) refused = 'part of the page that must be hidden is shown above everything else';
        if (secret) { add(rect, x, y); continue; }
        let inner = null, ok = false;
        try {
          inner = el.contentDocument;
          const verdict = inner && mayShow(inner.location, allowed);
          ok = verdict === 'inherit' ? true : !!verdict;
        } catch { ok = false; }
        if (!inner || !ok || !plain(el)) { add(rect, x, y); continue; }
        const style = getComputedStyle(el);
        scan(inner, x + rect.left + el.clientLeft + parseFloat(style.paddingLeft || 0),
          y + rect.top + el.clientTop + parseFloat(style.paddingTop || 0), false, depth + 1);
      }
    };
    scan(document, 0, 0, true, 0);
    // Something of the page in the top layer (a dialog, popover, full screen) is drawn above this
    // overlay whatever its z-index: none may lie over a box.
    if (!refused) {
      for (const el of document.querySelectorAll('dialog[open], [popover]')) {
        let shown = false;
        try { shown = el.matches(TOP_LAYER); } catch { /* an old engine */ }
        if (!shown) continue;
        const r = el.getBoundingClientRect();
        if (boxes.some(b => r.left < b.x + b.width && b.x < r.right && r.top < b.y + b.height && b.y < r.bottom)) {
          refused = 'part of the page is shown above everything else, over what must be hidden';
        }
      }
      if (document.fullscreenElement) refused = 'the page is in full screen';
    }
    return refused ? {refused} : {boxes};
  }
  // How the overlay itself is drawn: page CSS on it or on <html> may make the cover see-through.
  const drawnPlain = () => {
    for (const el of [host, document.documentElement]) {
      const style = getComputedStyle(el);
      if (style.opacity !== '1' || style.visibility !== 'visible' || style.display === 'none') return false;
      for (const name of ['filter', 'clipPath', 'maskImage', 'backdropFilter']) {
        if (style[name] && style[name] !== 'none') return false;
      }
      if (style.transform !== 'none') return false;
      if (style.mixBlendMode && style.mixBlendMode !== 'normal') return false;
    }
    return [...layer.children].every(block => {
      const style = getComputedStyle(block);
      return style.opacity === '1' && style.visibility === 'visible' && style.backgroundColor === 'rgb(138, 138, 138)';
    });
  };
  const MASK_MS = 15000;
  // Injected before the page's own scripts on each navigation, possibly before <html> exists.
  const attach = () => { if (!host.isConnected) document.documentElement.append(host); };
  const start = () => { attach(); new MutationObserver(attach).observe(document.documentElement, {childList: true}); };
  if (document.documentElement) start(); else document.addEventListener('DOMContentLoaded', start, {once: true});
  window.__webagentOverlay = {
    expect(ms = 800) {
      const now = Date.now();
      windows = [...windows.filter(([, until]) => until > now - 10000), [now, now + ms]].slice(-20);
    },
    move(x, y) { cursor.style.transform = `translate(${x - 3}px,${y - 2}px)`; },
    ripple(x, y) {
      const ring = document.createElement('div'); ring.className = 'ripple';
      ring.style.left = x + 'px'; ring.style.top = y + 'px'; root.append(ring);
      setTimeout(() => ring.remove(), 600);
    },
    box(rect) {
      if (!rect) { outline.style.display = 'none'; return; }
      Object.assign(outline.style, {display: 'block', left: rect.x - 3 + 'px', top: rect.y - 3 + 'px',
        width: rect.width + 6 + 'px', height: rect.height + 6 + 'px'});
    },
    // The working agent's name and colours (look.js has checked them).
    agent(look) {
      agentName = look.name;
      root.querySelector('.dot').textContent = look.initial;
      for (const [key, value] of [['accent', look.accent], ['on-accent', look.onAccent], ['bar', look.background], ['ink', look.ink]]) {
        host.style.setProperty('--' + key, value);
      }
      if (userControl) setUser(true);
      else if (text.textContent.startsWith('WebAgent is')) text.textContent = `${agentName} is working here`;
    },
    // Makes way for the agent (0.14.0): when `rect` (the control about to be aimed at, or the point
    // of the input about to be sent) would lie under the bar, the bar moves to the other edge of the
    // window. Where it would be under it there too (a control as tall as the window), it stays, and
    // aim() names the bar as what covers the control. Its buttons are never switched off, so the
    // person's click on them is never passed to the page.
    clear(rect) {
      if (!rect || userControl) return false;
      const pad = 8;
      const under = () => {
        const b = bar.getBoundingClientRect();
        return rect.x < b.right + pad && rect.x + (rect.width || 0) > b.left - pad
          && rect.y < b.bottom + pad && rect.y + (rect.height || 0) > b.top - pad;
      };
      if (!under()) return false;
      bar.classList.toggle('top');
      if (under()) { bar.classList.toggle('top'); return false; }
      return true;
    },
    caption(message) { if (!userControl) text.textContent = message; },
    // The page settings browser_test turned on in this tab (core.js dress), '' when none.
    setting(label) { const tag = root.querySelector('.setting'); tag.textContent = String(label || ''); tag.title = tag.textContent; tag.hidden = !label; },
    user(on) { setUser(on); },
    signInWatch(on) { watchSignIn(on && userControl); },
    signInCard(its) { showCard(userControl ? its : null); },
    said(message) { if (userControl) text.textContent = message; },
    get userControl() { return userControl; },
    // The overlay's own element, so a page read can leave it out.
    get host() { return host; },
    // Screenshot (0.12.0): grey boxes, in the overlay's closed shadow root, over every frame the
    // agent may not see and every secret field, the agent's own bar and pointer hidden. Returns
    // {boxes} or {refused: why}. unmask() follows whatever happened; should it never come (the
    // background stopped), the cover takes itself away after `ms`, and masked() then refuses.
    mask(allowed, ms = MASK_MS) {
      const found = secrets(allowed);
      if (found.refused) return found;
      // Last in the page, so nothing of the page at the same z-index lies above it.
      document.documentElement.append(host);
      layer.replaceChildren(...found.boxes.map(box => {
        const block = document.createElement('div'); block.className = 'mask';
        Object.assign(block.style, {left: box.x + 'px', top: box.y + 'px', width: box.width + 'px', height: box.height + 'px'});
        return block;
      }));
      hideOwn(true);
      masked = found.boxes;
      clearTimeout(maskTimer);
      maskTimer = setTimeout(() => window.__webagentOverlay.unmask(), ms);
      return {boxes: found.boxes.length, rects: found.boxes.map(b => ({x: b.x, y: b.y, width: b.width, height: b.height}))};
    },
    // true while the boxes drawn still cover what must be hidden and nothing of the page is drawn
    // over them or makes them see-through; otherwise why not. Callers accept only true.
    masked(allowed) {
      if (!masked || !host.isConnected) return 'the page replaced the cover';
      if (document.documentElement.lastElementChild !== host) return 'the page put something after the cover';
      if (!drawnPlain()) return 'the page changes how the cover is drawn';
      const now = secrets(allowed);
      if (now.refused) return now.refused;
      const key = list => JSON.stringify(list.map(b => [b.x, b.y, b.width, b.height].map(Math.round)));
      if (key(now.boxes) !== key(masked)) return 'the page moved while it was being covered';
      for (const box of masked) {
        // Only the part inside the window is drawn, so only that part is checked.
        const left = Math.max(0, box.x), top = Math.max(0, box.y);
        const right = Math.min(innerWidth, box.x + box.width), bottom = Math.min(innerHeight, box.y + box.height);
        if (right <= left || bottom <= top) continue;
        const xs = [left + 1, (left + right) / 2, right - 1], ys = [top + 1, (top + bottom) / 2, bottom - 1];
        for (const x of xs) for (const y of ys) {
          if (document.elementFromPoint(x, y) !== host) return 'part of the page is drawn above the cover';
        }
      }
      return true;
    },
    // Resolves true once the page has drawn twice since the cover went up, false after `ms`: a
    // minimised or hidden window draws nothing, so its picture would not show the cover.
    painted(ms = 8000) {
      return new Promise(done => {
        const stop = setTimeout(() => done(false), ms);
        requestAnimationFrame(() => requestAnimationFrame(() => { clearTimeout(stop); done(true); }));
      });
    },
    hidden() { return document.hidden; },
    unmask() { clearTimeout(maskTimer); maskTimer = null; layer.replaceChildren(); hideOwn(false); masked = null; },
  };
})();
