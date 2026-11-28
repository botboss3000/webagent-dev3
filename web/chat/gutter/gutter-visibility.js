// Show and hide a message's gutter by pressing the bubble. A press on a link, button or field
// inside the bubble does nothing here, and neither does the press that ends a text selection, so
// reading, copying and tapping links stay independent of the gutter. The bubble is also a
// keyboard control: Enter or Space on the focused bubble toggles it.
const INTERACTIVE = 'a,button,input,textarea,select,summary,[role="button"],[contenteditable]:not([contenteditable="false"])';

/** `config` is the gutters block of chat-messages.json: { enabled, hideable }. Returns whether the gutter is shown. */
export function bindGutterVisibility(bubble, gutter, config) {
  const hideable = config.enabled !== false && config.hideable === true;
  gutter.hidden = !hideable ? config.enabled === false : true;
  if (!hideable) return;
  bubble.tabIndex = 0;
  bubble.setAttribute('aria-controls', gutter.id);
  bubble.setAttribute('aria-expanded', 'false');
  const toggle = () => {
    gutter.hidden = !gutter.hidden;
    bubble.setAttribute('aria-expanded', String(!gutter.hidden));
  };
  bubble.addEventListener('click', (event) => {
    if (event.defaultPrevented || event.target.closest(INTERACTIVE) || gutter.contains(event.target)) return;
    const selection = window.getSelection();
    if (selection && !selection.isCollapsed && (bubble.contains(selection.anchorNode) || bubble.contains(selection.focusNode))) return;
    toggle();
  });
  bubble.addEventListener('keydown', (event) => {
    if (event.target !== bubble || event.repeat || !['Enter', ' '].includes(event.key)) return;
    event.preventDefault();
    toggle();
  });
}
