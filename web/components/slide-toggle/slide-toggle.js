'use strict';
// Slide toggle: one choice of a few, side by side in one box, with a mark that slides from the choice that was on to
// the one that is. Used for the Chat Designer's Desktop, Phone and Widget, and for the choices in its panel.
import {requestTouchVibration} from '../vibrate/vibrate.js';
import {loadStyle} from '../popover/load-style.js';

if (typeof document !== 'undefined') loadStyle(new URL('./slide-toggle.css', import.meta.url).href);

const REDRAW_MS = 600; // how soon after a change its page draws the toggle anew
const last = new Map(); // `keep` -> {from, to, at}: the last change of the toggle of that name

/** `options` are {value, label, hint}; onChange(value) runs when a person picks another one. `round` is the pill.
 *  A page that draws the toggle anew on each change names it with `keep`, and the mark still slides.
 *  `buttons` maps each value to its button. setValue(value) slides there too, without onChange. */
export function createSlideToggle({label = '', options = [], value = '', round = false, disabled = false, keep = '', onChange} = {}) {
  const element = document.createElement('div'), mark = document.createElement('span'), buttons = new Map();
  element.className = 'slide-toggle' + (round ? ' is-round' : '');
  element.setAttribute('role', 'radiogroup');
  if (label) element.setAttribute('aria-label', label);
  mark.className = 'slide-toggle-mark';
  mark.setAttribute('aria-hidden', 'true');
  element.append(mark);
  const was = last.get(keep);
  // Drawn anew for a change just made, the mark starts where it was before it.
  const from = was?.to === value && performance.now() - was.at < REDRAW_MS ? was.from : value;
  let current = value, placed = false;
  // Puts the mark on a choice, sliding or at once. Nothing has a width before it is on the page.
  function stand(id, slide) {
    const item = buttons.get(id);
    mark.hidden = !item;
    if (!item?.offsetWidth) return false;
    element.classList.toggle('is-sliding', slide);
    Object.assign(mark.style, {width: item.offsetWidth + 'px', transform: `translateX(${item.offsetLeft}px)`});
    return true;
  }
  const setValue = next => {
    if (next !== current && keep) last.set(keep, {from: current, to: next, at: performance.now()});
    current = next;
    for (const [id, item] of buttons) {
      item.setAttribute('aria-checked', String(id === next));
      // One stop for Tab; the arrows go between them.
      item.tabIndex = id === next || (!buttons.has(next) && id === options[0].value) ? 0 : -1;
    }
    stand(next, placed);
  };
  const pick = next => { if (next === current) return; setValue(next); onChange?.(next); };
  for (const option of options) {
    const item = document.createElement('button');
    Object.assign(item, {type: 'button', textContent: option.label, disabled});
    item.setAttribute('role', 'radio');
    if (option.hint) item.title = option.hint;
    item.addEventListener('click', event => { requestTouchVibration(event); pick(option.value); });
    buttons.set(option.value, item);
    element.append(item);
  }
  element.addEventListener('keydown', event => {
    const move = {ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1}[event.key];
    if (!move) return;
    event.preventDefault();
    const ids = [...buttons.keys()], next = ids[(ids.indexOf(current) + move + ids.length) % ids.length];
    buttons.get(next).focus();
    pick(next);
  });
  setValue(value);
  // Once it has a size, and whenever that changes (its page shows, its font loads), the mark goes where it belongs.
  new ResizeObserver(() => {
    if (placed) { stand(current, false); return; }
    if (!stand(from, false)) return;
    placed = true;
    if (from === current) return;
    void mark.offsetWidth; // the start is drawn first
    stand(current, true);
  }).observe(element);
  return {element, input: element, buttons, getValue: () => current, setValue,
    setDisabled: off => { for (const item of buttons.values()) item.disabled = !!off; }};
}
