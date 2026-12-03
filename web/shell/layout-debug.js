// Layout debug outlines for the main panel, switched from the Dashboard's Layout debug tile.
// The choice is kept per signed-in user in this browser until they turn it off. Each kind of
// component (tag plus classes) gets its own outline colour so it can be picked out on screen.
const KEY = 'webagent.web.debugLayout.';
let user = '';
let observer = null;

const hue = (text) => {
  let h = 0;
  for (const ch of text) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return (h * 137.508) % 360;
};

function paint(root) {
  for (const el of [root, ...root.querySelectorAll('*')]) {
    if (!(el instanceof Element)) continue;
    const kind = el.tagName + '.' + (el.getAttribute('class') || '').split(/\s+/).sort().join('.');
    el.style.setProperty('--debug-hue', String(Math.round(hue(kind))));
  }
}

function apply(on) {
  document.body.classList.toggle('debug-layout', on);
  const content = document.getElementById('content');
  observer?.disconnect();
  observer = null;
  if (!on || !content) return;
  paint(content);
  observer = new MutationObserver((changes) => {
    for (const change of changes) for (const added of change.addedNodes) if (added instanceof Element) paint(added);
  });
  observer.observe(content, { childList: true, subtree: true });
}

/** Whether outlines are on for the signed-in user. */
export function layoutDebugOn() {
  try { return localStorage.getItem(KEY + user) === '1'; } catch { return false; }
}

/** Turn outlines on or off for the signed-in user and remember it. */
export function setLayoutDebug(on) {
  try { on ? localStorage.setItem(KEY + user, '1') : localStorage.removeItem(KEY + user); } catch {}
  apply(on);
}

/** Called by the shell once the signed-in user is known. */
export function installLayoutDebug(name) {
  user = name || '';
  apply(layoutDebugOn());
}
