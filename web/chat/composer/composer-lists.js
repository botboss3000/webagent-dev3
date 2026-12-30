// List editing for the chat composer and the app's other plain-text Markdown fields: a typed
// trigger becomes the centered-dot bullet or "N. ", Enter continues or exits the list, and
// Backspace removes a marker at the content start. The pure rules live in chat/core/composer-lists.js.
import { normalizeTrigger, continueList, removeMarker } from '../core/composer-lists.js';

const BOUND = new WeakSet();

/* Applies one edit with the browser's own undo history (execCommand), falling back to setRangeText. */
function applyEdit(field, edit) {
  field.focus({ preventScroll: true });
  field.setSelectionRange(edit.from, edit.to);
  let applied = false;
  try {
    applied = edit.text ? document.execCommand('insertText', false, edit.text) : document.execCommand('delete');
  } catch {
    applied = false;
  }
  if (!applied) {
    field.setRangeText(edit.text, edit.from, edit.to, 'end');
    field.dispatchEvent(new InputEvent('input', {
      bubbles: true,
      inputType: edit.text ? 'insertText' : 'deleteContentBackward',
      data: edit.text || null,
    }));
  }
  field.setSelectionRange(edit.caret, edit.caret);
}

/**
 * Binds list editing to one textarea. The hooks decide what a key does on a list item:
 *   enterContinues(event)   unmodified Enter continues or exits the list instead of its default
 *   shiftContinues(event)   Shift+Enter continues the list (otherwise it stays a soft line break)
 *   newlineContinues(event) a line break with no handled Enter keydown continues the list
 * Returns a destroy function; a field is bound at most once.
 */
export function bindListTextarea(field, options = {}) {
  if (!field || BOUND.has(field)) return { destroy() {} };
  BOUND.add(field);
  const enterContinues = options.enterContinues || (() => true);
  const shiftContinues = options.shiftContinues || (() => false);
  const newlineContinues = options.newlineContinues || (() => true);
  let lastEnter = null;
  let composing = false;
  let busy = false;

  const run = (edit) => {
    if (!edit || busy) return false;
    busy = true;
    try { applyEdit(field, edit); } finally { busy = false; }
    return true;
  };

  const onKeyDown = (event) => {
    if (event.key !== 'Enter' && event.key !== 'Backspace') { lastEnter = null; return; }
    if (event.isComposing || event.keyCode === 229 || event.defaultPrevented) return;
    if (event.key === 'Backspace') {
      lastEnter = null;
      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      const edit = removeMarker(field.value, field.selectionStart, field.selectionEnd);
      if (!edit) return;
      event.preventDefault();
      run(edit);
      return;
    }
    if (event.ctrlKey || event.metaKey || event.altKey) { lastEnter = null; return; }
    const edit = continueList(field.value, field.selectionStart, field.selectionEnd);
    lastEnter = { shiftKey: event.shiftKey };
    const continues = event.shiftKey ? shiftContinues(event) : enterContinues(event);
    if (!edit || !continues) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    run(edit);
  };

  const onBeforeInput = (event) => {
    if (event.isComposing) return;
    const type = event.inputType || '';
    if (type !== 'insertLineBreak' && type !== 'insertParagraph') return;
    const pending = lastEnter;
    lastEnter = null;
    if (pending?.shiftKey) return;
    if (!newlineContinues(event)) return;
    const edit = continueList(field.value, field.selectionStart, field.selectionEnd);
    if (!edit) return;
    event.preventDefault();
    run(edit);
  };

  const normalizeAtCaret = () => {
    if (composing || busy) return;
    if (field.selectionStart !== field.selectionEnd) return;
    const edit = normalizeTrigger(field.value, field.selectionStart);
    if (edit) run(edit);
  };

  const onInput = (event) => {
    if (!busy) lastEnter = null;
    if (busy || composing || !event.isTrusted) return;
    if (event.inputType !== 'insertText' || !event.data || !event.data.endsWith(' ')) return;
    normalizeAtCaret();
  };

  const onCompositionStart = () => { composing = true; };
  const onCompositionEnd = () => {
    composing = false;
    lastEnter = null;
    queueMicrotask(normalizeAtCaret);
  };

  field.addEventListener('keydown', onKeyDown);
  field.addEventListener('beforeinput', onBeforeInput);
  field.addEventListener('input', onInput);
  field.addEventListener('compositionstart', onCompositionStart);
  field.addEventListener('compositionend', onCompositionEnd);
  return {
    destroy() {
      field.removeEventListener('keydown', onKeyDown);
      field.removeEventListener('beforeinput', onBeforeInput);
      field.removeEventListener('input', onInput);
      field.removeEventListener('compositionstart', onCompositionStart);
      field.removeEventListener('compositionend', onCompositionEnd);
      BOUND.delete(field);
    },
  };
}

/**
 * Gives the chat composer's field its list editing. The input control writes list_enter onto
 * the field (data-list-enter): "list" continues lists on Enter; "send" leaves Enter to
 * enter_behavior and continues lists on the newline keys (Shift+Enter, phone Enter, newline mode).
 */
export function mountComposerLists(host) {
  const field = host?.querySelector('.composer-input');
  if (!field) return null;
  const mode = () => (field.dataset.listEnter === 'send' ? 'send' : 'list');
  return bindListTextarea(field, {
    enterContinues: () => mode() === 'list',
    shiftContinues: () => mode() === 'send',
    newlineContinues: () => true,
  });
}
