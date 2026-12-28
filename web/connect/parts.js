// What the pages about an outside agent share: the page where a person connects one (view.js) and the page
// behind its links (../handover/): the app that asks, the agent it asks for, and the warning about an app
// that is not proven. Every name comes from the app or from an agent's owner, so it is only ever set as text.
import { brand } from '../shared-assets/brand/brand.js';
import { agentBackground, agentLetter } from '../components/agent-avatar/agent-avatar.js';
import { requestTouchVibration } from '../components/vibrate/vibrate.js';

const drawing = (size, body) => `<svg ${size} fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
const ARROW = drawing('width="68" height="16" viewBox="0 0 68 16"', '<path d="M2 8h58" stroke-dasharray="4 5"/><path d="M59 2l6 6-6 6"/>');
const QUESTION = drawing('width="30" height="30" viewBox="0 0 24 24"', '<path d="M9 9a3 3 0 1 1 4 2.8c-.7.3-1 .8-1 1.7M12 17h.01"/>');

export function node(tag, text, className) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (className) element.className = className;
  return element;
}

export function button(label, press, className = 'btn') {
  const element = node('button', label, className);
  element.type = 'button';
  element.addEventListener('click', requestTouchVibration);
  element.addEventListener('click', press);
  return element;
}

export const middle = (text) => node('p', text, 'connect-quiet connect-middle');
export const warning = (text) => node('p', text, 'connect-warning');

/** The picture of the asking app. `icon` is null until the server has it and '' when there is none. */
export function appTile(client, icon) {
  const tile = node('span', '', 'connect-icon');
  tile.setAttribute('role', 'img');
  tile.setAttribute('aria-label', client.checked ? client.host : 'Unverified app');
  if (!client.checked) tile.innerHTML = QUESTION;
  else if (icon) tile.append(Object.assign(node('img'), { alt: '', src: icon }));
  else if (icon === '') tile.textContent = agentLetter({ name: client.host });
  return tile;
}

function logo() {
  const tile = node('span', '', 'connect-icon');
  tile.append(Object.assign(node('img'), { alt: brand.name, src: new URL('../shared-assets/brand/icon.svg', import.meta.url).href }));
  return tile;
}

/** The row of icons: the asking app, an arrow and the agent, or this product alone while neither is known. */
export function icons({ client, agent, icon }) {
  const row = node('div', '', 'connect-icons');
  if (!client) {
    row.append(logo());
    return row;
  }
  const arrow = node('span', '', 'connect-arrow');
  arrow.innerHTML = ARROW;
  const target = node('span', '', 'connect-target');
  if (agent) {
    const tile = node('span', '', 'connect-icon');
    tile.style.background = agentBackground(agent);
    tile.style.color = '#fff';
    tile.textContent = agentLetter(agent);
    target.append(tile, node('small', `by ${brand.name}`));
  } else target.append(logo());
  row.append(appTile(client, icon), arrow, target);
  return row;
}

/** Only the address of a published document is proven; a name is always a claim. */
export const unverified = (client) => (client.checked ? null
  : warning(`We could not verify this app. It says its name is “${client.name}”. Continue only if you started this yourself.`));

/** A page with nothing about one app: this product's picture, a title, what to do, and what is pressed. */
export function plainPage(host, title, text, ...more) {
  host.replaceChildren(...[icons({}), node('h1', title), text && middle(text), ...more].filter(Boolean));
}
