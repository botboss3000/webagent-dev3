// Options shelf lab: every panel the chat shows above the composer, one view at a time, drawn by
// the chat's own panel code (chat/core/chat-action-panel.js and its neighbours) with sample data.
// The panels sit in the real chat's #chat-action-panel band, so they get the band's spacing, height
// cap and colours. Buttons answer locally: pressing one changes nothing anywhere.

import { mountChatActionPanel, showNotification } from '../../core/chat-action-panel.js';
import { createRecoveryDetails } from '../../core/recovery-details.js';
import { repositoryNoticeRenderer } from '../../core/administrator-notices.js';

const id = (c) => c.repeat(64);
const run = { id: 'lab-run' };
const quiet = async () => {};
const approval = (fields) => ({ ui, session }) => ui.showTool({
  approval: { id: 'lab-approval', arguments: {}, ...fields }, run, active: run, agentId: 'lab-agent',
  expanded: new Set(), decide: quiet, cancel: quiet, session,
});

/* [id, label in the picker, group, draw]. draw gets { ui, slot, root, session }. */
export const VIEWS = [
  ['none', 'Nothing', ''],
  // Mode changes the agent asks for (set_execution_mode).
  ['plan-to-auto', 'Plan: start this plan in Auto', 'Mode', approval({
    name: 'set_execution_mode',
    arguments: { mode: 'auto', plan: {
      title: 'Move chat options and every row they open into the phone shelf, with swipes between views', goal: 'One bottom sheet for Chat options on phones.',
      criteria: 'Every row opens inside the sheet; desktop is unchanged.',
      checklist: [{ label: 'Open the sheet from the composer' }, { label: 'Swipe between views' }, { label: 'Check light and dark' }],
    } },
  })],
  ['ask-to-auto', 'Switch to Auto mode', 'Mode', approval({ name: 'set_execution_mode', arguments: { mode: 'auto' } })],
  // Tool approvals and the guards that hold a call.
  ['tool', 'Tool approval, with Remember', 'Tool approvals', approval({
    name: 'file_write', arguments: { path: 'notes/release.md', content: 'Release notes for 2.4' },
    remember: { agent_wide: true },
  })],
  ['repeat', 'Repeat guard: run it again?', 'Tool approvals', approval({
    name: 'email_send', arguments: { to: 'team@example.com', subject: 'Weekly report' }, repeat_of: 'call-41',
    repeat_warning: 'Approving sends this email a second time.', repeat_reason: 'The first send timed out before the server answered.',
  })],
  ['additional', 'Additional action after the one you asked for', 'Tool approvals', approval({
    name: 'git_push', arguments: { branch: 'chat-options-phone-shelf' }, new_intent_confirmation: true, separate_from: 'file_write',
  })],
  ['guard', 'Critical tool guard: did you ask for this?', 'Tool approvals', approval({
    name: 'shell_exec', arguments: { command: 'rm -rf build/' }, guard_hold: true,
    guard: { line: 'No message from you in this chat asked for this command.' },
  })],
  ['messaging', 'Agent message, with saved permissions', 'Tool approvals', async (context) => {
    // Opening the permissions list resets its pending flag, so it opens before the approval shows.
    context.ui.messagingRoutes.open(context.session, true);
    approval({ name: 'message_session', arguments: { text: 'The weekly numbers are in.' },
      messaging_binding: { source_title: 'Options shelf lab', target_title: 'Weekly report', target_agent_id: 'reporter', delivery: 'queue' } })(context);
    await context.ui.messagingRoutes.refresh();
  }],
  // Access the agent asks for.
  ['credential', 'Private credential', 'Access', ({ ui, session }) => ui.showCredential({
    name: 'example_token', origin: 'https://example.com', requestId: id('a'), revision: 0,
    label: 'Example API token', createUrl: 'https://example.com/settings/tokens' }, session)],
  ['github', 'GitHub access: grant', 'Access', ({ ui, session }) => ui.showAccess({
    requestId: id('c'), mode: 'request', provider: 'github', credential: 'github_token', account: 'octocat',
    reason: 'Read the issues for this task.', grantsRevision: 0, grantId: '', reach: '',
    proposal: { scopeKind: 'repos', repos: ['octocat/app'], repo: '', branches: [], access: 'read' } }, session)],
  ['github-revoke', 'GitHub access: remove', 'Access', ({ ui, session }) => ui.showAccess({
    requestId: id('d'), mode: 'revoke', provider: 'github', credential: 'github_token', account: 'octocat', reason: '',
    grantsRevision: 0, grantId: 'e'.repeat(32), reach: 'octocat/app, read only', proposal: {} }, session)],
  ['site', 'Browser: allow a site', 'Access', ({ ui, session }) => ui.showSite({
    requestId: id('1'), host: 'example.com', reason: 'Check the pricing page you asked about.' }, session)],
  // Runs that stopped or wait.
  ['recovery', 'Run recovery: an interrupted tool call', 'Runs', ({ ui }) => ui.showRun({
    run: { id: 'lab-recovery', status: 'recovery', uncertain: true, pending: {
      id: 'i-7', call_id: 'call_7', name: 'browser_action', arguments: { action: 'click', target: 'Submit order' },
      failure: { version: 1, stage: 'response_read', code: 'io_failure', delivery: 'possibly_sent', elapsed_ms: 30000, tool: 'browser_action', call_id: 'call_7' } } },
    active: { id: 'lab-recovery' }, canControl: true, expanded: new Set(), renderRecovery: createRecoveryDetails, cancel: quiet, recover: quiet })],
  ['waiting', 'Run waiting for someone else to approve', 'Runs', ({ ui }) => ui.showRun({
    run: { id: 'lab-waiting', status: 'waiting_approval', pending: { arguments: {}, can_decide: false } }, canControl: false })],
  ['send-error', 'Message not sent', 'Runs', ({ ui }) => ui.showSendError({ message: 'The model is unavailable. Try again in a moment.', retry: quiet })],
  // Notices.
  ['repository', 'Repository status (administrators)', 'Notices', ({ root }) =>
    repositoryNoticeRenderer(root)('The workspace has 3 unsaved changes and is 2 commits ahead of main.')],
  ['notification', 'App notification with Undo', 'Notices', () => showNotification({
    key: 'lab-notification', title: 'Usage history cleared for Opus', message: 'Earlier usage is hidden from the graph and the model table.',
    actions: [{ label: 'Undo', kind: 'approve', run: quiet }], timeout: 0 })],
  ['hints', 'Tools notice and message allowance lines', 'Notices', ({ band }) => {
    hint(band, 'chat-privacy-notice', 'Sample tools notice: this agent has no saved tool levels yet.');
    hint(band, 'chat-allowance-hint', '3 of 20 messages left (rolling 24h)');
  }],
];

/* The band's server lines (chat/session/server-notices.js); made here, as that module makes them,
   where the lab's session has not mounted them. */
function hint(band, name, text) {
  if (!band) return;
  let node = band.querySelector('#' + name);
  if (!node) {
    node = Object.assign(document.createElement('p'), { id: name, className: 'chat-band-hint' });
    node.setAttribute('role', 'status');
    node.dataset.labMade = '';
    band.prepend(node);
  }
  node.textContent = text;
  node.hidden = false;
  node.dataset.lab = '';
}

/* Stand-in for the chat's request(): the saved messaging permissions for the messaging view, and a
   plain success for anything a button sends. */
async function request(path) {
  if (path.endsWith('/messaging-routes')) {
    return { routes: [{ key: 'route-1', revision: 1, target_title: 'Weekly report', scope: { target_session_id: 'lab-weekly' } }] };
  }
  return { saved: true, routes: [] };
}

let current = null;

/** Draws view `viewId` above the composer of the chat mounted in `host`, replacing the last one. */
export async function showAbove(host, viewId, session) {
  current?.();
  current = null;
  const view = VIEWS.find(([key]) => key === viewId);
  const panel = host.querySelector('#chat-action-panel');
  if (!view?.[3] || !panel) return;
  const band = panel.closest('.chat-footer-notices');
  const slot = document.createElement('div');
  slot.className = 'lab-above';
  panel.prepend(slot);
  // The lab's own panel instance reads its slot as the band's #chat-action-panel and everything else
  // from the chat, so the height cap measures the real header and composer.
  const root = { querySelector: (selector) => (selector === '#chat-action-panel' ? slot : host.querySelector(selector)), ownerDocument: document };
  const note = (message) => console.info('lab panel:', message);
  const ui = mountChatActionPanel({ root, guard: (fn) => async (...args) => { try { return await fn(...args); } catch (error) { note(error.message); } }, request, note });
  current = () => {
    ui.destroy();
    slot.remove();
    document.querySelectorAll('[data-notification-key="lab-notification"]').forEach((node) => node.remove());
    band?.querySelectorAll('.chat-band-hint[data-lab]').forEach((node) => {
      if ('labMade' in node.dataset) { node.remove(); return; }
      node.textContent = ''; node.hidden = true; delete node.dataset.lab;
    });
  };
  try {
    await view[3]({ ui, slot, root, band, session });
  } catch (error) {
    note(error.message);
  }
}
