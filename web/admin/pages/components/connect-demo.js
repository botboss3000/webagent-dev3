// The page where a person connects an outside agent (connect/view.js), with sample agents and answers
// made here: nothing is asked of the server or sent.
import { createAccountSignIn } from '../../../components/account-sign-in/account-sign-in.js';
import { mountConnect } from '../../../connect/view.js';

const AGENTS = [
  { name: 'Basil & Ember', short_name: 'basil-ember', description: 'Restaurant host: tables and menu', avatar_color: '#B45309', visitors: true },
  { name: 'Harbor Vet Clinic', short_name: 'harbor-vet-clinic', description: 'Appointments and pet questions', avatar_color: '#0F766E', visitors: true },
  { name: 'Workshop helper', short_name: 'workshop-helper', description: 'Your own assistant', avatar_color: '#1D4ED8', yours: true, tools: true },
];
// What the server would fetch from the asking app's own site.
export const APP_ICON = 'data:image/webp;base64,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';
const STARTS = [['Common link', { common: true }], ['One agent’s link', {}], ['Unverified app', { common: true, unverified: true }]];

/** The answers of the consent routes for one start of the demonstration. */
function samples({ common = false, unverified = false }) {
  let user = '';
  const client = { name: 'Claude', host: 'claude.ai', return_host: 'claude.ai', loopback: false, checked: !unverified };
  const routes = {
    '/oauth/consent/icon': () => ({ icon: APP_ICON }),
    '/oauth/consent/agents': ({ search }) => ({ agents: AGENTS.filter((agent) => (user ? agent.visitors || agent.yours : agent.visitors)
      && (search ? agent.name.toLowerCase().includes(search.toLowerCase()) : agent.yours)) }),
    '/oauth/consent/preview': ({ agent: short = common ? '' : 'basil-ember', way = 'mcp_agent' }) => {
      const agent = AGENTS.find((one) => one.short_name === short);
      const shown = { client, common, agent, way, ways: user && agent?.tools ? ['mcp_agent', 'mcp_tools'] : ['mcp_agent'],
        level: 'Operator', administrator: user === 'admin', guard_on: true, request: 'sample', ends_at: Date.now() / 1000 + 30 * 86400 };
      if (user) shown.account = { username: user };
      return { ...shown, state: !agent ? 'choose' : user ? 'ready' : 'sign_in', visitor: Boolean(agent?.visitors) };
    },
    '/oauth/consent/visitor': () => ({}),
    '/oauth/consent/approve': () => ({}),
  };
  return { call: async (path, _method, body) => routes[path](body), signIn: (name) => { user = name || 'admin'; } };
}

/** The demonstration: a row that picks where it starts, and the page itself. */
export function connectDemo() {
  const host = document.createElement('div');
  const hint = Object.assign(document.createElement('p'), { className: 'card-hint', textContent:
    'What people see when an assistant such as Claude asks for an agent. Nothing is sent. Agents and accounts are samples: any name signs in, and please don’t type a real password.' });
  const bar = Object.assign(document.createElement('div'), { className: 'g-row g-connect-starts' });
  bar.setAttribute('role', 'group');
  bar.setAttribute('aria-label', 'Start from');
  const begin = (start) => {
    bar.childNodes.forEach((press, at) => press.setAttribute('aria-pressed', String(STARTS[at][1] === start)));
    const page = Object.assign(document.createElement('div'), { className: 'connect' });
    host.lastChild.replaceWith(page);
    const { call, signIn } = samples(start);
    mountConnect({
      main: page, query: '', call, returnAfter: 0, go: () => begin(start),
      signInForm: (options) => createAccountSignIn({ ...options, forgot: false, sample: (name) => { signIn(name); void options.onSignedIn(); } }).element,
    });
  };
  for (const [label, start] of STARTS) {
    const press = Object.assign(document.createElement('button'), { type: 'button', className: 'btn', textContent: label });
    press.addEventListener('click', () => begin(start));
    bar.append(press);
  }
  host.append(hint, bar, document.createElement('div'));
  begin(STARTS[0][1]);
  return host;
}
