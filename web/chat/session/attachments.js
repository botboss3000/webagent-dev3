// Attachments for the open session, ported from web/chat/controls/composer-media.js: files picked
// with the composer's + button (a chat:attach-files event) upload at once and wait as chips inside
// the composer bar, above its controls, with the old preview-bar look; Send carries their ids and retires them.

import { holds } from '../core/held.js';
import { encodeBytes } from '../controls/audio-capture.js';
import { allowedFile, inferMedia } from '../controls/composer-media.js';
import { openChatImageGallery } from '../core/image-preview.js';

// The most bytes one upload can carry: Chrome's longest string, less the base64 growth of a third.
const BROWSER_MB = 380;
/** Why `file` cannot be uploaded, or ''. The server enforces the limit; this saves sending the file for nothing. */
async function tooLarge(file, sessionId, client) {
  const mb = file.size / (1024 * 1024);
  if (mb <= 1) return '';
  const state = await client.controls?.(sessionId).catch(() => null);
  const limit = state?.composer?.attachment_limits?.max_file_size_mb;
  if (limit && mb > limit) return `larger than the ${limit} MB limit for one file.`;
  return mb > BROWSER_MB ? `larger than the ${BROWSER_MB} MB this browser can send.` : '';
}

const CSS = new URL('./attachments.css', import.meta.url).href;

/** Mounts staging for `sessionId` inside the bar of `composer`, so the bar grows to hold the files. */
export function mountAttachments({ surface, composer, sessionId, client, note = () => {} }) {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const bar = document.createElement('div');
  bar.className = 'chat-staged-files';
  bar.style.display = 'none';
  // The composer rebuilds its bar on each layout change, so the row moves back to the top of the new bar.
  const place = () => {
    const host = composer.querySelector('.composer-surface');
    if (host && host.firstElementChild !== bar) host.prepend(bar);
  };
  const follow = new MutationObserver(place);
  follow.observe(composer, { childList: true, subtree: true });
  place();
  let items = [];
  const LEAVE_MS = 360;
  bar.addEventListener('animationend', (event) => { if (event.target === bar) bar.classList.remove('is-opening'); });

  function paint() {
    const opening = bar.childElementCount === 0 && items.length > 0;
    bar.classList.remove('is-closing');
    bar.replaceChildren();
    for (const item of items) {
      const card = document.createElement('div');
      card.className = 'chat-preview-item';
      // A file pops in until its pop has played once; repaints after that keep it still.
      if (!item.shown) {
        card.classList.add('is-new');
        card.addEventListener('animationend', () => { item.shown = true; }, { once: true });
      }
      card.title = item.error ? `${item.file.name}: ${item.error}` : item.file.name;
      if (item.url) {
        // The tile opens the full-size viewer, paged across the staged images.
        const open = Object.assign(document.createElement('button'), { type: 'button', className: 'chat-preview-open', title: item.file.name });
        open.setAttribute('aria-label', 'Preview ' + item.file.name);
        open.append(Object.assign(document.createElement('img'), { src: item.url, alt: '', decoding: 'async' }));
        open.onclick = () => {
          const shown = items.filter((entry) => entry.url);
          openChatImageGallery(shown.map((entry) => ({ src: entry.url, label: entry.file.name })), shown.indexOf(item), open);
        };
        card.append(open);
      } else {
        const ext = (item.file.name.split('.').pop() || 'file').slice(0, 4);
        card.append(Object.assign(document.createElement('span'), { className: 'chat-preview-ext', textContent: ext.toUpperCase() }));
      }
      if (item.pending) card.classList.add('is-pending');
      if (item.error) card.classList.add('is-error');
      if (item.error) {
        const retry = Object.assign(document.createElement('button'), { type: 'button', className: 'chat-preview-retry', textContent: 'Retry' });
        retry.onclick = () => void upload(item);
        card.append(retry);
      }
      const remove = Object.assign(document.createElement('button'), { type: 'button', className: 'chat-preview-remove', textContent: '×' });
      remove.setAttribute('aria-label', 'Remove ' + item.file.name);
      remove.onclick = () => drop(item);
      card.append(remove);
      item.card = card;
      bar.append(card);
    }
    bar.style.display = items.length ? '' : 'none';
    // The row grows the composer up when the first file arrives (attachments.css).
    if (opening) bar.classList.add('is-opening');
  }

  function drop(item) {
    items = items.filter((entry) => entry !== item);
    if (item.url) URL.revokeObjectURL(item.url);
    if (item.uploaded) void client.removeUpload(sessionId, item.id).catch(() => {});
    item.removed = true;
    // The thumbnail shrinks out first, and the last one also closes the row so the composer
    // shrinks down (attachments.css); then the row repaints without it.
    if (matchMedia('(prefers-reduced-motion: reduce)').matches || !item.card?.isConnected) { paint(); return; }
    item.card.classList.add('is-leaving');
    if (!items.length) bar.classList.add('is-closing');
    setTimeout(paint, LEAVE_MS);
  }

  async function upload(item) {
    if (item.pending || item.removed) return;
    item.pending = true;
    item.error = '';
    paint();
    try {
      const refusal = await tooLarge(item.file, sessionId, client);
      if (item.removed) return;
      if (refusal) { note(item.file.name + ': ' + refusal); drop(item); return; }
      const data = encodeBytes(new Uint8Array(await item.file.arrayBuffer()));
      const info = await client.upload(sessionId, { client_upload_id: item.id, name: item.file.name, media_type: inferMedia(item.file), data });
      item.uploaded = true;
      if (item.removed) { await client.removeUpload(sessionId, item.id); return; }
      // As in the old composer, an image gets its text description so a model without vision can read it.
      if (info?.preview && client.describeUpload) await client.describeUpload(sessionId, item.id).catch((error) => note(item.file.name + ': ' + error.message));
    } catch (error) {
      item.error = error.message;
      note(item.file.name + ': ' + error.message);
    } finally {
      item.pending = false;
      paint();
    }
  }

  function add(files) {
    for (const file of files) {
      if (!allowedFile(file) || !file.size) { note(file.name + ': unsupported type or empty file.'); continue; }
      const media = inferMedia(file);
      const item = { id: crypto.randomUUID(), file, pending: false, uploaded: false, removed: false, error: '',
        url: media.startsWith('image/') && media !== 'image/svg+xml' ? URL.createObjectURL(file) : '' };
      items.push(item);
      void upload(item);
    }
    paint();
  }
  const onFiles = (event) => add(event.detail?.files || []);
  // Paste and drop stage files like the old composer; text paste and plain drags are left alone.
  // Some browsers list a pasted image only among the clipboard items, with an empty file list.
  const onPaste = (event) => {
    if (!may()) return;
    const data = event.clipboardData;
    let files = [...(data?.files || [])];
    if (!files.length) files = [...(data?.items || [])].filter((item) => item.kind === 'file').map((item) => item.getAsFile()).filter(Boolean);
    if (files.length) { event.preventDefault(); add(files); }
  };
  // Attaching taken from this level: a pasted or dropped file is left alone.
  const may = () => holds(surface, 'chat.attach');
  const hasFiles = (event) => may() && event.dataTransfer?.types?.includes('Files');
  const onDragOver = (event) => { if (hasFiles(event)) { event.preventDefault(); surface.classList.add('is-dragover'); } };
  const onDragLeave = (event) => { if (!surface.contains(event.relatedTarget)) surface.classList.remove('is-dragover'); };
  const onDrop = (event) => {
    surface.classList.remove('is-dragover');
    if (may() && event.dataTransfer?.files?.length) { event.preventDefault(); add([...event.dataTransfer.files]); }
  };
  surface.addEventListener('chat:attach-files', onFiles);
  surface.addEventListener('paste', onPaste);
  surface.addEventListener('dragover', onDragOver);
  surface.addEventListener('dragleave', onDragLeave);
  surface.addEventListener('drop', onDrop);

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
      surface.removeEventListener('paste', onPaste);
      surface.removeEventListener('dragover', onDragOver);
      surface.removeEventListener('dragleave', onDragLeave);
      surface.removeEventListener('drop', onDrop);
      for (const item of items) if (item.url) URL.revokeObjectURL(item.url);
      follow.disconnect();
      bar.remove();
    },
  };
}
