// Browser: the one Chat options row for the chat's browser. It shows the tabs of the Browser page this
// chat has here (web/chat/browser/card.js) as pictures; a press opens one in the chat. When the agent's
// owner set Browser Control to "Both" it also picks which browser the tools drive. The server decides and checks
// everything (PUT /sessions/{id}/browser); the row only shows the chat's browser, who chose it
// and the agent's reason, and offers the person's choice, which outranks the agent's.

import { icon } from '../../../components/icon/icon.js';
import { optionList, optionRow } from '../chat-options/panel.js';
import { door } from '../../../pages/agent/browser/door.js';
import { tabPictures } from '../../browser/pictures.js';
import { choices, ownReadiness, summary } from './choices.js';

const INSTALL = '/web/browser-extension/install.html';

export async function panelItem(context) {
  const state = await context.state().catch(() => null);
  // The choice is for the person's app: a website's chat may not change it.
  const browser = context.client?.browser && !door().website && state?.browser?.chosen_by !== 'away' ? state?.browser : null;
  const mine = context.surface?.chatBrowser;
  const tabs = await mine?.tabs().catch(() => []) ?? [];
  if (!browser && !tabs.length) return null;
  return optionRow({
    glyph: icon('monitor', 18),
    label: 'Browser',
    value: browser ? summary(browser) : `${tabs.length} ${tabs.length === 1 ? 'tab' : 'tabs'}`,
    chevron: true,
    onClick: () => {
      const view = document.createElement('div');
      if (tabs.length) view.append(tabPictures(tabs, (tab) => { context.close(); mine.open(tab.id); }, mine.tabs(true)));
      const list = browser && optionList(choices(browser), async (choice) => {
        try {
          await context.client.browser(context.session, { browser: choice.id });
        } catch (error) {
          context.note(error.message);
          context.invalidate();
          return context.back();
        }
        context.invalidate();
        // Own with no linked browser online: explain how to install, never switch to the server.
        // Only a list that was really read says the browser is missing; an unread one just goes back.
        const list = choice.id === 'own' ? await context.client.browserDevices?.().catch(() => null) : null;
        const ready = Array.isArray(list?.devices) ? ownReadiness(list.devices) : null;
        if (!ready) return context.back();
        const page = document.createElement('div');
        page.className = 'chat-options-note';
        const text = document.createElement('p');
        text.textContent = ready.text;
        page.append(text);
        if (ready.state === 'not_linked') {
          const link = document.createElement('a');
          link.href = INSTALL; link.target = '_blank'; link.rel = 'noopener';
          link.textContent = 'How to install the browser extension';
          page.append(link);
        }
        context.push('Own browser', page);
      });
      if (list) view.append(list);
      context.push('Browser', view);
    },
  });
}
