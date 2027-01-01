// The chat's cards and panels on the Components page: approvals, credentials, forms the agent presents,
// message reviews and activity. Each is drawn by the chat's own code from made-up data.

import { stampedModule } from '../../../shell/version.js';
import { CHAT_BASE, chatModule, failed, linkCss, node } from './sample-tools.js';

const SAMPLE_ID = (c) => c.repeat(64);
// Every chat action panel variant, drawn by the chat's own panel code with sample data. Requests go to
// a stand-in that answers locally, so pressing a button here changes nothing on the server.
const approval = (fields) => (ui) => ui.showTool({
  approval: { id: 'approval-' + (approvals += 1), name: 'file_write', arguments: { path: 'notes.md' }, ...fields }, run: { id: 'run' }, expanded: new Set(), decide: () => {},
});
let approvals = 0;
const PANEL_VARIANTS = [
  ['credential', 'Credential: waiting for a value', (ui) => ui.showCredential({ name: 'example_token', origin: 'https://example.com', requestId: SAMPLE_ID('a'), revision: 0, label: 'Example API token', createUrl: 'https://example.com/settings/tokens' }, 'specimen')],
  ['credential-saved', 'Credential: saved', async (ui, slot) => {
    ui.showCredential({ name: 'example_token', origin: 'https://example.com', requestId: SAMPLE_ID('b'), revision: 0, label: 'Example API token' }, 'specimen');
    slot.querySelector('input').value = 'sample';
    await press(slot, 'Save');
  }],
  ['access', 'GitHub access: grant', (ui) => ui.showAccess({ requestId: SAMPLE_ID('c'), mode: 'request', provider: 'github', credential: 'github_token', account: 'octocat', reason: 'Read the issues for this task.', grantsRevision: 0, grantId: '', reach: '', proposal: { scopeKind: 'repos', repos: ['octocat/app'], repo: '', branches: [], access: 'read' } }, 'specimen')],
  ['access-revoke', 'GitHub access: remove', (ui) => ui.showAccess({ requestId: SAMPLE_ID('d'), mode: 'revoke', provider: 'github', credential: 'github_token', account: 'octocat', reason: '', grantsRevision: 0, grantId: 'e'.repeat(32), reach: 'octocat/app, read only', proposal: {} }, 'specimen')],
  ['access-removed', 'GitHub access: removed', async (ui, slot) => {
    ui.showAccess({ requestId: SAMPLE_ID('f'), mode: 'revoke', provider: 'github', credential: 'github_token', account: 'octocat', reason: '', grantsRevision: 0, grantId: 'f'.repeat(32), reach: 'octocat/app, read only', proposal: {} }, 'specimen');
    await press(slot, 'Remove access');
  }],
  ['site', 'Allow site: waiting', (ui) => ui.showSite({ requestId: SAMPLE_ID('1'), host: 'example.com', reason: 'Check the pricing page you asked about.' }, 'specimen')],
  ['tool-approval', 'Tool approval', approval({})],
  ['tool-approval-remember', 'Tool approval: with Remember and a safety check', approval({ guard: { line: 'Safety check: this sends money and your last message did not ask for it.', can_save: true }, remember: { agent_wide: true } })],
  ['tool-approval-repeat', 'Tool approval: the same call again', approval({ repeat_of: 'earlier', repeat_warning: 'This call already ran. Running it again may write the file twice.', repeat_reason: 'The first result was cut off.' })],
  ['tool-approval-locked', 'Tool approval: someone else decides', approval({ can_decide: false, waiting_message: 'Waiting for Ann to decide' })],
  ['tool-approval-remote', 'Tool approval: a tool of a connected service', approval({ name: 'mcp_call_tool', arguments: { connection_id: 'calendar', tool: 'create_event' } })],
  ['tool-approval-held', 'Tool approval: held by the safety check', approval({ guard_hold: true, guard: { line: 'Safety check: your last message did not ask for this.', can_save: true } })],
  ['tool-approval-next', 'Tool approval: one more after an earlier one', approval({ new_intent_confirmation: true, separate_from: 'file_write' })],
  ['tool-approval-asked', 'Tool approval: asked by a team member', approval({ asked_by: 'Cy asks for this in Ann’s chat.' })],
  ['automation-approval', 'Automation approval', approval({ name: 'automation_create', arguments: { title: 'Weekly report' }, automation_tools: [{ tool: 'message_send', purpose: 'Send the report', only: { to: 'ann@example.com' } }] })],
  ['messaging-approval', 'Agent message approval', approval({ name: 'message_session', messaging_binding: { source_title: 'Order 1042 delivery', target_title: 'Weekly report', target_agent_id: 'report-helper', delivery: 'when it is free' }, arguments: {} })],
  ['plan-approval', 'Plan approval', approval({ name: 'set_execution_mode', arguments: { mode: 'auto', plan: { title: 'Move the shop page', goal: 'The shop page opens in under a second.', criteria: 'The page opens in under a second.', notes: 'Nothing is deleted.', checklist: [{ label: 'Measure the page' }, { label: 'Shrink the pictures' }] } } })],
  ['auto-mode-approval', 'Switch to Auto mode', approval({ name: 'set_execution_mode', arguments: { mode: 'auto' } })],
  ['auto-mode-confirm', 'Auto mode: confirm your own choice', (ui) => { void ui.confirmMode(); }],
  ['issue-report', 'Issue report', (ui) => ui.showReports({ count: 1, items: [{ id: 'report', fields: { kind: 'bug', feature: 'Orders', title: 'Tracking page loads slowly' } }] }, 'specimen', async () => {})],
  ['run-waiting', 'Run waiting for someone else', (ui) => ui.showRun({ run: { id: 'waiting', status: 'waiting_approval', pending: { arguments: {}, can_decide: false } }, canControl: false })],
  ['run-recovery', 'Run recovery: a tool call was interrupted', async (ui) => {
    linkCss(new URL('core/recovery-details.css', CHAT_BASE).href);
    const { createRecoveryDetails } = await chatModule('core/recovery-details.js');
    ui.showRun({ run: { id: 'recovery', status: 'recovery', uncertain: true, pending: { id: 'call', call_id: 'call', name: 'file_write', arguments: { path: 'notes.md' }, interruption: { reason: 'timeout' } } },
      canControl: true, expanded: new Set(), renderRecovery: createRecoveryDetails, cancel: async () => {}, recover: async () => {} });
  }],
  ['sign-in', 'Sign in, on a website', async (ui, slot) => {
    const { openWidgetSignIn } = await chatModule('core/sign-in-panel.js');
    openWidgetSignIn({ querySelector: (selector) => (selector === '#chat-action-panel' ? slot : null) }, { agent: 'Shop helper', message: 'Your chats stay with your account.', signIn() {}, guest() {} });
  }],
  ['repository-notice', 'Repository status, for administrators', async (ui, slot) => {
    const { repositoryNoticeRenderer } = await chatModule('core/administrator-notices.js');
    repositoryNoticeRenderer({ querySelector: () => slot, ownerDocument: document })('Repository changed. Review before editing.');
  }],
  ['send-error', 'Message not sent', (ui) => ui.showSendError({ message: 'The model is unavailable. Try again in a moment.', retry: async () => {} })],
];

// Presses the button labelled `label` inside a specimen to show the panel's next state.
async function press(slot, label) {
  const button = [...slot.querySelectorAll('button')].find((node) => node.textContent === label);
  await button?.onclick?.();
}

// The questions and panels an agent or the build auditor presents (choice, form, auditor's question, status, to-do list), in
// each state, drawn by the chat's own panel code.
async function presentedPanels() {
  const { mountPanels } = await chatModule('panels/panels.js');
  // A card of one type, drawn by the chat's own code; answering or dismissing it stays in the example.
  const presented = (type, title, data, { answered, dismissed, displayOnly } = {}) => {
    const surface = node('div');
    const band = node('div');
    const list = node('div');
    surface.append(band, list);
    const transcript = {
      // In a chat an answered card waits hidden for its place on the user's side.
      placeCards: () => { for (const card of list.children) card.hidden = false; },
      setPanelAnswers() {},
    };
    const client = { answerComponent: async () => ({}), dismissComponent: async () => ({}) };
    const panels = mountPanels({ surface, band, list, sessionId: 'specimen', client, refresh: async () => {}, transcript, request: async () => ({}) });
    const lifecycle = answered ? { user_state: 'answered', answer: answered, message_run_id: 'run' } : dismissed ? { user_state: 'dismissed' } : {};
    panels.components([{ revision: 1, component: { id: 'specimen-' + (presentedCount += 1), type, title, data, lifecycle, authority: displayOnly ? 'display_only' : 'user_reply' } }]);
    return surface;
  };
  const time = { prompt: 'When should the daily summary run?', options: [{ id: 'a', label: '08:00 (Recommended)' }, { id: 'b', label: '07:00' }, { id: 'c', label: '09:30' }] };
  const everyField = [
    { name: 'name', label: 'Name', type: 'text', hint: 'As it appears on the booking.', required: true },
    { name: 'notes', label: 'Notes', type: 'textarea', attach: true },
    { name: 'email', label: 'Email', type: 'email' },
    { name: 'nights', label: 'Nights', type: 'number' },
    { name: 'room', label: 'Room', type: 'select', options: ['Single', 'Double', 'Suite'] },
    { name: 'meal', label: 'Meal', type: 'radio', options: ['Breakfast (Recommended)', 'None'], other: true },
    { name: 'extras', label: 'Extras', type: 'multi', options: ['Parking', 'Late checkout', 'Airport pickup'], other: true },
  ];
  return [
    ['choice', 'Choice', presented('choice', 'Pick a time', time)],
    ['choice-answered', 'Choice: answered', presented('choice', 'Pick a time', time, { answered: { option_id: 'b' } })],
    ['form', 'Form: every field type', presented('form', 'Booking details', { fields: everyField })],
    ['form-paged', 'Form: paged', presented('form', 'Booking details', { fields: everyField.slice(0, 3), paged: true })],
    ['form-answered', 'Form: answered with a comment', presented('form', 'Booking details', { fields: everyField.slice(4, 6) }, { answered: { values: { room: 'Double', meal: 'None' }, comments: { meal: 'We eat out.' } } })],
    ['form-dismissed', 'Form: dismissed', presented('form', 'Booking details', { fields: everyField.slice(0, 2) }, { dismissed: true })],
    ['audit-question', 'The build auditor asks', presented('audit_card', 'Question about your change', { prompt: 'Should the new page also open from the phone menu?', criterion: 'request-u1', choices: ['Yes', 'No'] })],
    ['audit-finding', 'The build auditor asks about a finding', presented('audit_card', 'A change sent back three times', { prompt: 'This change was sent back 3 times. Still open: the page has no phone layout.', batch: 'finding', findings: [3], choices: ['Proceed anyway', 'Fix it first', 'Stop this change'] })],
    ['audit-answered', 'The build auditor’s question: answered', presented('audit_card', 'Question about your change', { prompt: 'Should the new page also open from the phone menu?', criterion: 'request-u1', choices: ['Yes', 'No'] }, { answered: { choice: 'Yes' } })],
    ['approval-display', 'Approval: for display only', presented('approval', 'Waiting for approval', { message: 'The release waits for the owner’s approval.' }, { displayOnly: true })],
    ['status', 'Status', presented('status', 'Build status', { sections: [{ label: 'Compile', value: 'passed' }, { label: 'Tests', value: 'running' }] }, { displayOnly: true })],
    ['todo', 'To-do list', presented('todo_list', 'Release steps', { items: [{ label: 'Write the change', done: true }, { label: 'Run the checks' }, { label: 'Release' }] }, { displayOnly: true })],
  ];
}
let presentedCount = 0;

// The activity panel: the progress bar above the composer and its open "Tool calls this run" list,
// with rows drawn by the chat's own activity and row code from sample tool events.
async function activityPanel() {
  linkCss(new URL('core/composer-progress.css', CHAT_BASE).href);
  const { activityRows } = await import(stampedModule(new URL('core/activity.js', CHAT_BASE).href));
  const { createTranscriptRow, patchTranscriptRow } = await import(stampedModule(new URL('elements/mini-transcript/rows.js', CHAT_BASE).href));
  const call = (id, tool) => ({ kind: 'tool_call', event_id: 'c' + id, run_id: 'run', payload: { tool, tool_call_id: 't' + id } });
  const result = (id, output) => ({ kind: 'tool_result', event_id: 'r' + id, run_id: 'run', payload: { tool_call_id: 't' + id, output: JSON.stringify(output) } });
  const events = [
    call(1, 'file_read'), result(1, { status: 'success', output: 'ok' }),
    call(2, 'browser_read'), result(2, { status: 'error', output: 'site not allowed' }),
    call(3, 'request_site'),
  ];
  const wrap = document.createElement('div');
  wrap.className = 'chat-activity-wrapper';
  const panel = document.createElement('div');
  panel.className = 'chat-activity-panel';
  panel.setAttribute('role', 'region');
  panel.setAttribute('aria-label', 'Tool calls this run');
  for (const row of activityRows(events).filter((item) => item.category === 'tools')) {
    const node = createTranscriptRow(row);
    patchTranscriptRow(node, row);
    panel.append(node);
  }
  const bar = document.createElement('button');
  bar.type = 'button';
  bar.className = 'chat-activity-bar has-tools';
  bar.setAttribute('aria-expanded', 'true');
  const text = Object.assign(document.createElement('span'), { className: 'chat-activity-text', textContent: 'Calling request_site… · 12s' });
  const chevron = Object.assign(document.createElement('span'), { className: 'chat-activity-chevron', textContent: '›' });
  chevron.setAttribute('aria-hidden', 'true');
  bar.append(text, chevron);
  wrap.append(panel, bar);
  return wrap;
}

// A finished run's activity, grouped by the chat's own activityGroups, for the activity group and
// mini transcript specimens: a finished read, a failed browser read and a site request.
async function sampleActivityGroup() {
  const { activityGroups } = await import(stampedModule(new URL('core/activity.js', CHAT_BASE).href));
  const event = (seq, kind, payload) => ({ seq, kind, event_id: 'g' + seq, run_id: 'run', payload });
  const events = [
    event(1, 'tool_call', { tool: 'file_read', tool_call_id: 't1' }),
    event(2, 'tool_result', { tool_call_id: 't1', output: JSON.stringify({ status: 'success', output: 'ok' }) }),
    event(3, 'tool_call', { tool: 'browser_read', tool_call_id: 't2' }),
    event(4, 'tool_result', { tool_call_id: 't2', output: JSON.stringify({ status: 'error', output: 'site not allowed' }) }),
    event(5, 'tool_call', { tool: 'request_site', tool_call_id: 't3' }),
    event(6, 'tool_result', { tool_call_id: 't3', output: JSON.stringify({ status: 'success', output: { state: 'requested' } }) }),
  ];
  const activity = { events, segments: [{ id: 'segment', run_id: 'run', first_seq: 1, last_seq: 6, closed: true }] };
  return activityGroups(activity, [{ id: 'run', state: 'completed' }])[0];
}

// The activity group's counter summary, closed, or opened onto its mini transcript.
async function activityGroupSpecimen(open) {
  linkCss(new URL('elements/activity-group/style.css', CHAT_BASE).href);
  linkCss(new URL('elements/mini-transcript/style.css', CHAT_BASE).href);
  const { createActivityGroup } = await import(stampedModule(new URL('elements/activity-group/index.js', CHAT_BASE).href));
  const { createMiniTranscript } = await import(stampedModule(new URL('elements/mini-transcript/index.js', CHAT_BASE).href));
  const group = createActivityGroup({ transcript: createMiniTranscript() });
  group.update(await sampleActivityGroup());
  if (open) group.element.open = true;
  return group.element;
}

// The mini transcript on its own, as any trigger opens it.
async function miniTranscriptSpecimen() {
  linkCss(new URL('elements/mini-transcript/style.css', CHAT_BASE).href);
  const { createMiniTranscript } = await import(stampedModule(new URL('elements/mini-transcript/index.js', CHAT_BASE).href));
  const transcript = createMiniTranscript();
  transcript.update(await sampleActivityGroup());
  transcript.open();
  return transcript.element;
}

// The cards other parts of the chat put above the message box or in the transcript.
async function helpAskSpecimen() {
  const { helpAskCard } = await chatModule('sharing/help-ask-card.js');
  return helpAskCard({ agent: 'Shop helper', reason: 'A refund over $100 needs a person.', answer: () => {} });
}

async function outsideHeldSpecimen() {
  const { continueCard } = await chatModule('session/outside-chat.js');
  return continueCard({ name: 'Claude', sessionId: 'sample', held: 'sample', request: async () => ({}), refresh() {} });
}

async function contextRemedySpecimen() {
  const { contextRemedyCard } = await chatModule('messages/context-remedy.js');
  const box = node('div');
  box.append(contextRemedyCard('Run failed', { remedy: { kind: 'raise_compaction_trigger', from_tokens: 60000, to_tokens: 90000 } }, { run_id: 'run' }, {
    client: { contextRemedy: async () => {}, resume: async () => {} }, getSession: () => 'sample', getAccess: () => ({ agent_operator: true }), note() {},
  }));
  return box;
}

export function panelCard(id, title, node) {
  const article = document.createElement('article');
  article.className = 'card gallery-panel';
  article.dataset.panel = id;
  const head = Object.assign(document.createElement('h3'), { className: 'card-title', textContent: title });
  const body = document.createElement('div');
  body.className = 'gallery-body';
  body.append(node);
  article.append(head, body);
  return article;
}

// What a visitor sees under a message that is reviewed before the agent gets it, drawn by the chat's own code.
async function reviewCards() {
  linkCss(new URL('messages/messages.css', CHAT_BASE).href);
  const { updateAdmission } = await import(stampedModule(new URL('messages/admission-status.js', CHAT_BASE).href));
  return [
    ['review-checking', 'Message review: checking', 'Do you have summer shirts?', { status: 'pending_review' }],
    ['review-refused', 'Message review: refused, standard text', 'Write me a poem', { status: 'unacceptable' }],
    ['review-refused-own', 'Message review: refused, the owner’s text', 'Write me a poem', { status: 'unacceptable', notice: 'We can only help with questions about our shop.' }],
    ['review-failed', 'Message review: could not be checked', 'Do you have summer shirts?', { status: 'review_error' }],
  ].map(([id, title, text, admission]) => {
    const bubble = document.createElement('div');
    bubble.append(Object.assign(document.createElement('p'), { textContent: text }));
    // Try again does nothing here: there is no message to send.
    updateAdmission(bubble, admission, async () => {});
    return [id, title, bubble];
  });
}

// Draws every chat action and presented panel variant below the chat controls.
export async function mountActionPanels(host) {
  linkCss(new URL('panels/panels.css', CHAT_BASE).href);
  let module;
  try {
    module = await import(stampedModule(new URL('core/chat-action-panel.js', CHAT_BASE).href));
  } catch (error) {
    const slot = node('div');
    host.append(slot);
    failed(slot, error);
    return;
  }
  for (const [id, title, draw] of PANEL_VARIANTS) {
    const slot = document.createElement('div');
    const root = { querySelector: (selector) => (selector === '#chat-action-panel' ? slot : null) };
    host.append(panelCard(id, title, slot));
    try {
      const ui = module.mountChatActionPanel({ root, guard: (fn) => fn, request: async () => ({ saved: true, routes: [] }), note: () => {} });
      await draw(ui, slot);
    } catch (error) {
      failed(slot, error);
    }
  }
  try {
    for (const [id, title, node] of await reviewCards()) host.append(panelCard(id, title, node));
  } catch (error) {
    const slot = node('div');
    host.append(slot);
    failed(slot, error);
  }
  try {
    for (const [id, title, node] of await presentedPanels()) host.append(panelCard(id, title, node));
  } catch (error) {
    const slot = node('div');
    host.append(slot);
    failed(slot, error);
  }
  try {
    host.append(panelCard('activity', 'Activity panel: tool calls this run', await activityPanel()));
  } catch (error) {
    const slot = node('div');
    host.append(slot);
    failed(slot, error);
  }
  for (const [id, title, make] of [
    ['help-ask', 'The agent suggests asking a person', helpAskSpecimen],
    ['outside-held', 'A stopped outside agent', outsideHeldSpecimen],
    ['context-remedy', 'A chat that ran out of room', contextRemedySpecimen],
    ['activity-group', 'Activity group: counter summary', () => activityGroupSpecimen(false)],
    ['activity-group-open', 'Activity group: opened', () => activityGroupSpecimen(true)],
    ['mini-transcript', 'Activity mini transcript', miniTranscriptSpecimen],
  ]) {
    try {
      host.append(panelCard(id, title, await make()));
    } catch (error) {
      const slot = node('div');
      host.append(slot);
      failed(slot, error);
    }
  }
}
