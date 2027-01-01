// The ways an outside agent reaches this agent and the copyable addresses (docs/outside-agents/access.md,
// 8.2). Used by the Connections card (connections/outside-access.js, on the Connections page) and by
// "Connect your assistant" on a person's own Permissions & Actions page.
import { copyText } from '../../../components/models/clipboard.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';

export const WAYS = [
  { id: 'mcp_agent', title: 'Ask this agent (MCP)', hint: 'Claude, ChatGPT and most assistants.' },
  { id: 'a2a', title: 'Ask this agent (A2A)', hint: 'Software that asks for an A2A address.' },
  { id: 'mcp_tools', title: 'Use its tools (MCP)',
    hint: 'The assistant picks and runs the tools itself, also to change or send things. Only for people you trust.' },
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
    const address = node('code', 'ac-input ac-input-text', value);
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

/** This agent's own addresses, from the server's {common, mcp, a2a}; `common` is the app's own agent's. */
export const ownAddresses = ({ common, mcp, a2a } = {}) => addressList([{ use: 'This app (MCP)', address: common }, { use: MCP, address: mcp }, { use: A2A, address: a2a }]);

/** The person's own card: "Connect your assistant" with this agent's addresses, or "Connected Assistants" (a
 *  heading only, for the caller to fill) while no address is open to them. */
export function buildConnectCard(addresses) {
  const card = node('section', 'card record-card' + (addresses ? ' oa-connect' : ''));
  card.append(node('h2', 'card-title', addresses ? 'Connect Your Assistant' : 'Connected Assistants'));
  if (addresses) card.append(node('p', 'card-hint', 'Add the address there as a custom connector, then sign in here and press Allow.'), ownAddresses(addresses));
  return card;
}
