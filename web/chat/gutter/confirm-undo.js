// Undo rewinds the conversation, so it asks first. When the composer already holds text, the
// choices also say what becomes of the undone message: replace it, keep it, or add to it.
/** Resolves 'replace' | 'keep' | 'append', or null when cancelled. */
export function confirmUndo(hasDraft) {
  return new Promise((resolve) => {
    const dialog = document.createElement('dialog');
    dialog.className = 'message-confirm';
    dialog.append(Object.assign(document.createElement('p'), {
      textContent: 'Undo this message and all later messages? This changes conversation history; external tool effects remain.',
    }));
    if (hasDraft) dialog.append(Object.assign(document.createElement('p'), { textContent: 'The composer already has text. Choose how to return the undone message.' }));
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      dialog.close();
      dialog.remove();
      resolve(value);
    };
    const choices = hasDraft
      ? [['Clear & replace', 'replace'], ['Keep current', 'keep'], ['Append', 'append'], ['Cancel', null]]
      : [['Undo', 'replace'], ['Cancel', null]];
    const row = document.createElement('div');
    row.className = 'message-confirm-actions';
    for (const [label, value] of choices) {
      const button = Object.assign(document.createElement('button'), { type: 'button', textContent: label });
      button.addEventListener('click', () => finish(value));
      row.append(button);
    }
    dialog.append(row);
    dialog.addEventListener('cancel', (event) => { event.preventDefault(); finish(null); });
    document.body.append(dialog);
    dialog.showModal();
    row.lastElementChild.focus();
  });
}
