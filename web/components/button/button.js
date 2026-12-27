// Button (button.css) made from script: an optional icon, and `confirm` for an action that needs a
// second press. The first press arms it (its label becomes `confirm` and it turns solid red) and
// only a second press within `confirmMs` runs the action, as the session menu's Archive does.
// A plain button needs no script: write the class names.

/**
 * Creates the button. `kind` is '', 'primary', 'quiet' or 'danger'; `size` is '', 'sm' or 'lg';
 * `iconHtml` draws an optional icon before the label (above it with `stacked`); `className` adds the
 * host's own hooks. `onPress(event)` runs on a press, or on the confirming press with `confirm`.
 * Returns { element, setLabel, disarm }.
 */
export function createButton({ label, kind = '', size = '', iconHtml = '', className = '', stacked = false, confirm = '', confirmMs = 3000, onPress }) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = ['btn', kind && `btn-${kind}`, size && `btn-${size}`, stacked && 'btn-stacked', className].filter(Boolean).join(' ');
  if (iconHtml) {
    const glyph = document.createElement('span');
    glyph.className = 'btn-icon-box';
    glyph.setAttribute('aria-hidden', 'true');
    glyph.innerHTML = iconHtml;
    button.append(glyph);
  }
  const text = document.createElement('span');
  text.className = 'btn-label';
  button.append(text);
  let current = label;
  const setLabel = (value) => { current = value; if (!button.classList.contains('is-armed')) text.textContent = value; };
  setLabel(label);
  let timer = 0;
  const disarm = () => {
    clearTimeout(timer);
    button.classList.remove('is-armed');
    text.textContent = current;
  };
  button.addEventListener('click', (event) => {
    if (confirm && !button.classList.contains('is-armed')) {
      button.classList.add('is-armed');
      text.textContent = confirm;
      timer = setTimeout(disarm, confirmMs);
      return;
    }
    if (confirm) disarm();
    onPress(event);
  });
  return { element: button, setLabel, disarm };
}
