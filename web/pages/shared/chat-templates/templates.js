// Chat style templates (web/pages/new-agent/templates/index.json): each holds a saved agent's `web` chat
// overlay (docs/agent-chat-templates.md). Shared by the Create agent page and the Chat Designer. The JSON
// files stay in new-agent/templates/, where the server's template test reads them.
// "none" and "default" both mean an empty overlay: the agent follows the app's JSON configuration.
import { brand } from '../../../shared-assets/brand/brand.js';
import {pickStyle} from '../../agent/chat-designer/arrangement.js';
const templatesUrl = new URL('../../new-agent/templates/', import.meta.url);
export const builtInTemplates = [['none', 'No template'], ['default', `${brand.name} default`]];

/** [id, label] pairs of the saved templates, in index order. */
export async function loadTemplates() {
  const response = await fetch(new URL('index.json', templatesUrl));
  if (!response.ok) throw Error('Templates unavailable');
  return (await response.json()).templates.map(t => [t.id, t.name + ' — ' + t.description]);
}

/** Every saved template whole, for the Chat Designer: {id, name, description, overlay}. */
export async function loadTemplateOverlays() {
  const response = await fetch(new URL('index.json', templatesUrl));
  if (!response.ok) throw Error('Templates unavailable');
  const {templates} = await response.json();
  return Promise.all(templates.map(async ({id, name, description}) => ({id, name, description, overlay: await templateOverlay(id)})));
}

async function templateOverlay(template) {
  const response = await fetch(new URL(encodeURIComponent(template) + '.json', templatesUrl));
  if (!response.ok) throw Error('Template unavailable');
  return (await response.json()).overlay;
}

/** A new agent's overlay is empty at revision 0, so a template is one PATCH. */
export async function applyTemplateToNewAgent(request, agentId, template) {
  if (template === 'none' || template === 'default') return;
  await request(chatPath(agentId), 'PATCH', {patch: await templateOverlay(template), expected_revision: 0});
}

/** An existing agent's look is replaced: reset the overlay, then PATCH the template onto it. */
export async function replaceAgentTemplate(request, agentId, template) {
  const styles = await loadTemplateOverlays();
  const overlay = template === 'none' || template === 'default' ? {} : styles.find(style => style.id === template)?.overlay;
  if (!overlay) throw Error('Template unavailable');
  const current = await request(chatPath(agentId));
  // A style brings its own layout; controls this agent arranged itself stay where they are.
  const next = pickStyle(overlay, current.overlay || {}, styles.map(style => style.overlay));
  let revision = current.revision;
  if (current.overlay && Object.keys(current.overlay).length)
    revision = (await request(chatPath(agentId), 'DELETE', {expected_revision: revision})).revision;
  if (Object.keys(next).length) await request(chatPath(agentId), 'PATCH', {patch: next, expected_revision: revision});
}

const chatPath = agentId => '/agents/' + encodeURIComponent(agentId) + '/chat-config/web';
