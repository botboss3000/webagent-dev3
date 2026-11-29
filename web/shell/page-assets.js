// Loads a page's own HTML partial and stylesheets from beside its module. Pages moved from the old UI
// call this from their start(mount), so the old shell (through the one-line stub left in
// legacy main-panel/<page>/) and the new shell mount the same single copy the same way.

// The old shell keeps page styles ahead of its own app.css, as its catalog loader did.
const OLD_SHELL_CSS = 'link[href^="/web/shared-assets/shell/app.css"]';

export async function mountPageAssets(mount, base, { html, css = [] } = {}) {
  for (const name of css) {
    const href = new URL(name, base).href;
    if (document.querySelector(`link[data-page-css="${CSS.escape(href)}"]`)) continue;
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = href;
    link.dataset.pageCss = href;
    document.head.insertBefore(link, document.querySelector(OLD_SHELL_CSS));
  }
  if (!html) return;
  const response = await fetch(new URL(html, base), { credentials: 'same-origin' });
  if (!response.ok) throw new Error(`${html} unavailable (${response.status})`);
  mount.innerHTML = await response.text();
}
