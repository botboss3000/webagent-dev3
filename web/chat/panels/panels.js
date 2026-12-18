// Panels in the chat, ported from the old panel (its runs() and
// renderComponent()). Approvals and recovery use the old card module as is
// (web/chat/core/chat-action-panel.js, in the band above the composer); the panels an agent
// presents (choice and form replies, status, to-do lists) are drawn in the transcript on the same
// .chat-action card, so every panel shares one look.

import { mountChatActionPanel, createChatAction } from '../core/chat-action-panel.js';
import { api } from '../../shell/api.js';
import { auditorLink } from './auditor-link.js';
import { watchAuditLaunches } from './audit-launch-rows.js';
import { buildReplyForm } from '../core/reply-panel.js';
import { answeredRuns } from '../transcript/answers.js';
import { createRecoveryDetails } from '../core/recovery-details.js';

const CSS = new URL('./panels.css', import.meta.url).href;
const ID = /^[-A-Za-z0-9_]{1,64}$/;

function ensureStyles() {
  for (const href of [CSS, new URL('../core/recovery-details.css', import.meta.url).href]) {
    if (document.querySelector(`link[href="${href}"]`)) continue;
    const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href });
    document.head.append(link);
  }
}

/**
 * Mounts panels for `sessionId`. `band` is the progress band's #chat-above-pill, `list` the
 * transcript's inner list. `runs(items)` draws approval and recovery cards, `components(items)`
 * the presented panels; `refresh()` asks the session for a fresh snapshot after a decision.
 */
export function mountPanels({ surface, band, list, sessionId, client, refresh, transcript, request = api }) {
  ensureStyles();
  const host = document.createElement('div');
  host.id = 'chat-action-panel';
  band.append(host);
  // The build auditors' rows (role, verdict, chat link); empty unless this chat's owner has audits.
  const auditRows = document.createElement('div');
  auditRows.className = 'v3-audit-launches';
  band.append(auditRows);
  const stopAuditRows = watchAuditLaunches({ box: auditRows, sessionId });
  const note = (message) => console.warn('chat:', message);
  const guard = (fn) => async (...args) => { try { return await fn(...args); } catch (error) { note(error.message); } };
  const actions = mountChatActionPanel({ root: surface, guard, request, note });
  const expandedApprovals = new Set();
  const expandedRecovery = new Set();
  const key = (text) => text + ':' + crypto.randomUUID();
  // One request id per card decision (this approval approved this way, this run cancelled), kept
  // across card rebuilds, so a repeated tap or a retry after an error resends the same request.
  const decisionIds = new Map();
  const decisionKey = (text, variant = '') => {
    const slot = text + '\n' + variant;
    if (!decisionIds.has(slot)) decisionIds.set(slot, key(text));
    return decisionIds.get(slot);
  };
  // Screen readers hear a new approval once, when it first appears; card refreshes stay quiet.
  const announcer = document.createElement('p');
  announcer.className = 'chat-action-announcer';
  announcer.setAttribute('role', 'alert');
  announcer.setAttribute('aria-live', 'assertive');
  (surface.querySelector?.('.chat-surface') || surface).append(announcer);
  const announced = new Set();
  const announce = (approval) => {
    if (announced.has(approval.id)) return;
    announced.add(approval.id);
    announcer.textContent = '';
    // A fresh text node after clearing makes the live region speak even when the words repeat.
    setTimeout(() => { announcer.textContent = 'The agent needs your approval' + (approval.name ? ': ' + approval.name : '') + '. The request is above the message box.'; }, 50);
  };

  function runs(items) {
    const relevant = items.filter((run) => !run.session_id || run.session_id === sessionId);
    const active = relevant.some((run) => ['queued', 'running', 'waiting_approval', 'waiting_gate', 'waiting_external'].includes(run.status));
    actions.beginRuns();
    for (const run of relevant) {
      const cancel = () => client.cancel(run.id, { client_request_id: decisionKey('cancel:' + run.id) }).then(refresh);
      if (run.pending && run.status === 'waiting_approval' && run.pending.id && run.pending.can_decide !== false) {
        const p = run.pending;
        announce(p);
        actions.showTool({
          approval: p, run, active, agentId: run.agent_id, expanded: expandedApprovals,
          decide: async (decision, extra = {}) => {
            // The remembered-approval choice is part of the decision, so a different choice is a new request.
            await client.decide(p.id, { decision, ...extra, client_request_id: decisionKey('approval:' + p.id + ':' + decision, JSON.stringify(extra)) });
            await refresh();
          },
          cancel,
        });
        continue;
      }
      actions.showRun({
        run, active, canControl: true, expanded: expandedRecovery, renderRecovery: createRecoveryDetails, cancel,
        recover: async (decision, output, call_id) => {
          await client.recover(run.id, { decision, output, ...(call_id ? { call_id } : {}), client_request_id: key('recovery:' + run.id) });
          await refresh();
        },
      });
    }
    actions.endRuns();
  }

  function render(row) {
    const spec = row?.component;
    if (!spec || typeof spec.id !== 'string' || !ID.test(spec.id)) return;
    const existing = [...list.children].find((node) => node.dataset.componentId === spec.id);
    if (spec.lifecycle?.dismissed === true) { existing?.remove(); return; }
    const reply = spec.authority === 'user_reply' && spec.type === 'choice';
    const replyForm = spec.authority === 'user_reply' && spec.type === 'form';
    // A build auditor's question, delivered by the server; it is answered, never dismissed.
    const audit = spec.authority === 'user_reply' && spec.type === 'audit_card';
    if (audit) { renderAudit(row, spec, existing); return; }
    if ((spec.authority !== 'display_only' && !reply && !replyForm) || !['status', 'todo_list', 'choice', 'approval', 'form'].includes(spec.type)) return;
    if (existing && Number(existing.dataset.componentRevision) >= Number(row.revision)) return;
    const data = spec.data || {};
    const body = document.createElement('div');
    body.className = 'message-content';
    if (reply || replyForm) {
      const state = spec.lifecycle?.user_state;
      const answer = spec.lifecycle?.answer || {};
      if (typeof data.prompt === 'string' && data.prompt) {
        const prompt = Object.assign(document.createElement('p'), { className: 'v3-reply-prompt', textContent: data.prompt });
        body.append(prompt);
      }
      const settle = (value) => {
        spec.lifecycle = value ? { user_state: 'answered', answer: value } : { user_state: 'dismissed' };
        render({ ...row, revision: Number(row.revision || 0) + 1 });
      };
      const dismiss = Object.assign(document.createElement('button'), { type: 'button', className: 'v3-reply-dismiss', textContent: 'Dismiss' });
      dismiss.onclick = async () => {
        dismiss.disabled = true;
        try { await client.dismissComponent(sessionId, spec.id); settle(null); } catch (error) { dismiss.disabled = false; note(error.message); }
      };
      const options = reply ? (Array.isArray(data.options) ? data.options.slice(0, 8) : []).filter((option) => typeof option?.label === 'string' && option.label) : [];
      const fields = reply
        ? [{ name: 'choice', label: '', type: 'radio', options: options.map((option) => option.label), required: true }]
        : (Array.isArray(data.fields) ? data.fields.slice(0, 20) : []).filter((field) => typeof field?.name === 'string');
      const comments = !reply && answer.comments && typeof answer.comments === 'object' ? answer.comments : {};
      const values = reply ? { choice: options.find((option) => option.id === answer.option_id)?.label || '' }
        : answer.values && typeof answer.values === 'object' ? answer.values : {};
      body.append(buildReplyForm({
        fields, paged: !reply && data.paged === true, state, values, comments, dismiss,
        // A panel's + stages files with the composer's attachments; they go out with the answer.
        addFiles: async (files) => {
          surface.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files } }));
          return surface.chatAttachments?.count() || 0;
        },
        send: async (answers) => {
          const submitted = reply
            ? { option_id: options.find((option) => option.label === answers[0].value)?.id }
            : { values: Object.fromEntries(answers.map((item) => [item.name, item.value])), comments: Object.fromEntries(answers.filter((item) => item.comment).map((item) => [item.name, item.comment])) };
          // Files wait until their uploads finish; a failed one blocks the answer and says why.
          const ids = surface.chatAttachments?.ids() || [];
          await client.answerComponent(sessionId, spec.id, { answer: submitted, revision: Number(row.revision || 0), client_message_id: key('answer:' + spec.id), attachment_ids: ids });
          surface.chatAttachments?.committed(ids);
          settle(submitted);
          await refresh();
        },
      }));
    } else {
      const lines = spec.type === 'status' ? data.sections?.map((item) => [item.label, item.value].filter(Boolean).join(': '))
        : spec.type === 'todo_list' ? data.items?.map((item) => (item.done ? '☑ ' : '☐ ') + item.label)
          : spec.type === 'choice' ? data.options?.map((item) => 'Option: ' + item.label)
            : spec.type === 'form' ? data.fields?.map((item) => 'Field: ' + item.label)
              : [data.message];
      for (const value of Array.isArray(lines) ? lines.slice(0, 100) : []) {
        if (typeof value === 'string') body.append(Object.assign(document.createElement('p'), { textContent: value }));
      }
      if (['choice', 'approval', 'form'].includes(spec.type)) body.append(Object.assign(document.createElement('small'), { textContent: 'Display only — no action submitted' }));
    }
    const card = document.createElement('div');
    card.className = 'chat-panel-card';
    card.dataset.componentId = spec.id;
    card.dataset.componentRevision = String(row.revision);
    if (typeof row.run_id === 'string') card.dataset.componentRun = row.run_id;
    const panel = createChatAction({ title: spec.title || (reply ? 'Choice' : replyForm ? 'Form' : 'Session display'), body });
    if (reply || replyForm) panel.classList.add('v3-reply-panel');
    if (spec.lifecycle?.user_state) panel.classList.add('is-' + spec.lifecycle.user_state);
    card.append(panel);
    // Where the card sits among the run's rows is transcript/placement.js's decision.
    if (typeof row.created_at === 'number') card.dataset.componentCreated = String(row.created_at);
    if (Number.isFinite(row.after_seq)) card.dataset.componentAfter = String(row.after_seq);
    if (existing?.isConnected) existing.replaceWith(card);
    else list.append(card);
    transcript.placeCards();
  }

  /* An audit card: from the build auditor, one criterion, its choices plus free text. The answer
     goes to the build broker through the server and posts no chat message. */
  function renderAudit(row, spec, existing) {
    if (existing && Number(existing.dataset.componentRevision) >= Number(row.revision)) return;
    const data = spec.data || {};
    const body = document.createElement('div');
    body.className = 'message-content';
    body.append(Object.assign(document.createElement('small'), { className: 'v3-audit-from', textContent: 'From the build auditor' + (typeof data.criterion === 'string' && data.criterion ? ' · criterion ' + data.criterion : '') }));
    if (typeof data.prompt === 'string' && data.prompt) body.append(Object.assign(document.createElement('p'), { className: 'v3-reply-prompt', textContent: data.prompt }));
    const open = auditorLink(data);
    if (open) body.append(open);
    const choices = (Array.isArray(data.choices) ? data.choices.slice(0, 4) : []).filter((choice) => typeof choice === 'string' && choice);
    const state = spec.lifecycle?.user_state;
    const answer = spec.lifecycle?.answer || {};
    const dismiss = Object.assign(document.createElement('button'), { type: 'button', hidden: true });
    body.append(buildReplyForm({
      fields: [{ name: 'choice', label: '', type: 'radio', options: choices, other: true, comment: false, required: true }],
      state, values: { choice: answer.choice || answer.text || '' }, comments: {}, dismiss,
      send: async (answers) => {
        const value = String(answers[0]?.value ?? '');
        const submitted = choices.includes(value) ? { choice: value } : { text: value };
        await client.answerComponent(sessionId, spec.id, { answer: submitted, revision: Number(row.revision || 0), client_message_id: key('audit:' + spec.id) });
        spec.lifecycle = { user_state: 'answered', answer: submitted };
        renderAudit({ ...row, revision: Number(row.revision || 0) + 1 }, spec, [...list.children].find((node) => node.dataset.componentId === spec.id));
        await refresh();
      },
    }));
    const card = document.createElement('div');
    card.className = 'chat-panel-card';
    card.dataset.componentId = spec.id;
    card.dataset.componentRevision = String(row.revision);
    const panel = createChatAction({ title: spec.title || 'Audit card', body });
    panel.classList.add('v3-reply-panel', 'v3-audit-card');
    if (state) panel.classList.add('is-' + state);
    card.append(panel);
    if (typeof row.created_at === 'number') card.dataset.componentCreated = String(row.created_at);
    if (Number.isFinite(row.after_seq)) card.dataset.componentAfter = String(row.after_seq);
    if (existing?.isConnected) existing.replaceWith(card);
    else list.append(card);
    transcript.placeCards();
  }

  function components(items) {
    if (!Array.isArray(items)) return;
    const current = new Set(items.map((row) => row?.component?.id));
    for (const node of [...list.children]) if (node.dataset.componentId && !current.has(node.dataset.componentId)) node.remove();
    transcript.setPanelAnswers(answeredRuns(items));
    for (const row of items.slice(0, 64)) render(row);
    transcript.placeCards();
  }

  /* The agent's private credential form, or null to clear it. */
  function credential(detail, session) { actions.showCredential(detail, session); }
  /* The provider access panel, or null to clear it. */
  function access(detail, session) { actions.showAccess(detail, session); }
  /* The Browser Control Allow site panel, or null to clear it. */
  function site(detail, session) { actions.showSite(detail, session); }
  return { runs, components, credential, access, site, destroy() { stopAuditRows(); actions.destroy(); host.remove(); auditRows.remove(); announcer.remove(); } };
}
