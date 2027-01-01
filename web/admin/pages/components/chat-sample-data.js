// The made-up chat behind the chat samples of the Components page: its agent, session, people and
// details, and a client that answers from here. No sample asks the server for anything.

const now = () => Math.floor(Date.now() / 1000);

export const AGENT = { id: 'sample-agent', name: 'Shop helper', avatar_color: '#0F766E' };
export const SESSION = { id: 'sample', agent_id: AGENT.id, agent_name: AGENT.name, title: 'Order 1042 delivery', notification: 'It should arrive on Thursday.', last_active_at: now() - 120 };

/** The chat client's calls the parts make; any other call answers with nothing. */
export function sampleClient(calls = {}) {
  const chosen = { model: 'large', effort: 'medium', mode: 'ask', revision: 0 };
  const own = {
    controls: async () => ({
      models: [
        { entry_id: null, label: 'App default', display: 'Default', model: 'sample-standard', connected: true, efforts: [], default_effort: '' },
        { entry_id: 'large', label: 'Sample large', display: 'Large', model: 'sample-large', connected: true, efforts: ['low', 'medium', 'high'], default_effort: 'medium' },
        { entry_id: 'small', label: 'Sample small', display: 'Small', model: 'sample-small', connected: false, efforts: [], default_effort: '' },
      ],
      model: { entry_id: chosen.model, effort: chosen.effort, revision: chosen.revision },
      execution_modes: [
        { id: 'ask', label: 'Ask', description: 'Investigate and recommend' },
        { id: 'plan', label: 'Plan', description: 'Agree the plan first' },
        { id: 'auto', label: 'Auto', description: 'Work without asking' },
      ],
      mode: { execution_mode: chosen.mode, revision: chosen.revision },
    }),
    model: async (_session, body) => { Object.assign(chosen, { model: body.entry_id, effort: body.effort || '', revision: chosen.revision + 1 }); },
    mode: async (_session, body) => { Object.assign(chosen, { mode: body.mode, revision: chosen.revision + 1 }); },
    // A context row needs a measured call; this chat has none yet.
    usage: async () => ({ latest: null }),
    peopleMessages: async () => ({ messages: PEOPLE_MESSAGES, first_seq: 1, last_seq: PEOPLE_MESSAGES.length }),
    writePeople: async (_session, { client_message_id: id, text }) => {
      const row = { id, seq: PEOPLE_MESSAGES.length + 1, author_id: 'ann', author_name: 'Ann', guest: false, kind: 'message', text, created_at: now() };
      return row;
    },
    ...calls,
  };
  return new Proxy(own, { get: (target, name) => (name in target || typeof name === 'symbol' || name === 'then' ? target[name] : async () => ({})) });
}

const PEOPLE_MESSAGES = [
  { seq: 1, id: 'p1', author_id: 'ann', author_name: 'Ann', guest: false, kind: 'message', text: 'Bo, can you confirm the address?', created_at: now() - 900 },
  { seq: 2, id: 'p2', author_id: 'bo', author_name: 'Bo', guest: true, kind: 'message', text: 'Yes, 12 Mill Lane.', created_at: now() - 600 },
];

/** Who is in the made-up chat, as the server tells its owner: `help` is ask, asked or joined. */
export async function peopleOf({ help = 'ask', links = true, unread = 0 } = {}) {
  const link = { id: 'link-1', mine: true, made_by_name: 'Ann', max_joins: 10, joins: 2, whole_history: false, created_at: now() - 3600, expires_at: now() + 86400, state: 'open' };
  const person = (user_id, display_name, role, more = {}) => ({ user_id, display_name, role, guest: false, joined_at: now() - 7200, ...more });
  const data = {
    policy: { shareable: true, help: true },
    help: { ask: { status: 'none' }, asked: { id: 'h1', status: 'pending', requested_at: now() - 300, taken_by: null, taken_at: null },
      joined: { id: 'h1', status: 'taken', requested_at: now() - 900, taken_at: now() - 300, taken_by: { user_id: 'cy', display_name: 'Cy' } } }[help],
    access: { can_send: true, can_control: true, can_invite: true, can_leave: false, can_remove: true, can_give_whole_history: true },
    people: { revision: 1, last_seq: PEOPLE_MESSAGES.length, unread: Number(unread), joined_can_invite: false, shown: true },
    history_from: false,
    links: { group_default: 10, group_max: 50 },
    participants: [person('ann', 'Ann', 'owner', { you: true }), person('bo', 'Bo', 'joined', { guest: true }), ...(help === 'joined' ? [person('cy', 'Cy', 'staff')] : [])],
    invitations: links ? [link] : [],
    staff: { available: true, may_join: false, closed: false, private: false, can_ask: help === 'ask', may_open: true, can_close: true, open_days: 7 },
  };
  return {
    session: 'sample', data, refresh: async () => {}, noticed() {},
    subscribe(listener) { listener(data); return () => {}; },
  };
}

/** What the server would answer for the made-up chat's details. */
export async function sampleRequest(path) {
  if (path.endsWith('/tree')) return { sessions: [{ id: 'sample-details', agent_id: AGENT.id, title: 'Order 1042 delivery', parent_session_id: null }, { id: 'sample-chat-options', agent_id: AGENT.id, title: 'Order 1042 delivery', parent_session_id: null },
    { id: 'sub-1', agent_id: AGENT.id, title: 'Read the invoices', parent_session_id: 'sample-details' }, { id: 'sub-2', agent_id: AGENT.id, title: 'Read the invoices', parent_session_id: 'sample-chat-options' }] };
  if (path.endsWith('/audit-launches')) return { launches: [] };
  if (path.endsWith('/first-message')) return { text: 'Read the twelve invoices and list the unpaid ones.' };
  if (path.endsWith('/tracker')) return { entries: [{ entry: 12, title: 'Tracking page loads slowly', status: 'open', kind: 'bug', feature: 'Orders', here: 1, occurrences: 3 }] };
  if (path.endsWith('/actions')) return { actions: [{ id: 'a1', tool: 'file_write', state: 'completed', created_at: now() - 300, args: { path: 'order.md' } }] };
  if (path.endsWith('/build-tasks')) return { tasks: path.includes('/sub-') ? [] : [{ task_id: 'shop-page', name: 'Shop page', status: 'running', updated_at: now() - 60 }] };
  if (path.includes('/build-tasks/')) return { now: now(), task: { task_id: 'shop-page', status: 'running', jobs: [{ job_id: 'a1b2c3d4-sample', kind: 'build', status: 'running', created_at: now() - 240, snapshot_at: now(),
    snapshot: { job_seconds: 240, job_normal: [300, 600], remaining_seconds: [60, 360], finished_stages: [{ id: '1', stage: 'prepare', seconds: 40, normal: [30, 60] }], running_stages: [{ id: '2', stage: 'tests', seconds: 200, normal: [180, 400] }], upcoming_stages: [{ id: '3', stage: 'install' }] } }] } };
  if (path.endsWith('/main-notes')) return { agent_id: AGENT.id, can_manage: false, ability_enabled: true, revision: 1, settings: { enabled: true, chat_name: 'Main chat', notes_name: 'Main Notes' }, session_id: null, proposals: {},
    topics: { orders: { id: 'orders', title: 'Orders', scope: 'agent', groups: [], entries: { e1: { id: 'e1', text: 'Tell Ann when order 1042 arrives', state: 'open' } } } } };
  if (path.endsWith('/tasks')) return { ...TASK_LIST, history: [] };
  return {};
}

const TASK_LIST = { revision: 1, requests: [], list: { sections: [{ id: 's1', title: 'Check the order', status: 'open', origin: 'user', requests: [], steps: [
  { id: 's1.1', label: 'Find the order', status: 'done' }, { id: 's1.2', label: 'Ask the carrier', status: 'in_progress' }] }] } };

/** The session details over the made-up answers, filled. */
export async function detailsOf(mountDetails, sessionId) {
  const details = mountDetails({
    sessionId, agentId: AGENT.id, request: sampleRequest, note() {}, sendText: async () => {}, openSession: async () => {}, canEdit: () => true, canControl: () => true,
  });
  details.update({ artifacts: [{ id: 'art-1', kind: 'document', title: 'Return label', updated_at: now() - 600, sections: [{ label: 'Address', value: '12 Mill Lane' }] }], task_list: TASK_LIST, runs: [] });
  // Every section reads its own answer; the last of them is in after a few turns of the event loop.
  await new Promise((resolve) => setTimeout(resolve, 50));
  return details;
}

// The messages of the message cards, by look.
const ago = (seconds) => Math.floor(Date.now() / 1000) - seconds;
const said = (role, content, more = {}) => ({ id: `sample-${role}`, seq: 1, role, content, created_at: ago(300), ...more });
const LONG_REPLY = '**Your order is on its way.**\n\nIt left the warehouse this morning:\n\n- two shirts\n- one scarf\n\nThe tracking code is `AB-1042`.';

export const USER_LOOKS = {
  plain: () => [said('user', 'Can you check my order?')],
  long: () => [said('user', Array.from({ length: 14 }, (_, line) => `Line ${line + 1} of a long message.`).join('\n'))],
  other: () => [said('user', 'I can take this one.', { author_id: 'bo', author_name: 'Bo' })],
  staff: () => [said('user', 'Hello, this is the shop.', { author_id: 'cy', author_name: 'Cy', author_staff: true })],
  withdrawn: () => [said('user', 'Never mind.', { withdrawn: true })],
};
export const AGENT_LOOKS = {
  plain: () => [said('assistant', LONG_REPLY)],
  after_stop: () => [said('assistant', 'I had already sent the letter.', { message_kind: 'after_stop' })],
  agent_message: () => [said('assistant', 'The report is ready.', { role: 'agent', message_kind: 'agent_message', author_name: 'Report helper' })],
  not_reviewed: () => [said('assistant', 'We open at nine.', { not_reviewed: true })],
};
export const NOTICE_LOOKS = {
  background: () => [said('agent', '', { message_kind: 'agent_message', platform_notice: { notices: [
    { source: 'sub_agent', title: 'Read the invoices', status: 'completed', reply: 'All twelve are paid.' },
    { source: 'build', title: 'Shop page', status: 'failed', reason: 'A test failed', reply: '' },
    { source: 'tool', title: 'Weekly export', status: 'slow', reply: '' },
  ] } })],
  stopped: () => [said('notice', { status: 'stopped' })],
  failed: () => [said('notice', { status: 'failed', error: 'The model did not answer' }, { run_id: 'run' })],
  resumable: () => [said('notice', { status: 'paused', guidance: 'It goes on by itself in a few minutes.', waits: true, can_stop: true, resumable: true }, { run_id: 'run' })],
  audit: () => [said('notice', { kind: 'audit', text: 'The build passed its audit. One label could be clearer.' })],
  system: () => [said('system', 'Ann joined the chat')],
};

/** Every made-up message the cards can show; chat-kinds.test.mjs compares their kinds with the chat's own list. */
export const sampleMessages = () => [USER_LOOKS, AGENT_LOOKS, NOTICE_LOOKS].flatMap((looks) => Object.values(looks).flatMap((make) => make()));
