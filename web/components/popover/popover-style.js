// Loads a stylesheet once and says when it is applied, retrying a failed download, so a panel can
// wait for its look instead of showing bare browser buttons.
const RETRY_MS = [300, 1200];
const loads = new Map();

/** The load of `href`: `ready` once applied, `done` settles then (rejects after the last retry; the next call starts over). */
export function loadStyle(href) {
  if (loads.has(href)) return loads.get(href);
  const load = { ready: Boolean(document.querySelector(`link[href="${href}"]`)?.sheet), done: null };
  loads.set(href, load);
  load.done = load.ready ? Promise.resolve() : new Promise((resolve, reject) => {
    const attempt = (tries) => {
      const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href });
      link.onload = () => { load.ready = true; resolve(); };
      link.onerror = () => {
        link.remove();
        if (tries < RETRY_MS.length) { setTimeout(attempt, RETRY_MS[tries], tries + 1); return; }
        loads.delete(href);
        reject(new Error('Part of the page did not load. Check the connection and try again.'));
      };
      document.head.append(link);
    };
    attempt(0);
  });
  // A caller that only preloads does not handle the failure.
  load.done.catch(() => {});
  return load;
}

const CSS = new URL('./popover.css', import.meta.url).href;
/** The popover's own stylesheet, requested as soon as this module loads. */
export const popoverStyle = () => loadStyle(CSS);
if (typeof document !== 'undefined') popoverStyle();
