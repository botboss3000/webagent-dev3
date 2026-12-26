// Why the Visitor level of an agent cannot be picked to edit while visitors are not let in, for the
// level pickers of the agent's pages (Models, Abilities, the Chat designer).
import { loadAgentPages } from './catalog.js';

// The people page's own title, so the link says what the page is called.
let title = 'Members';
let titleRead = null;

/** What the level picker says instead of switching to level `id`, or null when it may be edited.
 *  `access` is the agent's `member_access` and `widget` its website widget's config: a widget that
 *  takes guests has visitors of its own. When either could not be read nothing is refused. */
export function levelRefusal(agentId, access, widget, id, name = 'Visitor') {
  if (id !== 'visitor' || access?.visitor_access !== false || !widget || (widget.enabled && widget.guest_access)) return null;
  titleRead ??= loadAgentPages().then((pages) => { title = pages.find((page) => page.id === 'members')?.title || title; },
    () => { titleRead = null; });
  return {
    text: 'Visitors can’t use this agent. To set up the ' + name + ' level, change who can use this agent to Visitors.',
    link: { href: '#/agents/' + encodeURIComponent(agentId) + '/members', get label() { return 'Open ' + title; } },
  };
}
