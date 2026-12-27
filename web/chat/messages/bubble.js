// One conversation bubble row: the side (user or agent), its paint, text, files and sender label.
import { kindOf } from './row-kinds.js';
import { fillBubble } from './text.js';
import { appendAttachments } from './attachments-row.js';
import { updateAdmission } from './admission-status.js';
import { applyUserClamp } from './user-clamp.js';
import { createGutter } from '../gutter/gutter.js';
import { colour } from '../../components/appearance/appearance.js';
import { fontStack } from '../../components/appearance/fonts.js';

// The bubbles when chat-messages.json is absent or names no surface: no fill, no border, and
// the theme's text colour (black in light, white in dark).
const BUBBLE_DEFAULT = { style: 'plain', fill: null, ink: 'theme' };

// A drawn tail with no tail_corner_px set gets this corner, so the tail meets a near-square corner.
const TAIL_CORNER_PX = 4;

/*
 * The side's shape settings that sit on top of the surface: the corner nearest the sender
 * (tail_corner_px, at the bottom unless tail_at is "top"), a drawn tail there, a line on the
 * outer side (accent_line) and the text (font, size, line height). Runs after the surface is
 * painted, because a corner longhand must come after the resolver's border-radius shorthand.
 */
function shapeBubble(bubble, role, side) {
  const outer = role === 'user' ? 'right' : 'left';
  const edge = side.tail_at === 'top' ? 'top' : 'bottom';
  const corner = typeof side.tail_corner_px === 'number' ? side.tail_corner_px : side.tail === true ? TAIL_CORNER_PX : null;
  if (corner !== null) bubble.style.setProperty(`border-${edge}-${outer}-radius`, `${corner}px`);
  if (side.tail === true) bubble.classList.add('bubble-tail', `bubble-tail-${edge}`);
  const line = side.accent_line || {};
  const lineColour = colour(line.colour, bubble);
  if (typeof line.width_px === 'number' && line.width_px > 0 && lineColour) {
    bubble.style.setProperty(`border-${outer}`, `${line.width_px}px solid ${lineColour}`);
  }
  if (typeof line.gap_px === 'number') bubble.style.setProperty(`padding-${outer}`, `${line.gap_px}px`);
  const text = side.text || {};
  if (fontStack(text.font)) bubble.style.fontFamily = fontStack(text.font);
  if (typeof text.size_px === 'number') bubble.style.fontSize = `${text.size_px}px`;
  if (typeof text.line_height === 'number') bubble.style.lineHeight = String(text.line_height);
}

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
  if (message.created_at) row.dataset.created = String(message.created_at);
  // Presented panels (chat/panels) follow the last row of the run that made them.
  if (message.run_id || message.turn_id) row.dataset.runId = message.run_id || message.turn_id;
  if (message.seq) row.dataset.seq = String(message.seq);
  const text = message.content ?? message.text ?? '';
  const bubble = document.createElement('div');
  bubble.className = `bubble bubble-${role}`;
  if (typeof side.max_width_pct === 'number') bubble.style.maxWidth = `${side.max_width_pct}%`;
  if (typeof side.radius_px === 'number') bubble.style.setProperty('--bubble-radius', `${side.radius_px}px`);
  if (paintSurface) void Promise.resolve(paintSurface(bubble, side.surface || BUBBLE_DEFAULT)).then(() => shapeBubble(bubble, role, side));
  else shapeBubble(bubble, role, side);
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
  // Files already sent cannot be sent again, so such a message must be written anew.
  const resend = role === 'user' && text && !message.attachments?.length && surface?.chatResend;
  updateAdmission(bubble, message.admission, resend ? () => resend(text) : null);
  // Sent only to those who manage the agent; a visitor's page never gets it.
  if (message.not_reviewed === true) {
    bubble.append(Object.assign(document.createElement('p'), {
      className: 'message-not-reviewed', textContent: 'Not reviewed: no review model answered',
    }));
  }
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
      request: (...args) => surface.chatRequest(...args),
      sessionId: () => surface?.dataset.session || '',
      agentId: () => surface?.dataset.chatAgent || '',
    },
  });
  if (gutter) row.append(gutter);
  if (role === 'user') applyUserClamp(row, bubble, spec.user_clamp);
  return row;
}
