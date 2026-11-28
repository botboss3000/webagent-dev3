// The small icon button every gutter action is drawn with.
import { icon } from '../../components/icon/icon.js';

/** A labelled icon button; `run(button)` is called on press and never reaches the bubble's own press handler. */
export function iconButton(label, name, run) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'turn-gutter-btn';
  button.title = label;
  button.setAttribute('aria-label', label);
  button.innerHTML = icon(name, 14);
  button.addEventListener('click', (event) => { event.stopPropagation(); run?.(button); });
  return button;
}
