// The ways an outside agent reaches this agent and the copyable addresses (docs/outside-agents/access.md,
// 8.2). Used by the card on the Abilities page (outside-access.js) and by "Connect your assistant" on
// a person's own Permissions & Actions page.
import { copyText } from '../../../components/models/clipboard.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';

export const WAYS = [
  { id: 'mcp_agent', title: 'Ask this agent (MCP)',
    hint: 'For Claude, ChatGPT and most other assistants. The assistant sends a message and this agent does the work and answers.' },
  { id: 'a2a', title: 'Ask this agent (A2A)',
    hint: 'The same, for software that uses the A2A protocol. Switch it on when that software asks for an A2A address.' },
  { id: 'mcp_tools', title: 'Use this agent’s tools directly (MCP)',
    hint: 'The assistant does the thinking itself and runs the tools this level has. This agent only carries them out.' },
];

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

// What each address is for. Both MCP ways share one: the person chooses on the page it opens.
const MCP = 'For Claude, ChatGPT and other MCP assistants';
const A2A = 'For software that speaks A2A';

/** Copyable addresses; `items` are {use, address}, an item without an address is left out. */
export function addressList(items) {
  const list = node('ul', 'oa-addresses');
  for (const { use, address: value } of items.filter(one => one.address)) {
    const item = node('li', 'oa-address');
    const address = node('code', 'oa-address-text', value);
    const copy = node('button', 'btn', 'Copy');
    copy.type = 'button';
    copy.setAttribute('aria-label', 'Copy the address: ' + use);
    const said = node('span', 'oa-address-said');
    said.setAttribute('role', 'status');
    copy.addEventListener('click', async event => {
      requestTouchVibration(event);
      try { await copyText(value); said.textContent = 'Copied.'; }
      catch {
        window.getSelection()?.selectAllChildren(address);
        said.textContent = 'Could not copy. The address is selected: copy it by hand.';
      }
    });
    item.append(node('span', 'oa-address-use', use), address, copy, said);
    list.append(item);
  }
  return list;
}

/** This agent's own addresses, from the server's {mcp, a2a}. */
export const ownAddresses = ({ mcp, a2a } = {}) => addressList([{ use: MCP, address: mcp }, { use: A2A, address: a2a }]);

/** "Connect your assistant" for a person's own page: null while nothing is open to them. */
export function buildConnectBlock(addresses) {
  if (!addresses?.mcp && !addresses?.a2a) return null;
  const block = node('section', 'members-section artifacts-section oa-connect');
  const head = node('div', 'members-section-header');
  head.append(node('span', 'members-section-title', 'Connect your assistant'));
  block.append(head, node('p', 'ac-hint', 'Use this agent from your own assistant. Add its address there (in Claude and ChatGPT, as a custom connector). '
    + 'It then opens a page of this app where you sign in and press Allow. After 30 days you allow it again. An app that asks for a token instead gets one from Create a token.'), ownAddresses(addresses));
  return block;
}
