// Browser: the Chat options row that picks which browser this chat's Browser Control tools drive,
// shown only when the agent's owner set Browser Control to "Both". The server decides and checks
// everything (PUT /sessions/{id}/browser); the row only shows the chat's browser, who chose it
// and the agent's reason, and offers the person's choice, which outranks the agent's.

import { icon } from '../../../components/icon/icon.js';
import { optionList, optionRow } from '../chat-options/panel.js';
import { choices, ownReadiness, summary } from './choices.js';

const INSTALL = '/web/browser-extension/install.html';

export async function panelItem(context) {
  const state = await context.state().catch(() => null);
  const browser = state?.browser;
  if (!browser || !context.client?.browser) return null;
  return optionRow({
    glyph: icon('monitor', 18),
    label: 'Browser',
    value: summary(browser),
    chevron: true,
    onClick: () => {
      const list = optionList(choices(browser), async (choice) => {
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
      context.push('Browser', list);
    },
  });
}
