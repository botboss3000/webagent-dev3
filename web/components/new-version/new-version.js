'use strict';
// "A newer version is live" notice for long-open pages. Each UI release stamps its own tag into
// web/shell/version.js (build-service/README.md, "Web cache stamps"); a tab keeps the tag it booted
// with, so a page compares that with the tag the server now serves and offers a reload. /app is served
// no-store, so a plain reload picks up the new release. A page that can load its own new version in place
// passes `update`; the bar then shows only when that fails. The notice never reloads the app by itself.
import {WEB_ASSET_VERSION} from '../../shell/version.js';
import {refresh} from '../refresh/refresh.js';
import {requestTouchVibration} from '../vibrate/vibrate.js';

// The bar's own stylesheet, linked once per page the first time a notice is made.
const STYLE = new URL('./new-version.css', import.meta.url).href;
function ensureStyle() {
  if (!document.head || document.querySelector?.(`link[href="${STYLE}"]`)) return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = STYLE;
  document.head.append(link);
}

// Checking at most once a minute keeps it to one small static read; it never reaches the broker.
const CHECK_EVERY_MS = 60000;

// The release tag in the text of web/shell/version.js, or null.
export function releaseTag(text) {
  return /WEB_ASSET_VERSION\s*=\s*'([^']+)'/.exec(String(text || ''))?.[1] || null;
}

// The notice element plus check(), which a page calls from its own poll. `booted` is the tab's tag;
// `read()` returns the served version.js text (both injectable for tests). `update(tag)` puts the page's
// new version in place; false means not now (the reader is in the middle of something), so the next check
// asks again, and a throw shows the bar.
export function newVersionNotice({booted = WEB_ASSET_VERSION, every = CHECK_EVERY_MS, now = () => Date.now(), update = null,
  read = () => fetch('/web/shell/version.js', {cache: 'no-store', credentials: 'same-origin'})
    .then(response => response.ok ? response.text() : '')} = {}) {
  ensureStyle();
  const root = document.createElement('div');
  root.className = 'nv-bar';
  root.setAttribute('role', 'status');
  root.hidden = true;
  const text = document.createElement('span');
  text.textContent = 'A newer version of this page is live.';
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'nv-reload';
  button.textContent = 'Reload';
  button.addEventListener('click', event => { requestTouchVibration(event); refresh(); });
  root.append(text, button);
  let last = -Infinity;
  let pending = false;
  // Source checkouts run unstamped ('dev'): nothing to compare.
  async function check() {
    if (booted === 'dev' || !root.hidden || pending || now() - last < every) return !root.hidden;
    pending = true;
    last = now();
    try {
      const served = releaseTag(await read());
      if (served && served !== 'dev' && served !== booted) {
        try {
          if (update) await update(served);
          else root.hidden = false;
        } catch {
          root.hidden = false;
        }
      }
    } catch {
      // A failed read leaves the notice hidden; the next check tries again.
    } finally {
      pending = false;
    }
    return !root.hidden;
  }
  return {root, check};
}
