// Attach: opens the file picker and hands the picked files to the open session as a bubbling
// chat:attach-files event (chat/session/attachments.js uploads and stages them). It is a + bar
// button (create) and an "Attach files" row in the Chat options panel (panelItem).

import { icon } from '../../../components/icon/icon.js';
import { optionRow } from '../chat-options/panel.js';

/* Opens the file picker; picked files are announced from `source`, inside the chat. */
function pickFiles(source) {
  // The picker covers the page; a field that had focus gets it back once it closes, picked or
  // cancelled, so the composer stays where the user left it.
  const field = document.activeElement?.matches?.('.composer-input') ? document.activeElement : null;
  const done = () => {
    input.remove();
    field?.focus({ preventScroll: true });
  };
  const input = document.createElement('input');
  input.type = 'file';
  input.multiple = true;
  input.hidden = true;
  input.addEventListener('change', () => {
    source.dispatchEvent(new CustomEvent('chat:attach-files', { bubbles: true, detail: { files: [...input.files] } }));
    done();
  });
  input.addEventListener('cancel', done);
  document.body.append(input);
  input.click();
}

/** The Chat options row: closes the panel and opens the picker. */
export async function panelItem(context) {
  const state = await context.state().catch(() => null);
  if (state?.composer?.attachments === false) return null;
  return optionRow({
    glyph: icon('plus', 18),
    label: 'Attach files',
    onClick: () => {
      context.close();
      pickFiles(context.anchor);
    },
  });
}

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-attach';
  button.setAttribute('aria-label', 'Attach files');
  button.title = 'Attach files';
  button.innerHTML = icon('plus', 18);
  button.addEventListener('click', () => pickFiles(button));
  return button;
}
