'use strict';
// Rolling number: a count whose changed digits roll past the ones between, up as it grows and down as it shrinks.
// Used for the characters of a field of several lines (config-controls.js createTextArea).
import {loadStyle} from '../popover/load-style.js';
import {motion} from '../motion/motion.js';

if (typeof document !== 'undefined') loadStyle(new URL('./rolling-number.css', import.meta.url).href);

const node = (tag, className, text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const still = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
const DIGIT = /\d/;

/** What one place shows on its way from digit `from` ('' when it was empty) to `to`, in the order it passes by. */
export function passing(from, to, up) {
  const seen = [from];
  if (!DIGIT.test(from)) return [from, to];
  for (let at = +from; at !== +to;) { at = (at + (up ? 1 : 9)) % 10; seen.push(String(at)); }
  return seen;
}

/** `value` is a whole number. setValue(next) rolls there; with motion reduced, or off the page, it is there at once.
 *  It is for the eye: a screen reader skips it, so its owner says the count in words where that helps. */
export function createRollingNumber({value = 0} = {}) {
  const element = node('span', 'rolling-number');
  element.setAttribute('aria-hidden', 'true');
  let current = null;
  const line = text => node('span', '', text);
  function setValue(next) {
    if (next === current) return;
    const up = next > current, rolls = current !== null && element.isConnected && !still();
    const old = current === null ? '' : current.toLocaleString('en-US'), text = next.toLocaleString('en-US');
    current = next;
    element.dataset.value = text;
    // Places are counted from the right, so 999 to 1,000 rolls each nine and lets the one in.
    element.replaceChildren(...[...text].map((mark, index) => {
      if (!DIGIT.test(mark)) return node('span', 'rolling-mark', mark);
      const cell = node('span', 'rolling-digit'), strip = node('span', 'rolling-strip'), was = old[old.length - text.length + index] ?? '';
      cell.append(strip);
      strip.append(line(mark));
      if (!rolls || was === mark) return cell;
      const seen = passing(DIGIT.test(was) ? was : '', mark, up), far = `translateY(calc(var(--roll-line) * ${1 - seen.length}))`;
      strip.replaceChildren(...(up ? seen : [...seen].reverse()).map(line));
      const {openMs, easing} = motion();
      strip.animate(up ? [{transform: 'none'}, {transform: far}] : [{transform: far}, {transform: 'none'}], {duration: openMs, easing})
        .finished.then(() => strip.replaceChildren(line(mark)), () => {});
      return cell;
    }));
  }
  setValue(value);
  return {element, getValue: () => current, setValue};
}
