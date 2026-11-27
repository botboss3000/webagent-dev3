// The box every chat control sits in, shared by the composer and the header so the same keys
// mean the same thing in chat-footer.json and chat-header.json:
//   size_px / size_px_coarse    the visible control (a button's circle) in px
//   space_px / space_px_coarse  room on every side of it, showing what is behind (the bar or
//                               row colour); two neighbours sit 2 x space apart
//   hit_px / hit_px_coarse      the smallest touch target; the whole box (size + 2 x space)
//                               is already tappable, and a smaller box reaches this invisibly
// controls.default sets the whole area, a named control overrides its own button.

/* The value for this device. A coarse pointer reads the _coarse key; a missing coarse size falls
   back to the token, never to the fine number, so a phone cannot drop under the 44px minimum.
   Space and hit have no such risk, so their plain key also serves a coarse pointer. */
function pointerValue(settings, key, coarseFallsBack) {
  if (!settings) return null;
  const coarse = window.matchMedia('(pointer: coarse)').matches;
  const value = coarse ? (settings[`${key}_coarse`] ?? (coarseFallsBack ? settings[key] : undefined)) : settings[key];
  return typeof value === 'number' && value >= 0 ? value : null;
}

function applyBox(element, settings) {
  const size = pointerValue(settings, 'size_px', false);
  if (size) element.style.setProperty('--control-size', `${size}px`);
  const space = pointerValue(settings, 'space_px', true);
  if (space !== null) element.style.setProperty('--control-space', `${space}px`);
  const hit = pointerValue(settings, 'hit_px', true);
  if (hit) element.style.setProperty('--hit-target-min', `${hit}px`);
}

/* Marks every control under root and applies the configured box: controls.default on root, so
   every control inherits it, then each named control's own settings on its element.
   elementFor(id) finds a control's element; elements lists every control to mark. */
export function applyControlBoxes(root, controls = {}, elements = [], elementFor = () => null) {
  for (const element of elements) element.dataset.controlBox = '';
  applyBox(root, controls.default);
  for (const [id, settings] of Object.entries(controls)) {
    if (id === 'default') continue;
    const element = elementFor(id);
    if (element) applyBox(element, settings);
  }
}

/* The height a control takes in its row: its own box plus the space around it. */
export function boxHeight(element) {
  const style = getComputedStyle(element);
  return element.getBoundingClientRect().height + parseFloat(style.marginTop) + parseFloat(style.marginBottom);
}
