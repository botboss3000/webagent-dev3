'use strict';
import { mountBuilds } from './builds.js';

// How long the new copy may take to fill its parts before the reader's place on the page is let go.
const SETTLE_MS = 5000;
// How long a new release's stylesheet may take before the update is given up.
const STYLE_LIMIT_MS = 15000;

// The release's own copy of the page's stylesheet, in the place of the one now in use. The old one stays until the
// caller drops it, so the page is never without styles.
async function loadStyle(tag) {
  const old = document.querySelector('link[data-page-css*="/pages/builds/builds.css"]');
  if (!old) return () => {};
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = new URL('./builds.css', import.meta.url).href + '?v=' + tag;
  link.dataset.pageCss = old.dataset.pageCss;
  try {
    await new Promise((resolve, reject) => {
      const limit = setTimeout(() => reject(Error('The new stylesheet did not load in time')), STYLE_LIMIT_MS);
      link.onload = () => { clearTimeout(limit); resolve(); };
      link.onerror = () => { clearTimeout(limit); reject(Error('The new stylesheet did not load')); };
      old.after(link);
    });
  } catch (error) {
    link.remove();
    throw error;
  }
  return () => old.remove();
}

// The element that scrolls the page: the nearest one around the mount that has more than it shows.
function scrollerOf(node) {
  for (let el = node; el; el = el.parentElement) {
    if (el.scrollHeight > el.clientHeight && /auto|scroll/.test(getComputedStyle(el).overflowY)) return el;
  }
  return document.scrollingElement;
}

// Puts the page back where the reader had scrolled to. The new copy is shorter until its cards have loaded, so this is
// repeated as it grows, until the reader scrolls or it has settled.
function keepPlace(scroller, top) {
  const stop = new AbortController();
  const place = () => {
    if (stop.signal.aborted) return;
    if (Math.abs(scroller.scrollTop - top) > 1) scroller.scrollTop = top;
    requestAnimationFrame(place);
  };
  for (const kind of ['wheel', 'touchstart', 'pointerdown', 'keydown']) {
    window.addEventListener(kind, () => stop.abort(), {signal: stop.signal, capture: true, passive: true});
  }
  setTimeout(() => stop.abort(), SETTLE_MS);
  place();
}

export function start(mount) {
  const headerTargets = ['tab-button-builds', 'mobile-nav-builds']
    .map(id => document.getElementById(id)).filter(Boolean);
  for (const target of headerTargets) {
    const spinner = document.createElement('span');
    spinner.className = 'build-header-spinner';
    spinner.setAttribute('aria-hidden', 'true');
    spinner.hidden = true;
    target.append(spinner);
  }
  function setActive(count) {
    const active = count > 0;
    for (const target of headerTargets) {
      const spinner = target.querySelector('.build-header-spinner');
      spinner.hidden = !active;
      spinner.textContent = active ? String(count) : '';
      if (active) target.setAttribute('aria-label', 'Builds — ' + count + ' active build' + (count === 1 ? '' : 's'));
      else target.removeAttribute('aria-label');
    }
    document.body.classList.toggle('v3-build-active', active);
  }
  let dispose = null;
  let generation = 0;
  let mountPage = mountBuilds;
  let updatedTo = null;
  let swapping = false;
  // The count beside Builds in the menu keeps its number while one copy of the page follows the other.
  const report = count => { if (!swapping) setActive(count); };
  const open = view => { dispose = mountPage(mount, report, {view, update}); };
  // A newer release is live: loads its copy of this page and puts it in the place of the old one. The rest of the app stays
  // as it is. False while the reader is in the middle of something (builds.js busy); it is asked again a minute later.
  async function update(tag) {
    if (tag === updatedTo) throw Error('This release was loaded already');
    if (dispose?.busy()) return false;
    const current = generation;
    const next = await import(new URL('./builds.js', import.meta.url).href + '?v=' + tag);
    const dropOldStyle = await loadStyle(tag);
    // The reader may have begun something, or signed out, while it loaded.
    if (current !== generation || !dispose || dispose.busy()) {
      document.querySelector('link[href$="/builds.css?v=' + tag + '"]')?.remove();
      return false;
    }
    updatedTo = tag;
    const scroller = scrollerOf(mount), top = scroller?.scrollTop, view = dispose.view(), before = mountPage;
    swapping = true;
    try {
      dispose();
      mountPage = next.mountBuilds;
      open(view);
      dropOldStyle();
    } catch (error) {
      // The new copy does not start: the old one goes on, and its next check shows the Reload bar.
      console.error('Builds page update failed', error);
      mountPage = before;
      open(view);
    } finally {
      swapping = false;
    }
    if (top) keepPlace(scroller, top);
    return true;
  }
  async function syncIdentity() {
    const current = ++generation;
    setActive(0);
    const response = await fetch('/api/v3/auth/me', {credentials: 'same-origin'});
    const me = response.ok ? await response.json() : null;
    if (current !== generation) return;
    dispose?.();
    dispose = null;
    mount.replaceChildren();
    if (me?.is_admin) open();
  }
  window.addEventListener('v3-identity-changed', () => { void syncIdentity(); });
  void syncIdentity();
}
