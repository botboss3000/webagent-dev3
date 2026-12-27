// A message shown on its own in a modal, from a copy of its content so it stays put while the
// transcript changes underneath. Escape, the close button and the phone's back press close it.
import { icon } from '../../components/icon/icon.js';
import { pushBackHandler } from '../../shell/history-back.js';
import { wearLook } from '../../components/appearance/panel-look.js';

/** Opens `source`'s copy in a dialog titled `title`; focus returns to `opener` on close. */
export function openFullView(source, opener, title = 'Full message') {
  const dialog = document.createElement('dialog');
  dialog.className = 'message-full-view';
  dialog.setAttribute('aria-label', title);
  const head = document.createElement('header');
  const heading = Object.assign(document.createElement('h2'), { textContent: title });
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'message-full-view-close';
  close.setAttribute('aria-label', `Close ${title.toLowerCase()}`);
  close.innerHTML = icon('close', 16);
  head.append(heading, close);
  const body = document.createElement('div');
  body.className = 'message-full-view-body';
  const copy = source.cloneNode(true);
  copy.removeAttribute('tabindex');
  copy.removeAttribute('aria-expanded');
  copy.removeAttribute('aria-controls');
  body.append(copy);
  dialog.append(head, body);
  wearLook(dialog, opener, 'sheet');
  document.body.append(dialog);
  const release = pushBackHandler(() => { dialog.close(); return true; });
  dialog.addEventListener('close', () => {
    release();
    dialog.remove();
    if (opener?.isConnected) opener.focus();
  });
  close.addEventListener('click', () => dialog.close());
  dialog.addEventListener('click', (event) => { if (event.target === dialog) dialog.close(); });
  dialog.showModal();
}
