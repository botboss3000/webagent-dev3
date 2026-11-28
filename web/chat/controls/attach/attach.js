// Attach: the + button. Opens the file picker and hands the picked files to the open session as a
// bubbling chat:attach-files event (chat/session/attachments.js uploads and stages them).

import { icon } from '../../../components/icon/icon.js';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-attach';
  button.setAttribute('aria-label', 'Attach files');
  button.title = 'Attach files';
  button.innerHTML = icon('plus', 18);

  button.addEventListener('click', () => {
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = true;
    input.hidden = true;
    input.addEventListener('change', () => {
      button.dispatchEvent(new CustomEvent('chat:attach-files', { bubbles: true, detail: { files: [...input.files] } }));
      input.remove();
    });
    document.body.append(input);
    input.click();
  });

  return button;
}
