// While text on the page is highlighted, the next press only takes the highlight away: nothing under
// it is clicked, focused or opened. Pressing and dragging from plain text still starts a new highlight,
// a second or third quick press still picks a word or paragraph, and a drag that scrolls keeps the
// highlight. Text fields and rich-text editors keep their own selection behaviour.

// A press on one of these is cancelled whole. Not every focusable element: a message and a wide table in it
// can be focused too, and a drag over their text must start a new highlight.
const CONTROL = 'a, button, input, textarea, select, summary, label, option, [role="button"], [role="tab"], [role="menuitem"], [role="switch"], [role="checkbox"], [role="radio"], [role="option"], [role="slider"], [role="separator"], [contenteditable]:not([contenteditable="false"])';
const EDITOR = '[contenteditable]:not([contenteditable="false"])';
const MULTI_CLICK_MS = 500;
const MULTI_CLICK_PX = 6;
// A click follows its release at once; later ones belong to another press.
const CLICK_WAIT_MS = 700;

let installed = false;

function highlighted() {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || !selection.toString().trim()) return null;
  const node = selection.anchorNode;
  const element = node instanceof Element ? node : node?.parentElement;
  return element?.closest(EDITOR) ? null : selection;
}

function onScrollbar(event) {
  const box = event.target;
  // The thumb the app draws itself (components/scrollbars) where the browser's bar cannot be styled.
  if (box.closest?.('.wa-scrollbar')) return true;
  if (!(box instanceof HTMLElement) || getComputedStyle(box).display === 'inline') return false;
  const edge = box.getBoundingClientRect();
  return (box.scrollHeight > box.clientHeight && event.clientX >= edge.left + box.clientLeft + box.clientWidth)
    || (box.scrollWidth > box.clientWidth && event.clientY >= edge.top + box.clientTop + box.clientHeight);
}

/** Installs it once for the page, before anything else that listens for presses on the window. */
export function installHighlightRelease() {
  if (installed) return;
  installed = true;
  let held = null;   // the press that takes the highlight away, until its click
  let last = { at: -Infinity, x: 0, y: 0 };
  const stop = (event, whole) => {
    event.stopImmediatePropagation();
    if (whole) event.preventDefault();
  };
  const on = (type, handler) => window.addEventListener(type, (event) => { if (event.isTrusted) handler(event); }, { capture: true });
  on('pointerdown', (event) => {
    held = null;
    if (!event.isPrimary || event.button !== 0) return;
    const again = event.timeStamp - last.at < MULTI_CLICK_MS && Math.hypot(event.clientX - last.x, event.clientY - last.y) < MULTI_CLICK_PX;
    last = { at: event.timeStamp, x: event.clientX, y: event.clientY };
    // Shift extends the highlight; Ctrl with a click is a Mac's right-click, whose menu copies it.
    if (again || event.shiftKey || event.ctrlKey || onScrollbar(event)) return;
    const selection = highlighted();
    if (!selection) return;
    held = { mouse: event.pointerType === 'mouse', until: Infinity };
    // A finger may be about to scroll, so its highlight goes at the click.
    if (!held.mouse) return;
    selection.removeAllRanges();
    stop(event);
  });
  on('mousedown', (event) => {
    if (held) stop(event, Boolean(event.target.closest?.(CONTROL)) || !held.mouse);
  });
  on('pointerup', (event) => {
    if (!held || !event.isPrimary) return;
    held.until = event.timeStamp + CLICK_WAIT_MS;
    if (held.mouse) stop(event);
  });
  on('mouseup', (event) => { if (held) stop(event); });
  on('pointercancel', () => { held = null; });
  on('keydown', () => { held = null; });
  on('click', (event) => {
    const press = held;
    held = null;
    if (!press || event.timeStamp > press.until) return;
    if (!press.mouse) window.getSelection()?.removeAllRanges();
    stop(event, true);
  });
}
