// The chat configurator's widget preview: the website widget's own launcher and floating window
// (chat/widget/window.js, as embed/loader.js builds them) over the configurator page, with the
// chat inside mounted on the sample conversation (preview.js) and everything painted from the
// draft: chat-widget.json's window (or side panel, when the agent uses that layout) and launcher, and
// the widget profile's chat files. No iframe and no embed descriptor: nothing leaves the page. The
// launcher's Close, the page's Close widget button, or leaving the configurator page removes it.

import { mountSample } from './preview.js';

const WINDOW_CSS = new URL('../widget/window.css', import.meta.url).href;
let current = null; // {launcher, shell, panel, bar, light, open}

/** Removes the widget preview. */
export function closeWidgetPreview() {
  if (!current) return;
  const { launcher, shell, panel, bar } = current;
  current = null;
  shell.destroy();
  launcher.destroy();
  panel.remove();
  bar.remove();
}

window.addEventListener('hashchange', () => setTimeout(() => {
  if (current && !document.querySelector('[data-chat-configurator]')?.getClientRects().length) closeWidgetPreview();
}, 0));

/** Shows (or redraws with a new draft) the widget launcher and window over the page. */
export async function openWidgetPreview({ agentId, meta = null, docs }) {
  const { createFloatingChat, createChatLauncher, makeRoom, themedProfile, withPanelClose } = await import('../widget/window.js');
  if (!document.querySelector(`link[href="${WINDOW_CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: WINDOW_CSS }));
  const wasOpen = current?.open === true;
  closeWidgetPreview();
  const light = document.body.classList.contains('light-mode');
  const profile = themedProfile(docs('widget')['chat-widget.json'] || {}, light);
  const sidePanel = profile.layout === 'panel';
  const panel = Object.assign(document.createElement('div'), { className: 'chat-preview-widget' });
  document.body.append(panel);
  const shell = createFloatingChat({
    panel, profile, embedded: true, storageKey: 'webagent.widget.preview.geometry', sidePanel,
    onLayout: (state) => makeRoom(state.open && state.panel && state.pushes ? state : null),
    onMinimize: () => { current.open = false; launcher.show('minimized'); },
    onClose: () => { current.open = false; launcher.show('closed'); },
  });
  const show = () => { shell.open(); launcher.hide(); current.open = true; };
  const launcher = createChatLauncher({
    profile, agent: meta, storageKey: 'webagent.widget.preview.draft',
    onOpen: show,
    onAction: async (type) => { if (type === 'close_all') shell.close(); else show(); },
    // The sample has nothing to send to: opening the window is the whole answer.
    onSend: async () => show(),
  });
  document.body.append(launcher.element);
  // A plain button to end the preview, since the launcher stays on the page while it is closed.
  const bar = Object.assign(document.createElement('button'), { type: 'button', className: 'ac-btn chat-preview-widget-close', textContent: 'Close widget preview' });
  bar.style.cssText = 'position:fixed;left:16px;bottom:16px;z-index:2147483002';
  bar.addEventListener('click', closeWidgetPreview);
  document.body.append(bar);
  current = { launcher, shell, panel, bar, light, open: false };
  await mountSample(panel, 'widget', { agentId, meta, docs: (name) => (sidePanel && name === 'widget' ? withPanelClose(docs(name)) : docs(name)) });
  if (wasOpen) show();
  return true;
}

/** Whether the widget preview is on the page (the configurator redraws it on each edit). */
export const widgetPreviewOpen = () => Boolean(current);
