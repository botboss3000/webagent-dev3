// The browser opened inside a chat (docs/browser-page.md, "In the chat"): it covers the conversation, and the
// message box stays below it. The browser itself is the one of the Browser page (web/pages/agent/browser/page.js).
import { icon } from '../../components/icon/icon.js';
import { backAnswered, backSettled, pushBackHandler } from '../../shell/history-back.js';
import { door } from '../../pages/agent/browser/door.js';
import { addStyles } from './pictures.js';

/** Up to this width the chat is too narrow for Point's box beside an element; below this height every line counts. */
const NARROW = 800;
const SHORT = 480;

function iconButton(name, label, run) {
  const button = Object.assign(document.createElement('button'), { type: 'button', className: 'btn btn-icon btn-quiet', title: label, innerHTML: icon(name, 18) });
  button.setAttribute('aria-label', label);
  button.addEventListener('click', run);
  return button;
}

/**
 * Opens it over `surface` at `tab` (a tab's number) or `link` ({ url, chat, tab }). `toPage`, when there is one, leads to
 * the Browser page. Returns { element, show({ tab, link }), close() }; `onClose` hears every end.
 */
export function openStage({ surface, agentId, userId, tab, link, toPage, onClose }) {
  addStyles();
  const element = Object.assign(document.createElement('section'), { className: 'chat-browser-stage' });
  element.setAttribute('role', 'dialog');
  element.setAttribute('aria-label', 'Browser');
  const head = Object.assign(document.createElement('div'), { className: 'chat-browser-head' });
  const body = Object.assign(document.createElement('div'), { className: 'chat-browser-body' });
  const card = surface.querySelector('.chat-surface') ?? surface; // the chat's box, in the element it is mounted on
  const before = document.activeElement;
  let release = null;
  let closed = false;
  let page = null;

  function close() {
    if (closed) return;
    closed = true;
    room.disconnect();
    page?.leaveChat(body);
    const focused = element.contains(document.activeElement);
    element.remove();
    const back = release;
    release = null;
    back?.();
    if (focused && before?.isConnected) before.focus({ preventScroll: true });
    onClose();
  }

  head.append(Object.assign(document.createElement('span'), { className: 'chat-browser-name', textContent: 'Browser' }));
  if (toPage) head.append(iconButton('expand', 'Open the Browser page', async () => { close(); await backSettled(); toPage(); }));
  const shut = iconButton('close', 'Close the browser', close);
  head.append(shut);
  element.append(head, body);
  // What is pasted on a website is not for the chat around it.
  body.addEventListener('paste', (event) => event.stopPropagation());

  // The message box grows and moves with what is typed and with a phone's keyboard.
  const composer = surface.querySelector('#composer');
  // On a website the frame around the chat grows while a menu is open; only the chat's own box tells its size.
  const phone = window.matchMedia(`(max-width: ${NARROW}px)`);
  const fit = () => {
    element.toggleAttribute('data-narrow', door().website ? card.clientWidth <= NARROW : phone.matches);
    element.toggleAttribute('data-short', !toPage && card.clientHeight < SHORT); // only a website's chat, which has one button here
    const box = composer?.getBoundingClientRect();
    element.style.bottom = box?.height ? `${Math.max(0, Math.round(card.getBoundingClientRect().bottom - box.top))}px` : '0px';
  };
  const room = new ResizeObserver(fit);
  room.observe(card);
  if (composer) room.observe(composer);
  fit();
  card.append(element);
  shut.focus({ preventScroll: true });

  // A phone's back press closes it. Chat options, which may have led here, drops its own entry first.
  void backSettled().then(() => {
    if (!closed && backAnswered()) release = pushBackHandler(() => { release = null; close(); return true; });
  });

  async function show(what) {
    try {
      page = await import('../../pages/agent/browser/page.js');
      if (closed) return;
      if (!await page.showInChat(body, { agentId, userId, ...what, lost: close })) close();
    } catch (error) {
      if (!closed) body.replaceChildren(Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The browser could not open: ' + error.message }));
    }
  }
  void show({ tab, link });
  return { element, show, close };
}
