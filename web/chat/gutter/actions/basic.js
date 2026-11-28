// The actions that need nothing but the message: copy its text, open it full size, fold it away.
import { copyText } from '../../../ui-components/shared/models/clipboard.js';
import { iconButton } from '../controls.js';
import { openFullView } from '../full-view.js';

/** Copies `text` and tells the button the outcome through its label. */
export function copyWithLabel(button, text) {
  void copyText(text).then(() => { button.title = 'Copied'; }).catch(() => { button.title = 'Copy failed'; });
}

export function copyAction(getText) {
  return iconButton('Copy text', 'copy', (button) => copyWithLabel(button, getText()));
}

export function fullViewAction(bubble) {
  return iconButton('Open full view', 'expand', (button) => openFullView(bubble, button));
}

/** Folds the bubble down to its first lines; the bubble keeps its place in the transcript. */
export function collapseAction(bubble) {
  return iconButton('Collapse message', 'caret', (button) => {
    const folded = bubble.classList.toggle('is-collapsed');
    button.title = folded ? 'Expand message' : 'Collapse message';
    button.setAttribute('aria-label', button.title);
    button.setAttribute('aria-expanded', String(!folded));
  });
}
