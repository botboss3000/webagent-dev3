'use strict';
// Rows of the settings look that open in place, as the chat modes do: a chevron, a title and a hint
// in the head, the body built on first opening. Used by the chat modes, the final response and
// message review on Modes and Models, the Levels and limits card and the record lists (records.js).
import {unfold} from '../../../components/motion/motion.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

export const CHEVRON = '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg>';
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** Lines a plain config row up with the open rows beside it. Returns the row. */
export function besideOpenRows(made) {
  made.row.classList.add('mode-head', 'mode-default');
  made.row.querySelector('.list-text').classList.add('mode-text');
  return made;
}

/** A row in `list` that opens to a body `build(body)` fills the first time. */
export function createOpenRow(list, {id, title, hint, build}) {
  const element = node('div', 'list-item mode-row');
  const head = node('div', 'list-row cfr-row mode-head');
  const body = node('div', 'list-body mode-body');
  const button = node('button', 'list-text mode-open');
  const chevron = node('span', 'mode-chevron');
  const text = node('span', 'mode-text');
  button.type = 'button';
  button.setAttribute('aria-expanded', 'false');
  body.id = id;
  button.setAttribute('aria-controls', id);
  chevron.innerHTML = CHEVRON;
  text.append(node('span', 'list-title', title), node('span', 'list-hint', hint));
  button.append(chevron, text);
  head.append(button);
  element.append(head, body);
  list.append(element);
  const show = (next) => {
    if (next && !body.childElementCount) build(body);
    element.classList.toggle('expanded', next);
    button.setAttribute('aria-expanded', String(next));
  };
  button.addEventListener('click', (event) => { requestTouchVibration(event); show(!element.classList.contains('expanded')); unfold(body, element.classList.contains('expanded')); });
  return {element, head, body, open: () => show(true)};
}
