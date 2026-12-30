import { icon } from '../../components/icon/icon.js';
import { makeCarousel } from '../../components/carousel/carousel.js';
import { kindOf, PAGE_EVENT } from './row-kinds.js';
import { fillText } from './text.js';
import { contextRemedyCard } from './context-remedy.js';
import { ADD_CREDIT, createChatActionButton } from '../core/chat-action-panel.js';

const NOTICE_STATE = { completed: 'finished', waiting_approval: 'waiting for approval', slow: 'running slow', stalled: 'stalled', failed: 'failed', cancelled: 'failed', not_accepted: 'message not accepted', review_failed: 'message not reviewed' };
const SAFE_ID = /^[-A-Za-z0-9_]{1,128}$/;

/* A quiet row for a message that is not a conversation turn: a background update (one expandable
   line per sub-agent, build or background call), a run notice card, or a system line. */
export function noticeRow(message, how, host = null) {
  const row = document.createElement('div');
  row.className = 'bubble-row notice-row';
  if (message.id) row.dataset.messageId = row.dataset.publicId = message.id;
  if (message.run_id || message.turn_id) row.dataset.runId = message.run_id || message.turn_id;
  if (message.seq) row.dataset.seq = String(message.seq);
  const kind = kindOf(message);
  if (kind === 'background_update') {
    // The same row the legacy chat built: data-subagent-notices and data-notice-kinds are what
    // the activity group (web/chat/elements) looks for to fold these under its "N tool calls" summary
    // and to count them as builds, background calls and sub-agents.
    const notices = message.platform_notice.notices.slice(0, how.max_rows || 20);
    const article = document.createElement('article');
    article.className = 'v3-message v3-subagent-notices';
    Object.assign(article.dataset, { publicId: message.id || '', msgId: message.id || '', seq: String(message.seq ?? ''), created: String(message.created_at ?? ''),
      turnId: message.run_id || message.turn_id || '', subagentNotices: String(notices.length) });
    article.dataset.noticeKinds = JSON.stringify(notices.reduce((kinds, notice) => {
      const name = notice.source === 'build' ? 'build' : notice.source === 'tool' ? 'background call' : notice.source === 'request' ? 'answered request' : 'sub-agent';
      kinds[name] = (kinds[name] || 0) + 1;
      return kinds;
    }, {}));
    for (const notice of notices) {
      const source = notice.source || (notice.spawn ? 'sub_agent' : 'session');
      const entry = document.createElement('details');
      entry.className = 'v3-subagent-row';
      const summary = document.createElement('summary');
      const glyph = document.createElement('span');
      glyph.innerHTML = icon(source === 'build' ? 'hammer' : source === 'tool' ? 'zap' : source === 'request' ? 'user' : 'bot', 13);
      const fallback = source === 'build' ? 'Build' : source === 'tool' ? 'Background call' : source === 'request' ? 'Request' : 'Sub-agent';
      const state = (source !== 'request' && NOTICE_STATE[notice.status]) || String(notice.status || 'ended');
      summary.append(glyph, ` ${notice.title || fallback} · ${state}`);
      entry.append(summary);
      if (typeof notice.reason === 'string' && notice.reason) entry.append(Object.assign(document.createElement('p'), { className: 'v3-subagent-reason', textContent: `Reason: ${notice.reason}` }));
      const report = document.createElement('div');
      report.className = 'v3-subagent-report';
      fillText(report, typeof notice.reply === 'string' && notice.reply ? notice.reply : '(no reply text)');
      entry.append(report);
      if (typeof notice.session_id === 'string' && SAFE_ID.test(notice.session_id)) {
        if (Array.isArray(notice.attachments)) {
          const files = document.createElement('div');
          files.className = 'v3-subagent-files';
          for (const file of notice.attachments.slice(0, 4)) {
            if (typeof file?.id !== 'string' || !SAFE_ID.test(file.id)) continue;
            files.append(Object.assign(document.createElement('img'), { loading: 'lazy', decoding: 'async', alt: file.name || 'capture',
              src: `/api/v3/sessions/${encodeURIComponent(notice.session_id)}/attachments/${encodeURIComponent(file.id)}/content` }));
          }
          if (files.childElementCount) entry.append(files);
        }
        entry.append(Object.assign(document.createElement('a'), { className: 'v3-subagent-link', href: `/app?session_id=${encodeURIComponent(notice.session_id)}`,
          textContent: source === 'session' ? 'Open session' : 'Open sub-agent session' }));
      }
      article.append(entry);
    }
    return article.childElementCount ? article : null;
  }
  if (kind === 'run_notice') {
    const notice = message.content && typeof message.content === 'object' ? message.content : {};
    const card = document.createElement('div');
    card.className = 'notice-card';
    const title = ({ failed: 'Run failed', paused: 'Paused', stalled: 'Stalled' }[notice.status] || 'Stopped') + (notice.error ? ` — ${notice.error}` : '');
    // A run that waits and continues by itself: writing a message would replace it.
    const next = typeof notice.guidance === 'string' && notice.guidance ? notice.guidance
      : notice.waits ? '' : 'To continue, write a new message in the chat.';
    card.append(Object.assign(document.createElement('strong'), { textContent: title }), next);
    // The server sends the full cause only to agent operators and installation administrators.
    if (typeof notice.detail === 'string' && notice.detail) card.append(Object.assign(document.createElement('p'), { textContent: `Administrator detail: ${notice.detail}` }));
    // Marks the row as a run notice so a run's live row is never mistaken for it (transcript/live-slot.js).
    if (message.run_id) row.dataset.noticeRunId = message.run_id;
    // A context error with an operator-approvable fix gets its decision card instead.
    const surface = host?.closest('[data-session]');
    // A stop the server marked resumable gets a Resume control at the card's bottom right: it
    // re-runs the run's message on the session's current model and effort (changed while the
    // run was stopped included), without writing a new message and without any resume note
    // entering the model's context.
    let actions = null;
    if (notice.resumable && surface?.chatClient && message.run_id) {
      const note = (text) => surface.dispatchEvent(new CustomEvent('chat:note', { detail: { message: text } }));
      actions = document.createElement('div');
      // The same row the decision cards use, so the control lands bottom-right with the
      // shared button styling (panels.css `chat-action-actions`).
      actions.className = 'chat-action-actions';
      const resume = createChatActionButton({
        label: 'Resume', kind: 'approve',
        run: async (event) => {
          const button = event?.currentTarget || null;
          if (button) { button.disabled = true; button.textContent = 'Resuming…'; }
          try {
            await surface.chatClient.resume(message.run_id, { client_request_id: `resume:${message.run_id}:${Date.now()}` });
            note('Resuming the run');
          } catch (error) {
            if (button) { button.disabled = false; button.textContent = 'Resume'; }
            note(error.message || 'The run could not be resumed');
          }
        },
      });
      if (notice.add_credit && surface.chatAddCredit) actions.append(createChatActionButton(ADD_CREDIT));
      // Nothing is running, so the message box has no Stop for a run that would go on later.
      if (notice.waits && notice.can_stop) {
        actions.append(createChatActionButton({
          label: 'Stop', kind: 'neutral',
          run: async (event) => {
            const button = event?.currentTarget || null;
            if (button) button.disabled = true;
            try {
              await surface.chatClient.cancel(message.run_id, { client_request_id: crypto.randomUUID() });
              note('Stopped');
            } catch (error) {
              if (button) button.disabled = false;
              note(error.message || 'The run could not be stopped');
            }
          },
        }));
      }
      actions.append(resume);
      card.append(actions);
    }
    const remedy = surface && contextRemedyCard(title, notice, message, {
      client: surface.chatClient, getSession: () => surface.dataset.session, getAccess: () => surface.chatAccess,
      note: (text) => surface.dispatchEvent(new CustomEvent('chat:note', { detail: { message: text } })),
    });
    row.append(remedy || card);
    if (actions && !remedy) makeCarousel(actions);
    return row;
  }
  // A passed build audit, written for the user; the agent never reads it.
  if (kind === 'audit_notice') {
    const card = document.createElement('div');
    card.className = 'notice-card';
    card.append(Object.assign(document.createElement('strong'), { textContent: 'From the build auditor' }),
      Object.assign(document.createElement('p'), { textContent: String(message.content.text || '') }));
    row.append(card);
    return row;
  }
  if (kind === 'page_event') {
    // Only the event's first line; the data after it is for the agent.
    const text = String(message.content ?? message.text).slice(PAGE_EVENT.length).split('\n')[0];
    row.classList.add('page-event-row');
    const line = document.createElement('span');
    line.innerHTML = icon('zap', 13);
    line.append(` Page event: ${text}`);
    row.append(line);
    return row;
  }
  row.append(Object.assign(document.createElement('span'), { textContent: typeof message.content === 'string' ? message.content : JSON.stringify(message.content) }));
  return row;
}
