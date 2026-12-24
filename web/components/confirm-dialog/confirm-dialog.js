// A modal question with Cancel and one approving button. Focus starts on Cancel, so an Enter still
// held from the field behind it cannot approve.

/** Shows the dialog; resolves true when approved, false on Cancel or Escape. */
export function confirmDialog({ title, text, approveLabel = 'Continue', cancelLabel = 'Cancel' }) {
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
    const cancel = button(cancelLabel, 'btn', '');
    const actions = Object.assign(document.createElement('div'), { className: 'confirm-dialog-actions' });
    actions.append(cancel, button(approveLabel, 'btn btn-primary', 'approve'));
    dialog.append(
      Object.assign(document.createElement('h2'), { textContent: title }),
      Object.assign(document.createElement('p'), { textContent: text }),
      actions,
    );
    // Escape closes only this dialog, not a drawer or popover behind it.
    dialog.addEventListener('keydown', (event) => { if (event.key === 'Escape') event.stopPropagation(); });
    dialog.addEventListener('close', () => {
      dialog.remove();
      resolve(dialog.returnValue === 'approve');
    }, { once: true });
    document.body.append(dialog);
    dialog.showModal();
    cancel.focus();
  });
}
