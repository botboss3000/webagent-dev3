import { openChatImagePreview } from '../core/image-preview.js';

/* A message's files, as the old message view drew them: images as tiles that open full size,
   other files as named download links. Content is read with the session cookie. */
/* `resolveAsset` (a host without the cookie) turns a file's URL into one this page may show. */
export function appendAttachments(bubble, files, sessionId, resolveAsset = null) {
  if (!Array.isArray(files) || !files.length || !sessionId) return;
  const row = document.createElement('div');
  row.className = 'chat-attachments';
  for (const file of files) {
    // A file the agent made has an id without dashes (uploads.rs `publish_reply_file`).
    if (typeof file?.id !== 'string' || !/^[0-9a-f-]{32,36}$/i.test(file.id)) continue;
    const link = document.createElement('a');
    link.href = `/api/v3/sessions/${encodeURIComponent(sessionId)}/attachments/${encodeURIComponent(file.id)}/content`;
    link.target = '_blank';
    link.rel = 'noopener';
    const name = file.name || 'Attachment';
    const image = file.preview === true || /^image\//i.test(file.media_type || '') || /\.(?:png|jpe?g|gif|webp|avif|bmp|svg)$/i.test(name);
    if (image) {
      link.className = 'chat-attachment-image';
      link.title = name;
      const img = Object.assign(document.createElement('img'), { alt: name, loading: 'lazy', decoding: 'async' });
      if (!resolveAsset) img.src = link.href;
      link.append(img);
    } else {
      link.className = 'chat-attachment-file';
      link.textContent = name;
      link.download = name;
    }
    // An image tile opens the viewer, paged across this message's images; modified clicks keep the browser's behaviour.
    if (image) link.addEventListener('click', (event) => {
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      const img = link.querySelector('img');
      const src = img?.currentSrc || img?.getAttribute('src') || link.getAttribute('href');
      if (src) openChatImagePreview(src, name, link);
    });
    if (resolveAsset) {
      const url = link.href;
      link.removeAttribute('href');
      void resolveAsset(url).then((local) => {
        link.href = local;
        const img = link.querySelector('img');
        if (img) img.src = local;
      }).catch(() => { link.title = 'Reconnect to view this file'; });
    }
    row.append(link);
  }
  if (row.childElementCount) bubble.append(row);
}
