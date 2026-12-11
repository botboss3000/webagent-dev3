// Chat configurator row in Chat options. The look itself is edited on its own page (Agents →
// the agent → Identity → Chat configurator), which shows a sample conversation in this chat panel
// (chat/preview). In that preview the row becomes "Back to settings" plus "Show a panel", which
// puts one pop-up card (approval, credential, question, …) on the sample; in a real chat it opens
// the configurator page. Shown only to someone who can manage the chat's agent.

import { icon } from '../../../components/icon/icon.js';
import { api } from '../../../shell/api.js';
import { optionList, optionRow } from '../chat-options/panel.js';
import { PANELS } from '../../preview/sample.js';

/** The configurator page's address inside the app for one agent. */
export function configuratorUrl(agentId) {
  const url = new URL(location.href);
  url.searchParams.set('identitySection', 'chat-configurator');
  url.searchParams.delete('main');
  url.hash = '#/agents/' + encodeURIComponent(agentId) + '/identity';
  return url.href;
}

// Moves inside the app without a reload, as the shell's own links do.
function go(href) {
  const oldURL = location.href;
  history.pushState(null, '', href);
  window.dispatchEvent(new HashChangeEvent('hashchange', { oldURL, newURL: location.href }));
}

// The chevron turned to point back.
const backGlyph = () => icon('chevron', 18).replace('<svg', '<svg style="transform:scaleX(-1)"');

/** The Chat options rows; none for someone who cannot manage the open chat's agent. */
export async function panelItem(context) {
  const mount = context.surface?.closest('[data-chat-mount]') || document.querySelector('[data-chat-mount]');
  if (mount?.dataset.chatPreview) {
    const preview = await import('../../preview/preview.js');
    const shown = PANELS.find(([id]) => id === preview.shownPanel());
    return [
      optionRow({
        glyph: backGlyph(),
        label: 'Back to settings',
        onClick: () => {
          context.close();
          // A phone switches back to the page the chat came from (the configurator), with the
          // edge swipe's slide; beside a desktop column the settings are already on screen.
          if (!window.matchMedia('(max-width: 800px)').matches) return;
          void import('../../../components/drawer-swipe/drawer-swipe.js').then(({ slidePage }) =>
            slidePage(document.getElementById('page-body'), 'left', () => document.dispatchEvent(new CustomEvent('shell:chat'))));
        },
      }),
      optionRow({
        glyph: icon('layers', 18),
        label: 'Show a panel',
        value: shown ? shown[1] : 'None',
        chevron: true,
        onClick: () => context.push('Show a panel', optionList(
          [['', 'None'], ...PANELS].map(([id, name]) => ({ id, name, selected: preview.shownPanel() === id })),
          (choice) => { context.close(); void preview.showPanel(choice.id); },
        )),
      }),
    ];
  }
  const agentId = mount?.dataset.chatAgent || 'shared_default';
  // The overlay answers only someone who can manage the agent (404 otherwise).
  const doc = await api(`/agents/${encodeURIComponent(agentId)}/chat-config/web`).catch(() => null);
  if (!doc) return null;
  return optionRow({
    glyph: icon('layers', 18),
    label: 'Chat configurator',
    chevron: true,
    onClick: () => { context.close(); go(configuratorUrl(agentId)); },
  });
}
