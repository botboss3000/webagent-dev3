// New agent, moved from ui/main-panel/agents/pages/create/ (the old shell imports
// create-page.js from here). A created agent opens on the page it needs next.

import { api } from '../../shell/api.js';
import { mountPageAssets } from '../../shell/page-assets.js';
import { renderCreateAgent } from './create-page.js';

export const meta = { title: 'New agent' };

export function render(host) {
  const frame = document.createElement('div');
  host.append(frame);
  void mountPageAssets(frame, import.meta.url, {
    css: ['../agent/agents.css', '../../ui-components/shared/config-rows/config-rows.css', '../../ui-components/shared/controls/controls.css'],
  });
  renderCreateAgent(frame, api, {
    onCreated: (created) => {
      window.location.hash = `#/agents/${encodeURIComponent(created.id)}/${created.assignment_required ? 'agent-models' : 'identity'}`;
      // The sidebar lists agents from start-up, so it reads them again.
      window.location.reload();
    },
  });
}
