// Action button: the outlined, rounded 44 px button the chat panels use for one action (the
// context panel's Compact now, the session shelf's Rename and Archive). With `confirm`, the
// first press arms it (its label becomes `confirm` and it turns solid red) and only a second
// press within `confirmMs` runs the action, as the session menu's Archive does.

const CSS = new URL('./action-button.css', import.meta.url).href;

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

/**
 * Creates the button. `iconHtml` draws an optional icon before the label (above it with
 * `stacked`); `tone: 'danger'` colours it as a destructive action; `className` adds the host's
 * own hooks. `onPress(event)` runs on a press, or on the confirming press with `confirm`.
 * Returns { element, setLabel, disarm }.
 */
export function createActionButton({ label, iconHtml = '', className = '', tone = '', stacked = false, confirm = '', confirmMs = 3000, onPress }) {
  attachStyles();
  const button = document.createElement('button');
  button.type = 'button';
  button.className = ['action-button', tone && `is-${tone}`, stacked && 'is-stacked', className].filter(Boolean).join(' ');
  if (iconHtml) {
    const glyph = document.createElement('span');
    glyph.className = 'action-button-icon';
    glyph.setAttribute('aria-hidden', 'true');
    glyph.innerHTML = iconHtml;
    button.append(glyph);
  }
  const text = document.createElement('span');
  text.className = 'action-button-label';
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
