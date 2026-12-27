// Why the Visitor level of an agent cannot be set up while visitors are not let in, for the level
// pickers of the agent's pages (Models, Abilities, the Chat designer) and Members and access.
import { loadAgentPages } from './catalog.js';

// The people page's own title, so the link says what the page is called.
let title = 'Members and access';
let titleRead = null;

/** What the level picker says instead of switching to level `id`, or null when it may be edited.
 *  `identity` is the agent's identity record; when it could not be read nothing is refused. */
export function levelRefusal(agentId, identity, id, name = 'Visitor') {
  if (id !== 'visitor' || identity?.member_access?.visitor_access !== false) return null;
  titleRead ??= loadAgentPages().then((pages) => { title = pages.find((page) => page.id === 'members')?.title || title; },
    () => { titleRead = null; });
  return {
    // A private agent (the built-in Designer) has no such choice to change.
    text: identity.private ? 'This agent is private: only people added to it can use it, so its ' + name + ' level is not used.'
      : 'Visitors can’t use this agent. To set up the ' + name + ' level, change who can use this agent to Visitors.',
    link: { href: '#/agents/' + encodeURIComponent(agentId) + '/members', get label() { return 'Open ' + title; } },
  };
}
