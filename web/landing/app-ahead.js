/* Fetches the app's files in the background while someone reads the landing page, so that Proceed to app opens from the
 * browser's own cache. It only downloads: nothing of the app runs here and its API is never called. The files are found by
 * reading the app's start page and following its imports, so they always match the release that is live. */
(() => {
'use strict';
/* Parts the app loads by itself while it starts (web/shell/shell.js and the pages it opens), which no import in its
 * start page names. A missing one only costs time; landing.browser.test.mjs checks that each still exists. */
const PARTS = ['shell/sign-in/sign-in.js', 'content/content.js', 'chat/chat.js', 'chat/core/conversation-cache.js', 'push/device.js',
  'pages/sessions/page.js', 'pages/sessions/mount.js', 'pages/sessions/js/sessions-page.js', 'chat/chat.html'];
/* Stylesheets it adds by plain address, which the browser keeps but checks again on each use. */
const PLAIN = ['pages/sessions/sessions.css', 'pages/sessions/sessions-search.css',
  'chat/controls/session-dropdown/session-list.css', 'chat/controls/session-dropdown/menu.css', 'chat/session-avatar/session-avatar.css',
  'components/popover/popover.css', 'components/session-menu/session-menu.css', 'components/control-popover-panel/control-popover-panel.css',
  'components/search-field/search-field.css', 'components/models/delete-control.css', 'components/skeleton/skeleton.css',
  'chat/controls/session-dropdown/row.css', 'boot/background/bullet-grid/bullet-grid.css'];
const AT_ONCE = 10, WAIT = 2000;
const IMPORT = /\b(?:from|import)\s*['"]([^'"]+\.js(?:\?[^'"]*)?)['"]/g;
const seen = new Set(), queue = [];
let begun = false, busy = 0;
const add = (address, base) => {
  const url = new URL(address, base || location.origin + '/web/');
  if (url.origin !== location.origin || !url.pathname.startsWith('/web/') || seen.has(url.href)) return;
  seen.add(url.href); queue.push(url.href);
};
const read = async address => {
  const response = await fetch(address, {credentials: 'same-origin', priority: 'low'});
  /* read to the end, or the browser does not keep it */
  return response.ok ? response.text() : '';
};
async function next() {
  while (queue.length) {
    const url = queue.shift();
    try {
      const text = await read(url), path = new URL(url).pathname;
      if (path === '/web/shell/version.js') {
        /* parts that are not named by a stamped import get the release's stamp here, as stampedModule() gives it */
        const tag = /WEB_ASSET_VERSION\s*=\s*'([^']+)'/.exec(text)?.[1];
        for (const part of PARTS) add(!tag || tag === 'dev' && part.endsWith('.js') ? part : part + '?v=' + tag);
      }
      if (path.endsWith('.js') && !path.startsWith('/web/vendor/')) for (const found of text.matchAll(IMPORT)) add(found[1], url);
    } catch { /* the app fetches it itself when it opens */ }
    fill();
  }
}
function fill() { while (busy < AT_ONCE && queue.length) { busy++; next().finally(() => { busy--; }); } }
async function begin() {
  if (begun) return;
  begun = true;
  try {
    const page = new DOMParser().parseFromString(await read('/app'), 'text/html');
    for (const node of page.querySelectorAll('link[rel=stylesheet][href],script[src]')) add(node.getAttribute('href') || node.getAttribute('src'));
    PLAIN.forEach(name => add(name));
    fill();
  } catch { /* offline: nothing to prepare */ }
}
/* someone about to press the button does not wait for the pause below */
for (const kind of ['pointerover', 'focusin', 'touchstart']) {
  document.addEventListener(kind, event => { if (event.target.closest?.('a[href^="/app"]')) begin(); }, {passive: true});
}
/* a visitor who saves data, or is on a very slow line, gets the app only when they ask for it */
const line = navigator.connection;
if (line?.saveData || /2g/.test(line?.effectiveType || '')) return;
/* the page's drawings leave few idle moments, so the wait for one has an end */
const soon = () => setTimeout(() => window.requestIdleCallback ? requestIdleCallback(begin, {timeout: 1000}) : begin(), WAIT);
if (document.readyState === 'complete') soon(); else addEventListener('load', soon, {once: true});
})();
