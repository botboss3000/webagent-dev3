// The shell's refresh action, ported from the app: one gesture with two stages —
// pull to refresh, pull further for a hard refresh that resets this origin's
// browser data and reloads past the HTTP cache — plus the header button that runs
// the hard refresh directly.

import { purgeAllBrowserData } from './browser-data-reset.js';

const PULL_NORMAL_AT = 0.5; // share of the viewport height that arms a refresh
const PULL_HARD_AT = 0.85; // share that arms the hard refresh
const LOCK_PX = 10; // travel after which a pull is told from a sideways swipe
const DASH = 98; // arc length of the indicator path

/* Hard refresh: wipe the origin's browser data, then reload past the cache. The
   HttpOnly session cookie is invisible to page script, so the user stays signed in. */
export async function hardRefresh() {
  try {
    await purgeAllBrowserData();
  } finally {
    const url = new URL(location.href);
    url.searchParams.set('_', String(Date.now()));
    location.replace(url);
  }
}

/* Plain refresh: reload the page and keep browser data. */
export function refresh() {
  location.reload();
}

/* The header button runs the hard refresh and cannot be pressed twice. */
export function wireRefreshButton(button) {
  if (!button) return;
  button.addEventListener('click', () => {
    if (button.disabled) return;
    button.disabled = true;
    button.classList.add('spinning');
    void hardRefresh();
  });
}

// Two-stage pull from the top of the viewport: half a screen refreshes, most of
// one resets browser data. Only a touch that starts in the top `startZone` pixels
// of the app arms it, and while it is armed only the indicator moves: the page
// never scrolls. Returns a teardown so a page can stop listening.
export function installPullToRefresh({ startZone = 40 } = {}) {
  const indicator = document.getElementById('ptr-indicator');
  const soft = document.getElementById('ptr-soft');
  const hard = document.getElementById('ptr-hard');
  const hint = document.getElementById('ptr-hint');
  if (!indicator || !soft || !hard || !hint) return () => {};

  let dragging = false;
  let startX = 0;
  let startY = 0;
  let pulling = false; // the first LOCK_PX went down, not sideways
  let stage = 0;
  // Scroll positions held still while the pull is armed: every scroller the touch
  // could move (the target's scrollable ancestors and the page itself).
  const frozen = new Map();

  const freezeScrollers = (target) => {
    frozen.clear();
    for (let el = target instanceof Element ? target : null; el; el = el.parentElement) {
      if (el.scrollHeight > el.clientHeight || el.scrollWidth > el.clientWidth) {
        frozen.set(el, [el.scrollTop, el.scrollLeft]);
      }
    }
    const root = document.scrollingElement;
    if (root) frozen.set(root, [root.scrollTop, root.scrollLeft]);
  };

  // A scroll that slips past preventDefault (a browser that cannot cancel the
  // move) is put straight back.
  const onScroll = (event) => {
    if (!dragging) return;
    const el = event.target === document ? document.scrollingElement : event.target;
    const held = frozen.get(el);
    if (held && (el.scrollTop !== held[0] || el.scrollLeft !== held[1])) {
      el.scrollTop = held[0];
      el.scrollLeft = held[1];
    }
  };

  const hide = () => {
    indicator.hidden = true;
    indicator.style.height = '0px';
    indicator.classList.remove('loading');
    hint.textContent = '';
    hint.classList.remove('show');
  };

  const onStart = (event) => {
    if (dragging || indicator.classList.contains('loading') || !event.touches?.length) return;
    const touch = event.touches[0];
    // Only the top band arms the gesture; a pull anywhere else stays scrolling.
    if (touch.clientY < 0 || touch.clientY > startZone || window.scrollY > 5) return;
    dragging = true;
    freezeScrollers(event.target);
    startX = touch.clientX;
    startY = touch.clientY;
    pulling = false;
    stage = 0;
    indicator.hidden = false;
    indicator.style.height = '0px';
    soft.setAttribute('stroke-dashoffset', String(DASH));
    hard.style.display = 'none';
    hard.setAttribute('stroke-dashoffset', String(DASH));
    hint.textContent = '';
    hint.classList.remove('show');
  };

  const onMove = (event) => {
    if (!dragging || !event.touches?.length) return;
    // A second finger is a pinch, never a refresh.
    if (event.touches.length > 1) {
      dragging = false;
      stage = 0;
      hide();
      return;
    }
    const raw = event.touches[0].clientY - startY;
    if (raw <= 0) {
      hide();
      dragging = false;
      return;
    }
    // Flatter than 45 degrees it is a swipe from the screen's edge (drawer-swipe), not a pull.
    const across = Math.abs(event.touches[0].clientX - startX);
    if (!pulling && Math.max(across, raw) >= LOCK_PX) {
      if (across >= raw) {
        hide();
        dragging = false;
        return;
      }
      pulling = true;
    }
    const height = window.innerHeight;
    const normal = height * PULL_NORMAL_AT;
    const hardAt = height * PULL_HARD_AT;
    indicator.style.height = `${Math.min(raw * 0.4, height * 0.85)}px`;
    if (raw >= hardAt) {
      stage = 2;
      soft.setAttribute('stroke-dashoffset', '0');
      hard.style.display = '';
      hard.setAttribute('stroke-dashoffset', String(DASH * (1 - Math.min((raw - normal) / (hardAt - normal), 1))));
      hint.textContent = 'HARD REFRESH';
    } else if (raw >= normal) {
      stage = 1;
      soft.setAttribute('stroke-dashoffset', '0');
      hard.style.display = 'none';
      hint.textContent = 'RELEASE TO REFRESH';
    } else {
      stage = 0;
      soft.setAttribute('stroke-dashoffset', String(DASH * (1 - raw / normal)));
      hard.style.display = 'none';
      hint.textContent = 'PULL TO REFRESH';
    }
    hint.classList.add('show');
    if (event.cancelable) event.preventDefault();
    // The pull owns this move: page scripts that scroll by hand (the chat's header
    // and footer gesture forwarding) never see it.
    event.stopPropagation();
  };

  const onEnd = () => {
    if (!dragging) return;
    const action = stage;
    dragging = false;
    startY = 0;
    stage = 0;
    if (!action) {
      hide();
      return;
    }
    indicator.classList.add('loading');
    hint.textContent = action === 2 ? 'CLEARING BROWSER DATA' : 'REFRESHING';
    hint.classList.add('show');
    // One frame of feedback before the page goes away.
    if (action === 1) setTimeout(refresh, 120);
    if (action === 2) setTimeout(() => void hardRefresh(), 120);
  };

  const onCancel = () => {
    dragging = false;
    stage = 0;
    hide();
  };

  document.addEventListener('touchstart', onStart, { passive: true });
  // Capture on the window runs before any page listener, so the pull can claim a move.
  window.addEventListener('touchmove', onMove, { capture: true, passive: false });
  document.addEventListener('touchend', onEnd, { passive: true });
  document.addEventListener('touchcancel', onCancel, { passive: true });
  document.addEventListener('scroll', onScroll, { capture: true, passive: true });

  return () => {
    document.removeEventListener('touchstart', onStart);
    window.removeEventListener('touchmove', onMove, { capture: true });
    document.removeEventListener('touchend', onEnd);
    document.removeEventListener('touchcancel', onCancel);
    document.removeEventListener('scroll', onScroll, { capture: true });
  };
}
