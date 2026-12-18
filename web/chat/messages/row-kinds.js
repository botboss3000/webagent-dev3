// What kind of stored message a row is, and how each kind is drawn by default.
// chat-messages.json "kinds" overrides each `render`: bubble | activity | card | line | hidden.
//   background_update  an agent_message carrying platform_notice.notices (sub-agents, broker builds,
//                      background tool calls): one compact expandable row per notice
//   run_notice         role "notice": a run stopped, failed or paused, as a small card
//   audit_notice       role "notice" with content kind "audit": a passed build audit for the
//                      user, as a card the agent never reads
//   system             role "system": a one-line status
//   agent_message      another agent's message: a bubble labelled with its sender
//   operator           an agent operator's message: a bubble labelled "(Agent Operator)"
//   after_stop         text a stopped reply wrote after the Stop (or Undo): a labelled bubble the
//                      agent never sees
//   page_event         a website page event a widget sent for its trigger rules (docs/widget-
//                      triggers.md): one line with the event text; the data stays for the agent
//   user / assistant   ordinary bubbles
export const KINDS = {
  background_update: { render: 'activity', max_rows: 20 },
  run_notice: { render: 'card' },
  audit_notice: { render: 'card' },
  system: { render: 'line' },
  agent_message: { render: 'bubble', label: true },
  operator: { render: 'bubble', label: true },
  after_stop: { render: 'bubble', label: true },
  page_event: { render: 'line' },
  user: { render: 'bubble' },
  assistant: { render: 'bubble' },
};

/** The start of a page event message (web/embed/embed-app.js sends it). */
export const PAGE_EVENT = '[Page event] ';

/* The kind key a stored message belongs to. */
export function kindOf(message) {
  if (message.role === 'notice' && message.content?.kind === 'audit') return 'audit_notice';
  if (message.role === 'notice') return 'run_notice';
  if (message.role === 'system') return 'system';
  if (message.message_kind === 'agent_message' && Array.isArray(message.platform_notice?.notices) && message.platform_notice.notices.length) return 'background_update';
  if (message.message_kind === 'agent_message') return 'agent_message';
  if (message.message_kind === 'operator') return 'operator';
  if (message.message_kind === 'after_stop') return 'after_stop';
  if (message.role === 'user' && typeof (message.content ?? message.text) === 'string'
    && (message.content ?? message.text).startsWith(PAGE_EVENT)) return 'page_event';
  return message.role === 'user' ? 'user' : 'assistant';
}

/* Public user and agent messages are shown; other roles wait for their own components. */
export function shown(message) {
  return message && ['user', 'assistant', 'agent', 'notice', 'system'].includes(message.role);
}
