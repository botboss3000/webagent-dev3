// The lab's sample session: the configurator's sample conversation (chat/preview/sample.js)
// plus what the Chat options rows read, so every row has something to open: modes and models,
// the context layout, sub-agents, a task list, issues, artifacts, actions and Main Notes.
// Changes (a mode or model picked, a task ticked) are kept in memory until the page reloads.

import { PREVIEW_SESSION, PREVIEW_USER, sampleSnapshot } from '../../preview/sample.js';

export const SESSION = PREVIEW_SESSION;
const T = 1765400000;

const MODES = [
  { id: 'ask', label: 'Ask', description: 'Investigate, answer and recommend; tools that need approval ask first.' },
  { id: 'plan', label: 'Plan', description: 'Settle every decision in rounds of questions, then hand over the agreed plan.' },
  { id: 'auto', label: 'Auto', description: 'Work autonomously; tool calls do not ask for approval.' },
];

const MODELS = [
  { entry_id: null, label: 'Mode default · Claude Opus', display: 'Claude Opus', model: 'claude-opus', connected: true, roles: [],
    efforts: ['low', 'medium', 'high', 'max'], default_effort: 'high', provider_default_effort: 'high', vision: true },
  { entry_id: 'sonnet', label: 'Claude Sonnet', display: 'Claude Sonnet', model: 'claude-sonnet', connected: true, roles: [],
    efforts: ['low', 'medium', 'high'], default_effort: 'medium', provider_default_effort: 'medium', vision: true },
  { entry_id: 'haiku', label: 'Claude Haiku', display: 'Claude Haiku', model: 'claude-haiku', connected: true, roles: [],
    efforts: [], default_effort: null, provider_default_effort: null, vision: true },
];

// The newest call's context, as the context panel's own browser fixture measures one.
const USAGE = {
  latest: {
    context_controls: { bytes_per_token: 4, context_tokens: 200000, output_reserve_tokens: 16000 },
    context_layout: {
      schemas_bytes: 40000,
      instruction_bytes: 30000,
      instructions: [{ kind: 'prompt', bytes: 10000 }, { kind: 'skills', bytes: 12000 }, { kind: 'main_notes', bytes: 8000 }],
      history_bytes: 90000,
      history: [{ kind: 'summary', bytes: 30000 }, { kind: 'history', bytes: 60000, tail: true }],
      per_step_bytes: 0,
    },
  },
};

const step = (id, label, status, outcome = '') => ({ id, label, status, outcome });

function startState() {
  return {
    mode: { execution_mode: 'ask', revision: 1 },
    model: { entry_id: null, effort: null, revision: 1 },
    tasks: {
      revision: 3,
      list: { sections: [
        { id: 's1', title: 'Move Chat options into a bottom sheet on the phone', origin: 'user', status: 'open', summary: 'The sample task list.',
          steps: [step('s1.1', 'Map every popover the panel opens', 'done', 'Seven sections and four drill-ins'),
            step('s1.2', 'Build the sheet on the shared shelf', 'in_progress'), step('s1.3', 'Refine with feedback', 'open')] },
        { id: 's2', title: 'Keep the desktop popover as it is', origin: 'agent', status: 'open', steps: [step('s2.1', 'Check the desktop column', 'open')] },
      ] },
      requests: [],
    },
  };
}

const SUBAGENTS = [
  { id: SESSION, agent_id: '', title: 'Options shelf lab', parent_session_id: null },
  { id: 'lab-sub-1', agent_id: '', title: 'Read the shelf component', parent_session_id: SESSION },
  { id: 'lab-sub-2', agent_id: '', title: 'Check the phone layout', parent_session_id: SESSION },
];

const ISSUES = [
  { entry: 41, title: 'Popover covers the composer on short phones', status: 'open', kind: 'friction', feature: 'chat', here: 2, occurrences: 5 },
  { entry: 37, title: 'Back press closes the whole panel', status: 'resolved', kind: 'bug', feature: 'chat', here: 1, occurrences: 1 },
];

const ACTIONS = [
  { id: 'act-1', tool: 'git_push', state: 'completed', critical: true, created_at: T + 100, updated_at: T + 160, request_link: 'direct',
    requests: [{ label: 'R1', text: 'Push the work branch' }], arguments: { branch: 'chat-options-phone-shelf' } },
  { id: 'act-2', tool: 'publish_page', state: 'uncertain', critical: false, created_at: T + 200, request_link: 'none', arguments: { page: 'lab' } },
];

const ARTIFACTS = [
  { id: 'art-1', kind: 'note', title: 'Sheet design notes', revision: 1, updated_at: T + 300,
    sections: [{ label: 'Height', value: 'Up to 85% of the chat, never past 640px.' }, { label: 'Close', value: 'Drag the grip down, tap above the sheet, or press Back.' }] },
  { id: 'art-2', kind: 'report', title: 'Popover inventory', revision: 2, updated_at: T + 250,
    sections: [{ label: 'Rows', value: 'Attach, Mode, Model, the session details, Context, Chat configurator.' }] },
];

function mainNotes(agentId) {
  return {
    agent_id: agentId, session_id: null, revision: 4, can_manage: false,
    settings: { enabled: true, notes_name: 'Main Notes', chat_name: 'Main chat' },
    topics: {
      t1: { id: 't1', title: 'Phone layout', scope: 'How the chat behaves on a phone', entries: {
        e1: { id: 'e1', text: 'Options open from the lower edge on phones', state: 'done' },
        e2: { id: 'e2', text: 'Desktop keeps its popovers', state: 'in_progress' } } },
      t2: { id: 't2', title: 'Release checks', scope: 'Before a merge', entries: { e3: { id: 'e3', text: 'Test light and dark themes', state: 'open' } } },
    },
    proposals: {},
  };
}

/**
 * The fake transport mountChat takes for the lab's agent: every session request answers from
 * the sample, nothing is sent anywhere. `log(path, method)` hears requests the lab has no answer for.
 */
export function labTransport({ agentId, meta, log = () => {} }) {
  const state = startState();
  const base = '/sessions/' + SESSION;
  const controls = () => ({
    composer: { attachments: true, voice: false, attachment_limits: { max_file_size_mb: 20, max_per_message: 5 } },
    agent_id: agentId, model: { ...state.model }, models: MODELS, mode: { ...state.mode }, execution_modes: MODES, confirm_auto_mode: true,
  });
  const snapshot = () => {
    const data = sampleSnapshot('', agentId);
    data.session.title = 'Options shelf lab';
    // The sample's last run is still answering; the lab's chat sits idle, so Stop and the run clock stay away.
    data.runs = data.runs.map((run) => (run.status === 'running' ? { ...run, status: 'completed' } : run));
    data.task_list = state.tasks;
    data.artifacts = ARTIFACTS;
    return data;
  };
  async function request(path, method = 'GET', body) {
    const url = String(path);
    if (url.startsWith(base) || url.startsWith('/sessions/lab-sub-')) {
      const rest = url.startsWith(base) ? url.slice(base.length) : url.replace(/^\/sessions\/[^/?]+/, '');
      if (rest === '/controls') return controls();
      if (rest === '/mode' && method === 'PUT') { state.mode = { execution_mode: body.mode, revision: state.mode.revision + 1 }; return state.mode; }
      if (rest === '/model' && method === 'PUT') { state.model = { entry_id: body.entry_id ?? null, effort: body.effort ?? null, revision: state.model.revision + 1 }; return state.model; }
      if (rest === '/usage') return USAGE;
      if (rest === '/tree') return { sessions: SUBAGENTS.map((row) => ({ ...row, agent_id: agentId })) };
      if (rest === '/audit-launches') return { launches: [] };
      if (rest === '/first-message') return { text: 'Look at the chat panel on the phone and list every popover it opens.' };
      if (rest === '/tracker') return { entries: ISSUES };
      if (rest === '/actions') return { actions: ACTIONS };
      if (rest.startsWith('/tasks')) {
        if (method === 'POST' && body?.section) {
          const section = state.tasks.list.sections.find((row) => row.id === body.section.id);
          for (const change of body.steps || []) {
            const found = section?.steps.find((row) => row.id === change.id);
            if (found && change.status) found.status = change.status;
            else if (section && change.label) section.steps.push(step(`${section.id}.${section.steps.length + 1}`, change.label, 'open'));
          }
          state.tasks.revision += 1;
        }
        return { ...state.tasks, history: [] };
      }
      if (rest.includes('/runs/') && rest.includes('/logs')) return { events: [], cursor: 0, has_more: false };
      if (rest.includes('/administrator/notices')) return { notices: [] };
      if (rest.startsWith('/broker')) return { tasks: [] };
      if (rest === '' || rest.startsWith('?')) return snapshot();
      if (method === 'POST' && /\/messages$/.test(rest)) throw Object.assign(new Error('The lab sends nothing: this is its message-not-sent panel.'), { status: 503 });
      log(url, method);
      return {};
    }
    if (url === '/models/agents') return { agents: [{ id: agentId, name: meta.name, avatar_color: meta.avatar_color }] };
    if (url === '/models/agents/' + encodeURIComponent(agentId) + '/main-notes') return mainNotes(agentId);
    if (url.includes('/allowance')) return { limits: [] };
    if (url.startsWith('/sessions/stats') || url.startsWith('/sessions?')) return { sessions: [], flags: [], total: 0 };
    log(url, method);
    return {};
  }
  return {
    me: { user_id: PREVIEW_USER, user: 'lab', is_admin: true },
    request,
    createStream: () => ({ onmessage: null, onerror: null, onopen: null, addEventListener() {}, close() {} }),
    resolveAsset: () => '',
  };
}

/** /api/v3 requests the app makes outside the transport (fetch by absolute address). */
export function labApi(path) {
  if (path.startsWith('/auth/me')) return { csrf_token: 'lab', user: 'lab' };
  return null;
}
