// Expanding composer: a square icon button that grows across its row into a small text
// composer, keeping the icon at the right as its send button (the context panel's compaction
// note, the session shelf's rename). Enter or the icon sends, Shift+Enter adds a line in a
// multi-line field, Escape folds it back. A press outside folds it while it is empty, or always
// with `dismiss: 'any'`; leaving the field folds it while it is empty. The host lays out the row;
// `.expanding-composer.is-open` tells it the composer is open (for example to shrink a
// neighbouring button). Call `open()` once the element is on the page to start it open.

const CSS = new URL('./expanding-composer.css', import.meta.url).href;

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

/**
 * Creates the composer. `iconHtml` and `label` name the closed button; `sendIconHtml` and
 * `sendLabel` the send button while open. `value` is the field's starting text, restored on fold.
 * `onSubmit(text)` receives the trimmed text; `onFold()` runs after it folds.
 * Returns { element, field, open, fold, setBusy, isOpen }.
 */
export function createExpandingComposer({
  iconHtml, label, sendIconHtml = iconHtml, sendLabel = label, placeholder = '', fieldLabel = placeholder || label,
  value = '', multiline = true, dismiss = 'empty', onSubmit, onFold = null,
}) {
  attachStyles();
  const form = document.createElement('form');
  form.className = 'expanding-composer';
  const field = document.createElement(multiline ? 'textarea' : 'input');
  if (multiline) field.rows = 1;
  else Object.assign(field, { type: 'text', enterKeyHint: 'done', autocomplete: 'off' });
  field.className = 'expanding-composer-field';
  field.placeholder = placeholder;
  field.setAttribute('aria-label', fieldLabel);
  field.tabIndex = -1;
  field.value = value;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'expanding-composer-button';
  form.append(field, button);
  const show = (html, text) => { button.innerHTML = html; button.setAttribute('aria-label', text); button.title = text; };
  show(iconHtml, label);
  const isOpen = () => form.classList.contains('is-open');
  const empty = () => !field.value.trim();
  const grow = () => {
    if (!multiline) return;
    field.style.height = 'auto';
    field.style.height = `${field.scrollHeight}px`;
  };
  const outside = (event) => {
    if (!form.isConnected) { document.removeEventListener('pointerdown', outside, true); return; }
    if (!form.contains(event.target) && (dismiss === 'any' || empty())) fold();
  };
  function open() {
    if (isOpen()) return;
    form.classList.add('is-open');
    field.tabIndex = 0;
    show(sendIconHtml, sendLabel);
    field.focus({ preventScroll: true });
    if (field.value) field.select();
    document.addEventListener('pointerdown', outside, true);
  }
  function fold() {
    if (!isOpen()) return;
    form.classList.remove('is-open');
    field.value = value;
    field.tabIndex = -1;
    // Back to the CSS one-row height: measuring now, at zero width, would wrap the text tall.
    field.style.height = '';
    field.blur();
    setBusy(false);
    show(iconHtml, label);
    document.removeEventListener('pointerdown', outside, true);
    onFold?.();
  }
  function setBusy(busy) {
    button.disabled = busy;
    field.readOnly = busy;
  }
  button.addEventListener('click', () => {
    if (!isOpen()) open();
    else if (empty()) field.focus();
    else form.requestSubmit();
  });
  field.addEventListener('input', grow);
  field.addEventListener('keydown', (event) => {
    // Escape folds the composer only; it must not also close the panel around it.
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); fold(); return; }
    if (multiline && event.key === 'Enter' && !event.shiftKey && !event.isComposing) { event.preventDefault(); form.requestSubmit(); }
  });
  field.addEventListener('blur', () => setTimeout(() => {
    if (isOpen() && empty() && !form.contains(document.activeElement)) fold();
  }, 0));
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    if (!isOpen() || empty() || button.disabled) return;
    onSubmit(field.value.trim());
  });
  return { element: form, field, open, fold, setBusy, isOpen };
}
