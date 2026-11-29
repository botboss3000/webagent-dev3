// Paste image: reads an image from the clipboard and hands it to the open session as a bubbling
// chat:attach-files event, like the + button. Phone keyboards cannot paste images into the
// field, so this asks the browser for the clipboard directly. Left out where it cannot.

import { icon } from '../../../components/icon/icon.js';

const EXTENSIONS = { 'image/png': 'png', 'image/jpeg': 'jpg', 'image/webp': 'webp', 'image/gif': 'gif' };

/** The clipboard's images as files; throws when the browser refuses to read it. */
async function clipboardImages() {
  const files = [];
  for (const item of await navigator.clipboard.read()) {
    const type = item.types.find((entry) => entry.startsWith('image/'));
    if (!type) continue;
    const blob = await item.getType(type);
    files.push(new File([blob], `pasted-image-${files.length + 1}.${EXTENSIONS[type] || 'png'}`, { type }));
  }
  return files;
}

export function create() {
  if (!navigator.clipboard?.read) return null;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-paste';
  button.setAttribute('aria-label', 'Paste image');
  button.title = 'Paste image';
  button.innerHTML = icon('clipboard', 18);

  button.addEventListener('click', async () => {
    const detail = { files: [] };
    try {
      detail.files = await clipboardImages();
      if (!detail.files.length) detail.notice = 'No image on the clipboard. Copy an image first.';
    } catch {
      detail.notice = 'The browser did not allow reading the clipboard.';
    }
    button.dispatchEvent(new CustomEvent('chat:attach-files', { bubbles: true, detail }));
  });

  return button;
}
