// The chat configurator's sample conversation: one fixed session that shows every transcript
// element, with each message saying which element it is. `panel` adds one pop-up card and the
// message that goes with it. Static data only: nothing here is read from or sent to a session.

export const PREVIEW_SESSION = 'preview-session';
export const PREVIEW_USER = 'preview-user';

// The pop-up cards the configurator can show, in the order its buttons list them.
export const PANELS = [
  ['approval', 'Tool approval'],
  ['credential', 'Credential request'],
  ['site', 'Site access request'],
  ['access', 'Git access request'],
  ['question', 'Agent question'],
  ['form', 'Agent form'],
  ['host', 'Host request'],
  ['signin', 'Sign-in panel'],
  ['recovery', 'Run recovery'],
  ['error', 'Failed run'],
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
    message(3, 'user', 'A longer message from you, to show how the bubble wraps when the text runs over several lines '
      + 'and keeps going for a while before it ends.'),
    message(4, 'assistant', 'This is a background update: a sub-agent or a build reporting back while the agent works.', {
      run_id: 'pr2', message_kind: 'agent_message', author_name: 'Build helper',
    }),
    message(5, 'system', 'This is a system line, such as “Context compacted”.'),
  ];
}

// The task list and status band: display-only components the agent shows above the composer.
function baseComponents() {
  return [
    { revision: 1, run_id: 'sample', created_at: T, after_seq: 2, component: { id: 'p_tasks', type: 'todo_list', authority: 'display_only',
      title: 'Task list', data: { items: [{ label: 'This is a finished task', done: true }, { label: 'This is a task still to do', done: false }] }, lifecycle: {} } },
  ];
}

const PANEL_PARTS = {
  approval: () => ({
    messages: [message(6, 'assistant', 'This message asks for approval: the card below the transcript lets you approve or deny the tool call.', { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'waiting_approval',
      pending: { id: 'pap1', name: 'shell_exec', arguments: { cmd: 'ls -la' }, can_decide: true, remember: null } }],
  }),
  credential: () => ({
    messages: [message(6, 'assistant', 'This message asks for a credential: the card below asks you to enter it.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'credential', actor_id: PREVIEW_USER, session_id: PREVIEW_SESSION, agent_id: 'preview',
      credential_name: 'github_token', credential_origin: 'https://github.com', credential_label: 'GitHub token', request_id: HEX, expected_revision: 0 } },
  }),
  site: () => ({
    messages: [message(6, 'assistant', 'This message asks to open a website: the card below asks you to allow the site.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'site_allow', actor_id: PREVIEW_USER, request_id: HEX, host: 'example.com', reason: 'Read the docs' } },
  }),
  access: () => ({
    messages: [message(6, 'assistant', 'This message asks for Git access: the card below asks you to grant it.', { run_id: 'pr3' })],
    app_view: { revision: 1, request: { destination: 'access_grant', actor_id: PREVIEW_USER, session_id: '00000000-0000-4000-8000-000000000000',
      request_id: HEX, grants_revision: 0, provider: 'github', credential: 'github', reason: 'Push the fix',
      proposal: { scope_kind: 'repos', repos: ['me/app'], access: 'read_write' } } },
  }),
  question: () => ({
    messages: [message(6, 'assistant', 'This message asks you a question: the panel below lets you pick an answer.', { run_id: 'pr3' })],
    components: [{ revision: 2, run_id: 'pr3', created_at: T, after_seq: 6, component: { id: 'p_choice', type: 'choice', authority: 'user_reply',
      title: 'Agent question', data: { prompt: 'This is a question panel. Which option?', options: [{ id: 'a', label: 'First option' }, { id: 'b', label: 'Second option' }] }, lifecycle: {} } }],
  }),
  form: () => ({
    messages: [message(6, 'assistant', 'This message asks you to fill in a form: the panel below holds its fields.', { run_id: 'pr3' })],
    components: [{ revision: 2, run_id: 'pr3', created_at: T, after_seq: 6, component: { id: 'p_form', type: 'form', authority: 'user_reply',
      title: 'Agent form', data: { prompt: 'This is a form panel.', fields: [{ name: 'email', label: 'Email', type: 'text', required: true },
        { name: 'note', label: 'Note', type: 'text' }] }, lifecycle: {} } }],
  }),
  // A host request is decided on the Host Admin page; in the chat the agent reports it waiting.
  host: () => ({
    messages: [message(6, 'assistant', 'This message files a host request: the status panel below shows it waiting for an administrator on the Host Admin page.', { run_id: 'pr3' })],
    components: [{ revision: 2, run_id: 'pr3', created_at: T, after_seq: 6, component: { id: 'p_host', type: 'status', authority: 'display_only',
      title: 'Host request', data: { sections: [{ label: 'Action', value: 'Restart webagent-dev-v3' }, { label: 'Status', value: 'Waiting for approval on Host Admin' }] }, lifecycle: {} } }],
  }),
  // The sign-in panel itself is a dialog (preview.js opens it); the message sits behind it.
  signin: () => ({
    messages: [message(6, 'assistant', 'This message needs you signed in: the website widget asks with the sign-in panel in front of the chat.', { run_id: 'pr3' })],
  }),
  recovery: () => ({
    messages: [message(6, 'assistant', 'This message stopped partway: the card below offers to run again or end the run.', { run_id: 'pr3' })],
    runs: [{ id: 'pr3', session_id: PREVIEW_SESSION, status: 'recovery', uncertain: true, error: 'The worker restarted during a tool call' }],
  }),
  error: () => ({
    messages: [message(6, 'notice', { status: 'failed', error: 'This is a failed-run notice', guidance: 'Write a new message to continue.' }, { run_id: 'pr3' })],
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
      { id: 'pr2', session_id: PREVIEW_SESSION, agent_id: agentId, status: 'completed' }, ...(part.runs || [])],
    run_cursor: 'preview',
    components: empty ? [] : [...baseComponents(), ...(part.components || [])],
    component_revision: 1,
    app_view: part.app_view || null,
    look_version: '',
    live_update: null,
  };
}
