// A tab of the browser as a small picture, for the card and the Chat options row (docs/browser-page.md,
// "In the chat"). Titles come from websites: they are only ever set as text.
import { icon } from '../../components/icon/icon.js';
import { siteOf } from './place.js';

const CSS = new URL('./chat-browser.css', import.meta.url).href;
export function addStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

const node = (tag, className, text = '') => Object.assign(document.createElement(tag), { className, textContent: text });

/** The picture of a tab, or a globe where there is none. */
export function pictureBox(picture) {
  const box = node('span', 'chat-browser-picture');
  if (/^data:image\/jpeg;base64,/.test(picture || '')) box.append(Object.assign(document.createElement('img'), { src: picture, alt: '' }));
  else box.innerHTML = icon('globe', 22);
  return box;
}

/** One button for each tab; `pick(tab)` hears a press. `fresh`, a promise of the tabs again, brings newer pictures. */
export function tabPictures(tabs, pick, fresh) {
  addStyles();
  const list = node('div', 'chat-browser-tabs');
  for (const tab of tabs) {
    const button = Object.assign(node('button', 'chat-browser-tab'), { type: 'button' });
    button.dataset.press = 'wide';
    button.append(pictureBox(tab.picture), node('span', 'chat-browser-title', tab.title || siteOf(tab.url)), node('span', 'chat-browser-hint', siteOf(tab.url)));
    button.addEventListener('click', () => pick(tab));
    list.append(button);
  }
  void fresh?.then((again) => tabs.forEach((tab, at) => {
    const now = again.find((item) => item.id === tab.id);
    if (now && now.picture !== tab.picture) list.children[at].firstChild.replaceWith(pictureBox(now.picture));
  })).catch(() => { /* the kept ones stay */ });
  return list;
}
