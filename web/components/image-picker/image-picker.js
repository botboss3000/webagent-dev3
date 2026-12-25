// A picture setting: the picture it has now (one, or one for each theme) and, once pressed, the agent's
// images to pick from, with an upload. Used by the Chat designer's options and the agent's avatar.
import {isPair} from '../appearance-rows/appearance-model.js';
import {requestTouchVibration} from '../vibrate/vibrate.js';
import {imageData} from './image-file.js';

const CSS = new URL('./image-picker.css', import.meta.url).href;
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const button = (label, onPress, className = 'ac-btn ac-btn-sm') => {
  const element = Object.assign(node('button', className, label), {type: 'button'});
  element.style.webkitTapHighlightColor = 'transparent';
  element.addEventListener('click', event => { requestTouchVibration(event); onPress(); });
  return element;
};

/** One agent's images (/agents/{id}/chat-images), read when a picker first opens and shared by its pickers. */
export function imageLibrary(request, agentId) {
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-images';
  let limits = {};
  const library = {
    images: null, // [{id, src, in_use}]
    async load() {
      if (library.images) return;
      const [listed, read] = await Promise.all([request(path),
        fetch('/config/web/chat-images.json', {cache: 'no-store'}).then(response => response.json()).catch(() => ({}))]);
      limits = read;
      library.images = listed.images;
    },
    async add(file) {
      const saved = await request(path, 'POST', {data: await imageData(file, limits)});
      library.images.unshift(saved);
      return saved;
    },
    async remove(image) {
      await request(path + '/' + image.id, 'DELETE');
      library.images = library.images.filter(item => item !== image);
    },
  };
  return library;
}

export const imageThumb = src => (src ? Object.assign(node('img', 'cd-image-thumb'), {loading: 'lazy', decoding: 'async', alt: '', src})
  : node('span', 'cd-image-thumb'));

/** `value` is a link, a {light, dark} pair (with `themes`) or nothing; `onPick` gets the new one, undefined for none; its failure is shown.
 *  `used(src)` tells whether something not saved yet shows an image, so it cannot be deleted.
 *  `make()` answers what "Make with AI" does, or nothing where there is no Designer; read each time the images open. */
export function imagePicker({library, value, name, choose = 'Choose image…', themes = false, onPick, used = () => false, make = () => null}) {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href: CSS}));
  const pair = isPair(value);
  const linkOf = side => (pair ? value[side] : typeof value === 'string' ? value : '') || '';
  const put = async (side, link) => {
    const next = pair ? {light: linkOf('light'), dark: linkOf('dark'), [side]: link} : link;
    try { await onPick((pair ? next.light || next.dark : next) ? next : undefined); } catch (failure) { note.textContent = failure.message; }
  };
  const wrap = node('div', 'cd-image');
  const now = node('div', 'cd-image-now');
  const picker = node('div', 'cd-image-picker');
  picker.hidden = true;
  const note = node('p', 'ac-hint cd-image-note');
  note.setAttribute('role', 'status');
  const tiles = (pair ? ['light', 'dark'] : ['']).map(side => {
    const link = linkOf(side);
    const theme = side === 'light' ? 'Light' : side === 'dark' ? 'Dark' : '';
    const tile = button('', async () => {
      const opening = tile.getAttribute('aria-expanded') !== 'true';
      for (const other of tiles) other.setAttribute('aria-expanded', String(opening && other === tile));
      picker.hidden = !opening;
      if (!opening) return;
      note.textContent = library.images ? '' : 'Loading images…';
      try { await library.load(); drawPicker(side); } catch (failure) { note.textContent = failure.message; }
    }, 'cd-image-tile');
    tile.append(imageThumb(link), node('span', '', (theme ? theme + ': ' : '') + (link ? 'Change…' : choose)));
    tile.setAttribute('aria-label', name + (theme ? ', ' + theme.toLowerCase() + ' theme' : '') + ': ' + (link ? 'change' : 'choose an image'));
    tile.setAttribute('aria-expanded', 'false');
    return tile;
  });
  now.append(...tiles);
  if (themes && (pair || linkOf(''))) {
    const label = node('label', 'cd-image-themes');
    const box = node('input');
    box.type = 'checkbox';
    box.checked = pair;
    box.addEventListener('change', () => onPick(box.checked ? {light: linkOf(''), dark: linkOf('')} : linkOf('light') || linkOf('dark')));
    label.append(box, node('span', '', 'Another image in the dark theme'));
    now.append(label);
  }
  function drawPicker(side) {
    const current = linkOf(side);
    const file = node('input');
    Object.assign(file, {type: 'file', hidden: true, accept: 'image/png,image/jpeg,image/webp,image/gif,image/avif,image/svg+xml'});
    file.setAttribute('aria-label', name + ': image file');
    const upload = button('Upload…', () => file.click(), 'ac-btn ac-btn-sm cd-image-upload');
    file.addEventListener('change', async () => {
      const [picked] = file.files;
      if (!picked) return;
      upload.disabled = true;
      note.textContent = 'Uploading ' + picked.name + '…';
      try {
        put(side, (await library.add(picked)).src);
      } catch (failure) {
        note.textContent = failure.message;
        upload.disabled = false;
        file.value = '';
      }
    });
    const items = [upload, file];
    const makeOne = make();
    if (makeOne) items.push(button('Make with AI', makeOne, 'ac-btn ac-btn-sm cd-image-make'));
    if (current) items.push(button('No image', () => put(side, ''), 'ac-btn ac-btn-sm'));
    library.images.forEach((image, index) => {
      const cell = node('span', 'cd-image-cell');
      const pick = button('', () => put(side, image.src), 'cd-image-pick');
      pick.append(imageThumb(image.src));
      pick.setAttribute('aria-label', 'Image ' + (index + 1));
      pick.setAttribute('aria-pressed', String(image.src === current));
      cell.append(pick);
      // Only an image no look shows can go; the first press asks, the second deletes.
      if (!image.in_use && !used(image.src)) {
        const drop = button('×', async () => {
          if (drop.dataset.sure === undefined) { drop.dataset.sure = ''; drop.textContent = 'Delete?'; return; }
          try {
            await library.remove(image);
            drawPicker(side);
          } catch (failure) { note.textContent = failure.message; }
        }, 'cd-image-drop');
        drop.setAttribute('aria-label', 'Delete image ' + (index + 1));
        cell.append(drop);
      }
      items.push(cell);
    });
    picker.replaceChildren(...items);
    note.textContent = 'Anyone who can open this agent’s chat or website widget can see these images.';
  }
  wrap.append(now, picker, note);
  return wrap;
}
