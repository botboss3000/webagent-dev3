// Attachments for the open session, ported from ui/chat/controls/composer-media.js: files picked
// with the composer's + button (a chat:attach-files event) upload at once and wait as chips above
// the composer, with the old preview-bar look; Send carries their ids and retires them.

import { encodeBytes } from '../../../ui/chat/controls/audio-capture.js';
import { inferMedia } from '../../../ui/chat/controls/composer-media.js';

const CSS = new URL('./attachments.css', import.meta.url).href;

/** Mounts staging for `sessionId` in `band` (the strip above the composer). */
export function mountAttachments({ surface, band, sessionId, client }) {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const bar = document.createElement('div');
  bar.className = 'chat-staged-files';
  bar.style.display = 'none';
  band.append(bar);
  let items = [];

  function paint() {
    bar.replaceChildren();
    for (const item of items) {
      const card = document.createElement('div');
      card.className = 'chat-preview-item';
      card.title = item.error ? `${item.file.name}: ${item.error}` : item.file.name;
      if (item.url) {
        const img = document.createElement('img');
        img.src = item.url;
        img.alt = item.file.name;
        card.append(img);
      } else {
        const ext = (item.file.name.split('.').pop() || 'file').slice(0, 4);
        card.append(Object.assign(document.createElement('span'), { className: 'chat-preview-ext', textContent: ext.toUpperCase() }));
      }
      if (item.pending) card.classList.add('is-pending');
      if (item.error) {
        const retry = Object.assign(document.createElement('button'), { type: 'button', className: 'chat-preview-retry', textContent: 'Retry' });
        retry.onclick = () => void upload(item);
        card.append(retry);
      }
      const remove = Object.assign(document.createElement('button'), { type: 'button', className: 'chat-preview-remove', textContent: '×' });
      remove.setAttribute('aria-label', 'Remove ' + item.file.name);
      remove.onclick = () => drop(item);
      card.append(remove);
      bar.append(card);
    }
    bar.style.display = items.length ? '' : 'none';
  }

  function drop(item) {
    items = items.filter((entry) => entry !== item);
    if (item.url) URL.revokeObjectURL(item.url);
    if (item.uploaded) void client.removeUpload(sessionId, item.id).catch(() => {});
    item.removed = true;
    paint();
  }

  async function upload(item) {
    if (item.pending || item.removed) return;
    item.pending = true;
    item.error = '';
    paint();
    try {
      const data = encodeBytes(new Uint8Array(await item.file.arrayBuffer()));
      await client.upload(sessionId, { client_upload_id: item.id, name: item.file.name, media_type: inferMedia(item.file), data });
      item.uploaded = true;
      if (item.removed) await client.removeUpload(sessionId, item.id);
    } catch (error) {
      item.error = error.message;
    } finally {
      item.pending = false;
      paint();
    }
  }

  const onFiles = (event) => {
    for (const file of event.detail?.files || []) {
      const media = inferMedia(file);
      const item = { id: crypto.randomUUID(), file, pending: false, uploaded: false, removed: false, error: '',
        url: media.startsWith('image/') && media !== 'image/svg+xml' ? URL.createObjectURL(file) : '' };
      items.push(item);
      void upload(item);
    }
    paint();
  };
  surface.addEventListener('chat:attach-files', onFiles);

  return {
    count: () => items.length,
    /** The uploaded ids to send; throws while an upload is unfinished or failed. */
    ids() {
      if (items.some((item) => item.pending || item.error || !item.uploaded)) throw Error('Finish or remove failed uploads before sending.');
      return items.map((item) => item.id);
    },
    /** Retires the sent files. */
    committed(ids) {
      for (const item of items.filter((entry) => ids.includes(entry.id))) if (item.url) URL.revokeObjectURL(item.url);
      items = items.filter((entry) => !ids.includes(entry.id));
      paint();
    },
    destroy() {
      surface.removeEventListener('chat:attach-files', onFiles);
      for (const item of items) if (item.url) URL.revokeObjectURL(item.url);
      bar.remove();
    },
  };
}
