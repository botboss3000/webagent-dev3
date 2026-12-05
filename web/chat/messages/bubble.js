// One conversation bubble row: the side (user or agent), its paint, text, files and sender label.
import { kindOf } from './row-kinds.js';
import { fillBubble } from './text.js';
import { appendAttachments } from './attachments-row.js';
import { updateAdmission } from './admission-status.js';
import { applyUserClamp } from './user-clamp.js';
import { createGutter } from '../gutter/gutter.js';

// The bubbles when chat-messages.json is absent or names no surface: no fill, no border, and
// the theme's text colour (black in light, white in dark).
const BUBBLE_DEFAULT = { style: 'plain', fill: null, ink: 'theme' };

/**
 * Builds the row for a user, assistant, agent or operator message. `spec` is the profile's
 * chat-messages.json block, `how` the kind's render settings, `paintSurface` the shared
 * resolver (or null) and `host` the transcript, which names the session for attachment links.
 */
export function createBubbleRow(message, { spec, how, paintSurface, host }) {
  const kind = kindOf(message);
  const role = message.role === 'user' ? 'user' : 'agent';
  const side = (role === 'user' ? spec.user : spec.agent) || {};
  const row = document.createElement('div');
  row.className = `bubble-row bubble-row-${role}`;
  // publicId is the key the ported activity groups anchor to (web/chat/elements).
  if (message.id) row.dataset.messageId = row.dataset.publicId = message.id;
  // Presented panels (chat/panels) follow the last row of the run that made them.
  if (message.run_id || message.turn_id) row.dataset.runId = message.run_id || message.turn_id;
  if (message.seq) row.dataset.seq = String(message.seq);
  const text = message.content ?? message.text ?? '';
  const bubble = document.createElement('div');
  bubble.className = `bubble bubble-${role}`;
  if (typeof side.max_width_pct === 'number') bubble.style.maxWidth = `${side.max_width_pct}%`;
  if (typeof side.radius_px === 'number') bubble.style.setProperty('--bubble-radius', `${side.radius_px}px`);
  if (paintSurface) paintSurface(bubble, side.surface || BUBBLE_DEFAULT);
  fillBubble(bubble, role, text);
  const surface = host.closest('[data-session]');
  appendAttachments(bubble, message.attachments, surface?.dataset.session, surface?.resolveAsset);
  if (how.label !== false && (kind === 'agent_message' || kind === 'operator')) {
    const name = kind === 'operator'
      ? `${message.author?.display_name || message.author?.user_id || message.author_id || 'Human'} (Agent Operator)`
      : message.author_name || 'Message from another agent';
    bubble.prepend(Object.assign(document.createElement('span'), { className: 'notice-label', textContent: name }));
  }
  // doc: message-policy#after-stop
  if (how.label !== false && kind === 'after_stop') {
    bubble.prepend(Object.assign(document.createElement('span'), {
      className: 'notice-label',
      textContent: message.after === 'undo' ? 'Completed after the undo request · not shown to the agent' : 'Completed after the stop request · not shown to the agent',
    }));
  }
  updateAdmission(bubble, message.admission);
  row.append(bubble);
  // The gutter and its actions come from the session this transcript belongs to.
  const gutter = createGutter({
    message, role, bubble, config: spec.gutters || {},
    ctx: {
      getText: () => (typeof text === 'string' ? text : JSON.stringify(text)),
      history: surface?.chatHistory || null,
      canWrite: () => surface?.chatAccess?.can_send !== false,
      getRun: (id) => surface?.chatRuns?.get(id) || null,
      refresh: (item) => surface.chatRefreshMessage(item),
    },
  });
  if (gutter) row.append(gutter);
  if (role === 'user') applyUserClamp(row, bubble, spec.user_clamp);
  return row;
}
