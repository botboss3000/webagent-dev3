// A modal question with Cancel and one approving button. Focus starts on Cancel, so an Enter still
// held from the field behind it cannot approve.

/** Shows the dialog; resolves true when approved, false on Cancel, Escape or a page change.
 *  `text` may hold paragraphs separated by an empty line; `danger` makes the approving button red; `cancelLabel: null`
 *  leaves one button, for a message with nothing to refuse. */
export function confirmDialog({ title, text = '', approveLabel = 'Continue', cancelLabel = 'Cancel', danger = false }) {
  return new Promise((resolve) => {
    const dialog = document.createElement('dialog');
    dialog.className = 'confirm-dialog';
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
    actions.append(button(approveLabel, danger ? 'btn btn-danger' : 'btn btn-primary', 'approve'));
    dialog.append(
      Object.assign(document.createElement('h2'), { textContent: title }),
      ...text.split('\n\n').filter(Boolean).map((part) => Object.assign(document.createElement('p'), { textContent: part })),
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
    dialog.addEventListener('close', () => {
      window.removeEventListener('pointerdown', hold, true);
      window.removeEventListener('keydown', hold, true);
      window.removeEventListener('hashchange', leave);
      dialog.remove();
      resolve(dialog.returnValue === 'approve');
    }, { once: true });
    document.body.append(dialog);
    dialog.showModal();
    actions.firstElementChild.focus();
  });
}
