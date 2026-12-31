// New agent, moved from legacy main-panel/agents/pages/create/ (the old shell imports
// create-page.js from here). A created agent opens on the page it needs next.

import { api } from '../../shell/api.js';
import { mountPageAssets } from '../../shell/page-assets.js';
import { renderCreateAgent } from './create-page.js';

export const meta = { title: 'New agent', wide: true };

export function render(host) {
  // The old page's CSS expects #tab-agents > #create-agent-page around the form.
  const outer = document.createElement('div');
  outer.id = 'tab-agents';
  const frame = document.createElement('div');
  frame.id = 'create-agent-page';
  outer.append(frame);
  host.append(outer);
  void mountPageAssets(frame, import.meta.url, {
    css: ['../shared/agents.css', '../../components/config-rows/config-rows.css', '../../components/config-controls/config-controls.css'],
  });
  renderCreateAgent(frame, api, {
    onCreated: (created) => {
      // The shell and every agent list update from this event, so the app keeps running.
      window.dispatchEvent(new CustomEvent('v3:agents-changed', { detail: { agent: created } }));
      window.location.hash = `#/agents/${encodeURIComponent(created.id)}/agent-models`;
    },
  });
}
