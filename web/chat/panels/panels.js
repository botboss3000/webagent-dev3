// Panels in the chat, ported from the old panel (its runs() and
// renderComponent()). Approvals and recovery use the old card module as is
// (web/chat/core/chat-action-panel.js, in the band above the composer); the panels an agent
// presents (choice and form replies, status, to-do lists) are drawn in the transcript on the same
// .chat-action card, so every panel shares one look.

import { mountChatActionPanel, createChatAction } from '../core/chat-action-panel.js';
import { api } from '../../shell/api.js';
import { auditorLink } from './auditor-link.js';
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
 * the presented panels; `refresh()` asks the session for a fresh snapshot after a decision. `files`
 * is false on a page without a composer, which could not send any with an answer.
 */
export function mountPanels({ surface, band, list, sessionId, client, refresh, transcript, request = api, files = true }) {
  ensureStyles();
  const host = document.createElement('div');
  host.id = 'chat-action-panel';
  band.append(host);
  const note = (message) => console.warn('chat:', message);
  const guard = (fn) => async (...args) => { try { return await fn(...args); } catch (error) { note(error.message); } };
  const actions = mountChatActionPanel({ root: surface, guard, request, note });
  const expandedApprovals = new Set();
  const expandedRecovery = new Set();
  const key = (text) => text + ':' + crypto.randomUUID();
  // One request id per approval decision, kept for retries until the server confirms it. The decision
  // route stores its receipt only for a decision it applied, so a retry after a failure is processed
  // afresh, and a retry after a lost reply returns the applied result instead of deciding twice.
  const decisionKeys = new Map();
  const decisionKey = (name) => { if (!decisionKeys.has(name)) decisionKeys.set(name, key(name)); return decisionKeys.get(name); };
  // Says a new approval request out loud once, in a polite live region beside the cards.
  const announcer = Object.assign(document.createElement('div'), { className: 'chat-approval-announcer' });
  announcer.setAttribute('role', 'status');
  announcer.setAttribute('aria-live', 'polite');
  host.append(announcer);
  const announced = new Set();
  let announceTimer = null;
  const announce = (text) => {
    clearTimeout(announceTimer);
    announcer.textContent = '';
    announceTimer = setTimeout(() => { announcer.textContent = text; }, 100);
  };

  function runs(items) {
    const relevant = items.filter((run) => !run.session_id || run.session_id === sessionId);
    const active = relevant.some((run) => ['queued', 'running', 'waiting_approval', 'waiting_gate', 'waiting_external'].includes(run.status));
    actions.beginRuns();
    for (const run of relevant) {
      const cancel = () => client.cancel(run.id, { client_request_id: key('cancel:' + run.id) }).then(refresh);
      if (run.pending && run.status === 'waiting_approval' && run.pending.id) {
        const p = run.pending;
        // Someone who may not decide sees the same card greyed, with who it waits for.
        const said = p.can_decide === false ? p.waiting_message || 'Waiting for the chat owner to decide' : 'Approval needed: ' + (p.name || 'a tool call');
        if (!announced.has(p.id)) { announced.add(p.id); announce(said); }
        actions.showTool({
          approval: p, run, active, agentId: run.agent_id, expanded: expandedApprovals,
          decide: async (decision, extra = {}) => {
            const name = 'approval:' + p.id + ':' + decision;
            await client.decide(p.id, { decision, ...extra, client_request_id: decisionKey(name) });
            decisionKeys.delete(name);
            await refresh();
          },
          cancel,
        });
        continue;
      }
      actions.showRun({
        run, active, canControl: run.can_stop !== false, expanded: expandedRecovery, renderRecovery: createRecoveryDetails, cancel,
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
    // The server's answered copy has the same revision as the local one drawn on submit, but only
    // it names the answer's run, so it is still drawn: that adds the user-side copy live.
    const answerArrived = Boolean(existing && (reply || replyForm)
      && typeof spec.lifecycle?.message_run_id === 'string' && spec.lifecycle.message_run_id
      && ![...list.children].some((node) => node.dataset.componentCopy === spec.id));
    if (existing && !answerArrived && Number(existing.dataset.componentRevision) >= Number(row.revision)) return;
    const data = spec.data || {};
    const body = document.createElement('div');
    body.className = 'message-content';
    if (reply || replyForm) {
      const state = spec.lifecycle?.user_state;
      const answer = spec.lifecycle?.answer || {};
      // A form shows only its questions and hints; a choice's prompt is its one question.
      if (reply && typeof data.prompt === 'string' && data.prompt) {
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
        addFiles: files && (async (chosen) => {
          surface.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: chosen } }));
          return surface.chatAttachments?.count() || 0;
        }),
        send: async (answers) => {
          const submitted = reply
            ? { option_id: options.find((option) => option.label === answers[0].value)?.id }
            : { values: Object.fromEntries(answers.map((item) => [item.name, item.value])), comments: Object.fromEntries(answers.filter((item) => item.comment).map((item) => [item.name, item.comment])) };
          // Files wait until their uploads finish; a failed one blocks the answer and says why.
          const ids = surface.chatAttachments?.ids() || [];
          // The secret guard (docs/secret-guard.md): a refused answer offers Send anyway, through its two warnings.
          const answer = async (override) => {
            const body = { answer: submitted, revision: Number(row.revision || 0), client_message_id: key('answer:' + spec.id), attachment_ids: ids, ...browserZone() };
            if (override) body.secret_override = override;
            try { await client.answerComponent(sessionId, spec.id, body); }
            catch (error) {
              const next = error?.data?.secret_guard?.next_override;
              if (next) sendError(error.message, () => answer(next).catch(() => {}), false, 'Send anyway');
              throw error;
            }
            surface.chatAttachments?.committed(ids);
            settle(submitted);
            await refresh();
          };
          await answer();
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
    const others = (reply || replyForm) && !spec.lifecycle?.user_state && row.can_answer === false;
    if (others) lockForOthers(body);
    const panel = createChatAction({ title: spec.title || (reply ? 'Choice' : replyForm ? 'Form' : 'Session display'), body });
    if (reply || replyForm) panel.classList.add('v3-reply-panel');
    if (others) panel.classList.add('is-waiting');
    if (spec.lifecycle?.user_state) panel.classList.add('is-' + spec.lifecycle.user_state);
    // An answered form leaves a short note where it was asked; its completed copy stands in for the
    // user's answer message (left out of the transcript), on the user side where they answered.
    for (const node of [...list.children]) if (node.dataset.componentCopy === spec.id) node.remove();
    const answerRun = spec.lifecycle?.message_run_id;
    // Filled in inside an outside agent, which chose its own name.
    const through = typeof spec.lifecycle?.answered_through === 'string' ? spec.lifecycle.answered_through : '';
    if ((reply || replyForm) && spec.lifecycle?.user_state === 'answered') {
      card.append(Object.assign(document.createElement('p'), { className: 'v3-reply-done', textContent: through ? `Answered through ${through}` : 'Form completed' }));
      if (typeof answerRun === 'string' && answerRun) {
        const copy = document.createElement('div');
        copy.className = 'chat-panel-card is-user';
        copy.dataset.componentCopy = spec.id;
        copy.dataset.componentAnswerRun = answerRun;
        copy.hidden = true;
        copy.append(panel);
        list.append(copy);
      }
    } else card.append(panel);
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
    // A question about numbered findings (R1b): fixed choices, an optional comment, no free-text row.
    const finding = data.batch === 'finding';
    const numbers = finding && Array.isArray(data.findings) ? data.findings.filter(Number.isInteger) : [];
    const about = numbers.length ? ' · finding' + (numbers.length > 1 ? 's ' : ' ') + numbers.join(', ')
      : typeof data.criterion === 'string' && data.criterion ? ' · criterion ' + data.criterion : '';
    const body = document.createElement('div');
    body.className = 'message-content';
    body.append(Object.assign(document.createElement('small'), { className: 'v3-audit-from', textContent: 'From the build auditor' + about }));
    if (typeof data.prompt === 'string' && data.prompt) body.append(Object.assign(document.createElement('p'), { className: 'v3-reply-prompt', textContent: data.prompt }));
    const open = auditorLink(data);
    if (open) body.append(open);
    const choices = (Array.isArray(data.choices) ? data.choices.slice(0, 4) : []).filter((choice) => typeof choice === 'string' && choice);
    const state = spec.lifecycle?.user_state;
    const answer = spec.lifecycle?.answer || {};
    const dismiss = Object.assign(document.createElement('button'), { type: 'button', hidden: true });
    const form = buildReplyForm({
      fields: [{ name: 'choice', label: '', type: 'radio', options: choices, other: !finding, comment: finding, required: true }],
      state, values: { choice: answer.choice || answer.text || '' }, comments: { choice: finding ? answer.text || '' : '' }, dismiss,
      send: async (answers) => {
        const value = String(answers[0]?.value ?? '');
        const comment = String(answers[0]?.comment ?? '');
        const error = form.querySelector('.v3-reply-error');
        const fail = (message) => { if (error) { error.textContent = message; error.hidden = false; } };
        if (finding && !choices.includes(value)) {
          fail('Pick an answer first.');
          throw Error('Pick an answer first.');
        }
        const submitted = choices.includes(value) ? { choice: value, ...(finding && comment ? { text: comment } : {}) } : { text: value };
        try {
          await client.answerComponent(sessionId, spec.id, { answer: submitted, revision: Number(row.revision || 0), client_message_id: key('audit:' + spec.id) });
        } catch (failure) {
          fail(failure?.message || 'The answer was not saved.');
          throw failure;
        }
        spec.lifecycle = { user_state: 'answered', answer: submitted };
        renderAudit({ ...row, revision: Number(row.revision || 0) + 1 }, spec, [...list.children].find((node) => node.dataset.componentId === spec.id));
        await refresh();
      },
    });
    body.append(form);
    const others = !state && row.can_answer === false;
    if (others) lockForOthers(body);
    const card = document.createElement('div');
    card.className = 'chat-panel-card';
    card.dataset.componentId = spec.id;
    card.dataset.componentRevision = String(row.revision);
    const panel = createChatAction({ title: spec.title || 'Audit card', body });
    panel.classList.add('v3-reply-panel', 'v3-audit-card');
    if (others) panel.classList.add('is-waiting');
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
    for (const node of [...list.children]) {
      const id = node.dataset.componentId || node.dataset.componentCopy;
      if (id && !current.has(id)) node.remove();
    }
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
  /* Issue reports waiting for this person's Send, or null to clear them. */
  function reports(detail, session) { actions.showReports(detail, session, refresh); }
  /* Why a message was not sent, until the next send or Dismiss; `retry`, when given, adds a Retry
     button; `addCredit` one that opens the Plan row of Settings. */
  function sendError(message, retry, addCredit, retryLabel) { actions.showSendError({ message, retry, addCredit, retryLabel }); }
  return { runs, components, credential, access, site, reports, sendError, clearSendError: actions.clearSendError, destroy() { clearTimeout(announceTimer); actions.destroy(); host.remove(); } };
}

/** A panel shown to someone else: readable, with every control off and who may answer it below. */
function lockForOthers(body) {
  // The arrows of a paged form only turn its pages.
  for (const control of body.querySelectorAll('button:not(.v3-reply-chev), input, select, textarea')) {
    control.disabled = true;
    control.setAttribute('aria-disabled', 'true');
  }
  body.append(Object.assign(document.createElement('p'), { className: 'chat-action-waiting', textContent: 'Only the chat owner or the person this was shown to can answer it' }));
}

/** The browser's time zone for a run started by an answer, as typed messages send it. */
function browserZone() {
  try { const zone = Intl.DateTimeFormat().resolvedOptions().timeZone; return zone && zone.length <= 64 ? { time_zone: zone } : {}; } catch { return {}; }
}
