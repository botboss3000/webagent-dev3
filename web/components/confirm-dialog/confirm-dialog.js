// A modal question with Cancel and one approving button. Focus starts on Cancel, so an Enter still
// held from the field behind it cannot approve.

import { wearLook } from '../appearance/panel-look.js';

/** Shows the dialog; resolves true when approved, false on Cancel, Escape or a page change.
 *  `text` may hold paragraphs separated by an empty line; `danger` makes the approving button red; `cancelLabel: null`
 *  leaves one button, for a message with nothing to refuse. `from` is the button or panel that asks: from
 *  inside a chat the dialog takes that chat's look, else the app's. An aborted `signal` answers for the person: refused. */
export async function confirmDialog(options) {
  return (await show(options)) !== null;
}

/** The same dialog with one text field, starting with `value` selected; resolves the trimmed text, or null
 *  when refused. Enter approves, and nothing can be approved while the field is empty. `type: 'password'` hides
 *  what is typed. */
export function promptDialog({ label, value = '', type = 'text', ...options }) {
  return show({ ...options, field: { label, value, type } });
}

/** The same dialog with several answers, `choices` as [label, value] pairs with the main one first; resolves
 *  the chosen value, or null when refused. `className` adds a class, such as one that sets its width. */
export function choiceDialog(options) {
  return show(options);
}

// Resolves null when refused, else the field's text or the chosen value.
function show({ title, text = '', approveLabel = 'Continue', cancelLabel = 'Cancel', danger = false, field = null, choices = [[approveLabel, 'approve']], className = '', from = null, signal = null }) {
  return new Promise((resolve) => {
    const dialog = document.createElement('dialog');
    dialog.className = ('confirm-dialog ' + className).trim();
    // The explicit role also pauses the shell's drawer swipes, which look for it.
    dialog.setAttribute('role', 'dialog');
    dialog.setAttribute('aria-label', title);
    const button = (label, className, value) => {
      const node = Object.assign(document.createElement('button'), { type: 'button', className, textContent: label });
      node.addEventListener('click', () => dialog.close(value));
      return node;
    };
    const actions = Object.assign(document.createElement('div'), { className: 'confirm-dialog-actions' });
    if (cancelLabel) actions.append(button(cancelLabel, 'btn', ''));
    const [approve, ...others] = choices.map(([label, value], at) => button(label, at ? 'btn' : danger ? 'btn btn-danger' : 'btn btn-primary', value));
    actions.append(...others, approve);
    let input = null;
    const row = document.createElement('label');
    if (field) {
      input = Object.assign(document.createElement('input'), { className: 'ac-input ac-input-lg', type: field.type, value: field.value, autocomplete: 'off', spellcheck: false });
      input.setAttribute('autocapitalize', 'off');
      const ready = () => { approve.disabled = !input.value.trim(); };
      input.addEventListener('input', ready);
      input.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); approve.click(); }
      });
      ready();
      row.append(field.label, input);
    }
    dialog.append(
      Object.assign(document.createElement('h2'), { textContent: title }),
      ...text.split('\n\n').filter(Boolean).map((part) => Object.assign(document.createElement('p'), { textContent: part })),
      ...(field ? [row] : []),
      actions,
    );
    // A press or Escape here is not one outside the menu, drawer or popover behind the dialog, so none
    // of them close. Caught at the window, ahead of their own capturing listeners on the document.
    const hold = (event) => { if (event.type === 'pointerdown' || event.key === 'Escape') event.stopPropagation(); };
    // Another page must not open under the question. Not popstate: a menu that closed just before this
    // drops its history entry (shell/history-back.js), which pops too.
    const leave = () => dialog.close('');
    window.addEventListener('pointerdown', hold, true);
    window.addEventListener('keydown', hold, true);
    window.addEventListener('hashchange', leave);
    signal?.addEventListener('abort', leave);
    dialog.addEventListener('close', () => {
      window.removeEventListener('pointerdown', hold, true);
      window.removeEventListener('keydown', hold, true);
      window.removeEventListener('hashchange', leave);
      signal?.removeEventListener('abort', leave);
      dialog.remove();
      resolve(dialog.returnValue ? (input ? input.value.trim() : dialog.returnValue) : null);
    }, { once: true });
    wearLook(dialog, from, 'popup');
    document.body.append(dialog);
    dialog.showModal();
    (input || actions.firstElementChild).focus();
    input?.select();
  });
}
