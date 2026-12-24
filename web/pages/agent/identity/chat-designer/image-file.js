'use strict';

// A picked image file, made ready for the agent's images (POST /agents/{id}/chat-images).

const drawn = (canvas, type, quality) => new Promise(resolve => canvas.toBlob(resolve, type, quality));

/* A photo or picture redrawn no larger than the limit's longest side. Redrawing also drops what a
   phone writes into a photo, such as where it was taken. A file this browser cannot draw goes as it
   is: the server says why it is refused. */
async function redrawn(file, {max_edge_px: edge = 2560, webp_quality: quality = 0.82}) {
  const bitmap = await createImageBitmap(file).catch(() => null);
  if (!bitmap) return file;
  const scale = Math.min(1, edge / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  const photo = file.type === 'image/jpeg';
  let copy = await drawn(canvas, 'image/webp', quality);
  // Safari writes no WebP and answers with a PNG, which is far too large for a photo.
  if (copy?.type !== 'image/webp' && photo) copy = await drawn(canvas, 'image/jpeg', quality);
  const smaller = copy && (scale < 1 || photo || copy.size < file.size);
  return smaller ? copy : file;
}

/** The file's bytes in base64. */
export async function base64Of(blob) {
  const url = await new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.addEventListener('load', () => resolve(reader.result));
    reader.addEventListener('error', () => reject(Error('This file could not be read.')));
    reader.readAsDataURL(blob);
  });
  return url.slice(url.indexOf(',') + 1);
}

/** A picked file as the `data` the server takes. SVG drawings and GIFs (which may move) stay as they are. */
export async function imageData(file, limits = {}) {
  return base64Of(/^image\/(svg\+xml|gif)$/.test(file.type) ? file : await redrawn(file, limits));
}
