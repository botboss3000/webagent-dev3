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

/** The Chat configurator row of a real chat; `open` opens the configurator page. */
export function configuratorRow(open) {
  return optionRow({
    glyph: icon('layers', 18),
    label: 'Chat configurator',
    chevron: true,
    onClick: open,
  });
}

/** The sample chat's rows: Back to settings, and Show a panel naming the panel it shows. */
export function previewRows(shown, { onBack = () => {}, onShow = () => {} } = {}) {
  const named = PANELS.find(([id]) => id === shown);
  return [
    optionRow({
      glyph: backGlyph(),
      label: 'Back to settings',
      onClick: onBack,
    }),
    optionRow({
      glyph: icon('layers', 18),
      label: 'Show a panel',
      value: named ? named[1] : 'None',
      chevron: true,
      onClick: onShow,
    }),
  ];
}

/** The panel list Show a panel opens, with the shown panel ticked; `onPick` gets the chosen id. */
export function panelList(shown, onPick) {
  const choices = [['', 'None'], ...PANELS].map(([id, name]) => ({ id, name, selected: shown === id }));
  return optionList(choices, (choice) => onPick(choice.id));
}

/** The Chat options rows; none for someone who cannot manage the open chat's agent. */
export async function panelItem(context) {
  const mount = context.surface?.closest('[data-chat-mount]') || document.querySelector('[data-chat-mount]');
  if (mount?.dataset.chatPreview) {
    const preview = await import('../../preview/preview.js');
    const shown = preview.shownPanel();
    return previewRows(shown, {
      onBack: () => {
        context.close();
        // A phone switches back to the page the chat came from (the configurator), and the
        // shell slides the two views; beside a desktop column the settings are already on screen.
        if (!window.matchMedia('(max-width: 800px)').matches) return;
        document.dispatchEvent(new CustomEvent('shell:chat'));
      },
      onShow: () => context.push('Show a panel', panelList(shown, (id) => { context.close(); void preview.showPanel(id); })),
    });
  }
  const agentId = mount?.dataset.chatAgent || 'shared_default';
  // The overlay answers only someone who can manage the agent (404 otherwise).
  const doc = await api(`/agents/${encodeURIComponent(agentId)}/chat-config/web`).catch(() => null);
  if (!doc) return null;
  return configuratorRow(() => { context.close(); go(configuratorUrl(agentId)); });
}
