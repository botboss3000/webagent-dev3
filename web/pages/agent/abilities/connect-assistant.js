// "Connect your assistant": the ways an outside agent reaches this agent and a copyable address for
// each (docs/outside-agents/access.md, 8.2). Used by the card on the Abilities page
// (outside-access.js) and on a person's own Permissions & Actions page.
import { copyText } from '../../../components/models/clipboard.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';

export const WAYS = [
  { id: 'mcp_agent', title: 'Ask this agent (MCP)', use: 'Ask this agent, from Claude, ChatGPT and other MCP assistants',
    hint: 'For Claude, ChatGPT and most other assistants. The assistant sends a message and this agent does the work and answers.' },
  { id: 'a2a', title: 'Ask this agent (A2A)', use: 'Ask this agent, from software that speaks A2A',
    hint: 'The same, for software that uses the A2A protocol. Switch it on when that software asks for an A2A address.' },
  { id: 'mcp_tools', title: 'Use this agent’s tools directly (MCP)', use: 'Use this agent’s tools directly, from MCP assistants',
    hint: 'The assistant does the thinking itself and runs the tools this level has. This agent only carries them out.' },
];

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** One copyable address per way in `addresses` ({way: address}). */
export function addressList(addresses) {
  const list = node('ul', 'oa-addresses');
  for (const way of WAYS.filter(item => addresses[item.id])) {
    const item = node('li', 'oa-address');
    const address = node('code', 'oa-address-text', addresses[way.id]);
    const copy = node('button', 'ac-btn', 'Copy');
    copy.type = 'button';
    copy.setAttribute('aria-label', 'Copy the address: ' + way.use);
    const said = node('span', 'oa-address-said');
    said.setAttribute('role', 'status');
    copy.addEventListener('click', async event => {
      requestTouchVibration(event);
      try { await copyText(addresses[way.id]); said.textContent = 'Copied.'; }
      catch {
        window.getSelection()?.selectAllChildren(address);
        said.textContent = 'Could not copy. The address is selected: copy it by hand.';
      }
    });
    item.append(node('span', 'oa-address-use', way.use), address, copy, said);
    list.append(item);
  }
  return list;
}

/** "Connect your assistant" for a person's own page: null while nothing is open to them. */
export function buildConnectBlock(addresses) {
  if (!WAYS.some(way => addresses?.[way.id])) return null;
  const block = node('section', 'members-section artifacts-section oa-connect');
  const head = node('div', 'members-section-header');
  head.append(node('span', 'members-section-title', 'Connect your assistant'));
  block.append(head, node('p', 'ac-hint', 'Use this agent from your own assistant. Add one of these addresses there (in Claude and ChatGPT, as a custom connector). '
    + 'It then opens a page of this app where you sign in and press Allow. After 30 days you allow it again.'), addressList(addresses));
  return block;
}
