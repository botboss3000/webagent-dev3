// Injected into each agent tab by the page driver (never into the user's other tabs), in its
// own script world: page scripts cannot see `__webagentOverlay` or the `__webagentUser` signal.
// Shows the agent's pointer, click ripples and typing, and hands control to the user as
// soon as they click or type themselves. Its host is aria-hidden so page reads skip it,
// and it ignores pointer events except on its own buttons.
(() => {
  if (window.__webagentOverlay) return;
  const host = document.createElement('webagent-overlay');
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
    .bar.user{pointer-events:auto}
    .dot{width:22px;height:22px;border-radius:50%;background:var(--accent);color:var(--on-accent);flex:none;display:grid;place-items:center;font-weight:600;font-size:12px}
    .bar.user .dot{box-shadow:0 0 0 2px var(--bar),0 0 0 4px #3fb950}
    .text{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
    button{font:inherit;border:1px solid var(--accent);background:transparent;color:inherit;border-radius:8px;padding:4px 10px;cursor:pointer;flex:none}
    button:hover{background:var(--accent);color:var(--on-accent)}
    [hidden]{display:none!important}
    .mask{position:fixed;background:#8a8a8a;pointer-events:auto}
    .shot{visibility:hidden!important}
  </style>
  <svg class="cursor" viewBox="0 0 24 24"><path d="M3 2l7 19 2.5-7.5L20 11z" style="fill:var(--accent)" stroke="#fff" stroke-width="1.5"/></svg>
  <div class="outline"></div>
  <div class="masks"></div>
  <div class="bar"><span class="dot">W</span><span class="text">WebAgent is ready</span><button type="button" hidden>Hand back to agent</button></div>`;
  const cursor = root.querySelector('.cursor'), outline = root.querySelector('.outline');
  const bar = root.querySelector('.bar'), text = root.querySelector('.text'), handBack = root.querySelector('button');
  // The agent's own input arrives as trusted events too; it announces each one first.
  let agentUntil = 0, userControl = false, agentName = 'WebAgent';
  const notify = message => { try { window.__webagentUser?.(message); } catch {} };
  const setUser = on => {
    userControl = on;
    bar.classList.toggle('user', on);
    handBack.hidden = !on;
    text.textContent = on ? `You have control. ${agentName} waits.` : `${agentName} is working here`;
  };
  const takeOver = event => {
    if (!event.isTrusted || userControl || Date.now() < agentUntil) return;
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
  // ---- Screenshot cover (mask, masked, unmask below) ----
  const layer = root.querySelector('.masks');
  // While the picture is taken the agent's own bar, pointer and outline are hidden.
  const hideOwn = on => root.querySelectorAll('.cursor,.outline,.bar,.ripple').forEach(el => el.classList.toggle('shot', on));
  let masked = null, maskTimer = null;
  // Fields whose text is never captured: passwords, one-time codes, card details (any element).
  const SECRET = 'input[type=password i],[autocomplete~="current-password" i],[autocomplete~="new-password" i],'
    + '[autocomplete~="one-time-code" i],[autocomplete*="cc-" i]';
  const related = (a, b) => a === b || a.endsWith('.' + b);
  // `allowed`: {sites, blocked} where sites are the entries this agent may use and was agreed to.
  const mayShow = (where, allowed) => {
    if (!/^https?:$/.test(where.protocol)) return where.href === 'about:blank' || where.href === 'about:srcdoc' ? 'inherit' : false;
    const name = where.hostname.toLowerCase().replace(/\.$/, ''), last = name.split('.').at(-1);
    if (allowed.blocked.some(app => app && (related(name, app) || related(app, name)))) return false;
    if (name.includes(':') || /^(\d|0x)/.test(last)) return false;
    return allowed.sites.some(site => related(name, site));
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
        const secret = !frame && el.matches?.(SECRET);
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
    expect(ms = 800) { agentUntil = Date.now() + ms; },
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
    caption(message) { if (!userControl) text.textContent = message; },
    user(on) { setUser(on); },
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
      return {boxes: found.boxes.length};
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
