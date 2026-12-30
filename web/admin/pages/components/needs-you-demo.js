// The page behind an outside agent's link (handover/panel-page.js) in each of its states, with samples and
// answers made here: nothing is asked of the server or sent, and no tab is closed.
import { showPanels } from '../../../handover/panel-page.js';
import { button, node, plainPage } from '../../../connect/parts.js';
import { APP_ICON } from './connect-demo.js';

const SESSION = '00000000-0000-4000-8000-000000000000';
const ME = { user_id: 'sample' };
const AGENT = { name: 'Basil & Ember', avatar_color: '#B45309' };
const view = (request) => ({ app_view: { revision: 1, request: { actor_id: ME.user_id, agent_id: 'sample', session_id: SESSION, request_id: 'a'.repeat(64), ...request } } });
const card = (type, title, data) => ({ components: [{ revision: 1, component: { id: 'sample', type, authority: 'user_reply', title, data } }] });
const KEY = view({ destination: 'credential', credential_name: 'SHOP_KEY', credential_label: 'Shop key', credential_origin: 'https://shop.example', expected_revision: 0 });
const STATES = [
  ['Question', card('choice', 'Table', { prompt: 'Which table do you want?', options: [{ id: 'a', label: 'By the window' }, { id: 'b', label: 'On the terrace' }] })],
  ['Form', card('form', 'Booking', { fields: [{ name: 'name', label: 'Name', type: 'text', required: true }, { name: 'guests', label: 'Guests', type: 'number' },
    { name: 'day', label: 'Day', type: 'select', options: ['Friday', 'Saturday'] }] })],
  ['Approval', { runs: [{ id: 'run', session_id: SESSION, agent_id: 'sample', status: 'waiting_approval',
    pending: { id: 'sample', name: 'file_write', call_id: 'c1', arguments: '{"path":"menu.md"}' } }] }],
  ['Credential', KEY],
  ['GitHub access', view({ destination: 'access_grant', provider: 'github', credential: 'github_token', account: 'octocat', mode: 'request', reason: 'Read the menu files.', grants_revision: 0,
    proposal: { scope_kind: 'repos', repos: ['octocat/menu'], access: 'read' } })],
  ['Website', view({ destination: 'site_allow', host: 'example.com', reason: 'Check the price list you asked about.' })],
  ['After Stop', { held: 'sample' }],
  ['Unverified app', { ...KEY, unverified: true }],
];

/** Shows `waits` in `page` as the server would report it, until something is answered. */
function opened(page, { held = null, unverified = false, ...waits }) {
  let over = false;
  const request = async (_path, method = 'GET') => {
    if (_path.endsWith('/icon')) return { icon: APP_ICON };
    if (method !== 'GET') { over = true; return { saved: true, routes: [] }; }
    return {
      session: { id: SESSION, agent_id: 'sample' }, access: { can_control: true }, runs: [], components: [], app_view: null, ...(over ? {} : waits),
      outside: { held: over ? null : held, followed: !unverified, name: 'Claude', host: 'claude.ai', checked: !unverified, agent: AGENT },
    };
  };
  return showPanels(page, { sessionId: SESSION, me: ME, request, visitor: true, full: button('Open the full chat', () => {}, 'connect-link'), failed: () => {}, close: () => {} });
}

/** The demonstration: a row that picks the state, and the page itself. */
export function needsYouDemo() {
  const host = node('div');
  const bar = node('div', '', 'g-row g-connect-starts');
  bar.setAttribute('role', 'group');
  bar.setAttribute('aria-label', 'What the assistant needs');
  let stop = () => {};
  const begin = (press, draw) => {
    stop();
    for (const one of bar.childNodes) one.setAttribute('aria-pressed', String(one === press));
    const page = node('div', '', 'connect handover-card');
    host.lastChild.replaceWith(page);
    stop = draw(page) || (() => {});
  };
  const draws = [
    ...STATES.map(([label, waits]) => [label, (page) => opened(page, waits)]),
    ['Signed out', (page) => plainPage(page, 'An assistant you connected needs you', 'Sign in to see what it needs.', button('Sign in', () => {}, 'btn btn-primary'))],
    ['Used link', (page) => plainPage(page, 'This link was already used', 'Ask your assistant for a new one.')],
  ];
  bar.append(...draws.map(([label, draw]) => {
    const press = button(label, () => begin(press, draw));
    return press;
  }));
  host.append(node('p', 'What people see when a connected assistant, such as Claude, needs an answer, an approval or a credential. Nothing is sent; please don’t type a real key.', 'card-hint'), bar, node('div'));
  begin(bar.firstChild, draws[0][1]);
  return host;
}
