// The chat configurator's sample conversation: one fixed session that shows every transcript
// element, with each message saying which element it is. `panel` adds one pop-up card and the
// message that goes with it. Static data only: nothing here is read from or sent to a session.

export const PREVIEW_SESSION = 'preview-session';
export const PREVIEW_USER = 'preview-user';

// The pop-up cards the configurator can show, in the order its buttons list them.
export const PANELS = [
  ['approval', 'Tool approval'],
  ['messaging', 'Messaging approval'],
  ['waiting', 'Run waiting for someone else'],
  ['credential', 'Credential request'],
  ['site', 'Site access request'],
  ['access', 'Git access request'],
  ['access-revoke', 'Git access removal'],
  ['question', 'Agent question'],
  ['form', 'Agent form'],
  ['host', 'Host request'],
  ['signin', 'Sign-in panel'],
  ['recovery', 'Run recovery'],
  ['error', 'Failed run'],
  ['send-error', 'Message not sent'],
  ['empty', 'Empty chat'],
];

const T = 1765400000;
const HEX = 'a'.repeat(64);

function message(seq, role, content, extra = {}) {
  return { id: 'pm' + seq, seq, role, content, created_at: T + seq * 30, turn_id: 'pt' + Math.ceil(seq / 2), ...extra };
}

/* The base conversation: user and agent bubbles, markdown with a code block and a table, an
   attachment, a background update, a system line; the activity group (tool calls, thinking,
   compaction, model fallback) attaches after the first message (elements/index.js). */
function baseMessages() {
  return [
    message(1, 'user', 'This is your message bubble. It shows what the person types, like this question.', {
      attachments: [{ id: 'pa1', name: 'screenshot.png', media_type: 'image/png' }],
    }),
    message(2, 'assistant', 'This is the agent’s message bubble. The group above it holds the agent’s '
      + 'activity: thinking updates, tool calls (done and failed), a compaction and a model fallback. Tap it to open it.\n\n'
      + '## A heading in a reply\n\nReplies can hold **bold** and *italic* text, `inline code`, [a link](#) and lists:\n\n'
      + '- a first point\n- a second point\n\nA code block:\n\n```js\nconst look = "this is a code block";\n```\n\n'
      + 'And a table:\n\n| Element | Shows |\n|---|---|\n| Bubble | A message |\n| Card | A tool call |', { run_id: 'sample' }),
    message(3, 'assistant', 'This message holds a large table, wider and longer than the bubble, so you can see how it '
      + 'scrolls sideways and how its rows read:\n\n' + bigTable(), { run_id: 'sample' }),
    message(4, 'user', 'A longer message from you, to show how the bubble wraps when the text runs over several lines '
      + 'and keeps going for a while before it ends.'),
    message(5, 'assistant', 'This is a background update: a sub-agent or a build reporting back while the agent works.', {
      run_id: 'pr2', message_kind: 'agent_message', author_name: 'Build helper',
    }),
    message(5, 'system', 'This is a system line, such as “Context compacted”.'),
  ];
}

function bigTable() {
  const columns = ['Region', 'Owner', 'Status', 'Opened', 'Updated', 'Priority', 'Estimate', 'Notes'];
  const rows = Array.from({ length: 12 }, (_, i) => [`Region ${i + 1}`, ['Ada', 'Grace', 'Linus', 'Ken'][i % 4],
    ['Open', 'In review', 'Blocked', 'Done'][i % 4], `2026-11-${String(i + 3).padStart(2, '0')}`, `2026-12-${String(i + 1).padStart(2, '0')}`,
    ['High', 'Medium', 'Low'][i % 3], `${(i % 5) + 1} days`, i % 3 ? 'Short note' : 'A longer note that makes this column wrap or scroll']);
  return [`| ${columns.join(' | ')} |`, `|${columns.map(() => '---').join('|')}|`, ...rows.map((row) => `| ${row.join(' | ')} |`)].join('\n');
}

// The task list and status band: display-only components the agent shows above the composer.
function baseComponents() {
  const row = (id, after, component) => ({ revision: 1, run_id: 'sample', created_at: T, after_seq: after, component: { id, lifecycle: {}, ...component } });
  const time = { prompt: 'This is a choice panel. When should the daily summary run?',
    options: [{ id: 'a', label: '08:00 (Recommended)' }, { id: 'b', label: '07:00' }, { id: 'c', label: '09:30' }] };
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
    row('p_tasks', 2, { type: 'todo_list', authority: 'display_only', title: 'To-do list panel',
      data: { items: [{ label: 'This is a finished task', done: true }, { label: 'This is a task still to do', done: false }] } }),
    row('p_status', 2, { type: 'status', authority: 'display_only', title: 'Status panel',
      data: { sections: [{ label: 'Compile', value: 'passed' }, { label: 'Tests', value: 'running' }] } }),
    row('p_choice', 3, { type: 'choice', authority: 'user_reply', title: 'Choice panel', data: time }),
    row('p_choice_done', 3, { type: 'choice', authority: 'user_reply', title: 'Choice panel: answered', data: time,
      lifecycle: { user_state: 'answered', answer: { option_id: 'b' } } }),
    row('p_form', 4, { type: 'form', authority: 'user_reply', title: 'Form panel: every field type',
      data: { prompt: 'This is a form panel with every kind of field.', fields: everyField } }),
    row('p_form_paged', 4, { type: 'form', authority: 'user_reply', title: 'Form panel: paged',
      data: { prompt: 'This form shows one question per page.', fields: everyField.slice(0, 3), paged: true } }),
    row('p_form_done', 5, { type: 'form', authority: 'user_reply', title: 'Form panel: answered with a comment',
      data: { prompt: 'This form was answered.', fields: everyField.slice(4, 6) },
      lifecycle: { user_state: 'answered', answer: { values: { room: 'Double', meal: 'None' }, comments: { meal: 'We eat out.' } } } }),
    row('p_form_gone', 5, { type: 'form', authority: 'user_reply', title: 'Form panel: dismissed',
      data: { prompt: 'This form was dismissed.', fields: everyField.slice(0, 2) }, lifecycle: { user_state: 'dismissed' } }),
  ];
}

const PANEL_PARTS = {
  approval: () => ({
    messages: [message(8, 'assistant', 'This message asks for approval: the card below the transcript lets you approve or deny the tool call.', { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'waiting_approval',
      pending: { id: 'pap1', name: 'shell_exec', arguments: { cmd: 'ls -la' }, can_decide: true, remember: null } }],
  }),
  messaging: () => ({
    messages: [message(8, 'assistant', 'This message asks to send a message to another chat: the card below asks you to approve it.', { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'waiting_approval',
      pending: { id: 'pap2', name: 'message_session', arguments: {}, can_decide: true, remember: null,
        messaging_binding: { source_title: 'Preview', target_title: 'Weekly report', target_agent_id: 'shared_default', delivery: 'queue' } } }],
  }),
  waiting: () => ({
    messages: [message(8, 'assistant', 'This message waits for someone else to approve: the card below says who it is waiting for.', { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'waiting_approval',
      pending: { id: 'pap3', name: 'file_write', arguments: {}, can_decide: false, waiting_message: 'Waiting for the chat owner to approve file_write' } }],
  }),
  'access-revoke': () => ({
    messages: [message(8, 'assistant', 'This message offers to remove Git access: the card below asks you to confirm.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'access_grant', mode: 'revoke', actor_id: PREVIEW_USER, session_id: '00000000-0000-4000-8000-000000000000',
      request_id: HEX, grants_revision: 0, provider: 'github', credential: 'github', account: 'octocat', grant_id: 'e'.repeat(32), reach: 'octocat/app, read only' } },
  }),
  'send-error': () => ({}),
  credential: () => ({
    messages: [message(8, 'assistant', 'This message asks for a credential: the card below asks you to enter it.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'credential', actor_id: PREVIEW_USER, session_id: PREVIEW_SESSION, agent_id: 'preview',
      credential_name: 'github_token', credential_origin: 'https://github.com', credential_label: 'GitHub token', request_id: HEX, expected_revision: 0 } },
  }),
  site: () => ({
    messages: [message(8, 'assistant', 'This message asks to open a website: the card below asks you to allow the site.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'site_allow', actor_id: PREVIEW_USER, request_id: HEX, host: 'example.com', reason: 'Read the docs' } },
  }),
  access: () => ({
    messages: [message(8, 'assistant', 'This message asks for Git access: the card below asks you to grant it.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'access_grant', actor_id: PREVIEW_USER, session_id: '00000000-0000-4000-8000-000000000000',
      request_id: HEX, grants_revision: 0, provider: 'github', credential: 'github', reason: 'Push the fix',
      proposal: { scope_kind: 'repos', repos: ['me/app'], access: 'read_write' } } },
  }),
  question: () => ({
    messages: [message(8, 'assistant', 'This message asks you a question: the panel below lets you pick an answer.', { run_id: 'pr3' })],
    components: [{ revision: 2, run_id: 'pr3', created_at: T, after_seq: 8, component: { id: 'p_choice', type: 'choice', authority: 'user_reply',
      title: 'Agent question', data: { prompt: 'This is a question panel. Which option?', options: [{ id: 'a', label: 'First option' }, { id: 'b', label: 'Second option' }] }, lifecycle: {} } }],
  }),
  form: () => ({
    messages: [message(8, 'assistant', 'This message asks you to fill in a form: the panel below holds its fields.', { run_id: 'pr3' })],
    components: [{ revision: 2, run_id: 'pr3', created_at: T, after_seq: 8, component: { id: 'p_form', type: 'form', authority: 'user_reply',
      title: 'Agent form', data: { prompt: 'This is a form panel.', fields: [{ name: 'email', label: 'Email', type: 'text', required: true },
        { name: 'note', label: 'Note', type: 'text' }] }, lifecycle: {} } }],
  }),
  // A host request is decided on the Host Admin page; in the chat the agent reports it waiting.
  host: () => ({
    messages: [message(8, 'assistant', 'This message files a host request: the status panel below shows it waiting for an administrator on the Host Admin page.', { run_id: 'pr3' })],
    components: [{ revision: 2, run_id: 'pr3', created_at: T, after_seq: 8, component: { id: 'p_host', type: 'status', authority: 'display_only',
      title: 'Host request', data: { sections: [{ label: 'Action', value: 'Restart webagent-dev-v3' }, { label: 'Status', value: 'Waiting for approval on Host Admin' }] }, lifecycle: {} } }],
  }),
  // The sign-in panel itself is a dialog (preview.js opens it); the message sits behind it.
  signin: () => ({
    messages: [message(8, 'assistant', 'This message needs you signed in: the website widget asks with the sign-in panel in front of the chat.', { run_id: 'pr3' })],
  }),
  recovery: () => ({
    messages: [message(8, 'assistant', 'This message stopped partway: the card below offers to run again or end the run.', { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'recovery', uncertain: true, error: 'The worker restarted during a tool call' }],
  }),
  error: () => ({
    messages: [message(8, 'notice', { status: 'failed', error: 'This is a failed-run notice', guidance: 'Write a new message to continue.' }, { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'failed', error: 'This is a failed-run notice' }],
  }),
};

/** The snapshot GET /sessions/{id}?tail=1 answers for the sample, with `panel` shown. */
export function sampleSnapshot(panel = '', agentId = 'preview') {
  const empty = panel === 'empty';
  const part = PANEL_PARTS[panel]?.() || {};
  const messages = empty ? [] : [...baseMessages(), ...(part.messages || [])];
  return {
    session: { id: PREVIEW_SESSION, agent_id: agentId, title: 'Preview', history_revision: 1 },
    messages,
    first_seq: messages.length ? 1 : 0,
    last_seq: messages.length,
    runs: [{ id: 'sample', session_id: PREVIEW_SESSION, agent_id: agentId, status: 'completed' },
      { id: 'pr2', session_id: PREVIEW_SESSION, agent_id: agentId, status: 'completed' },
      // The run still answering the last message: Working…, the typing dots and Stop.
      ...(empty ? [] : [{ id: 'plive', session_id: PREVIEW_SESSION, agent_id: agentId, status: 'running', created_at: T }]), ...(part.runs || [])],
    run_cursor: 'preview',
    components: empty ? [] : [...baseComponents(), ...(part.components || [])],
    component_revision: 1,
    app_view: part.app_view || null,
    look_version: '',
    live_update: null,
  };
}
