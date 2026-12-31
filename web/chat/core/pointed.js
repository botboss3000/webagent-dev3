// Something the person pointed at on a website in the Browser page (docs/browser-page.md, "Pointing
// at something"). It goes with their message below the marker the website chat's page text uses, as one
// line of JSON; the chat shows it as a tag instead.

const MARKER = '\n\n[Untrusted page context selected by user]\n';
const SOURCE = 'browser_page';
const isPlace = (value) => value !== null && Object.keys(value).sort().join() === 'x,y' && typeof value.x === 'number' && typeof value.y === 'number';
/** Every field there may be, and its kind: a message with another one is shown as it is, so nothing goes unseen. */
const FIELDS = { source: 'string', url: 'string', title: 'string', role: 'string', name: 'string', text: 'string', position: 'object', tab: 'number', ref: 'number', persons_tab: 'boolean' };
const KINDS = {
  button: 'Button', link: 'Link', textbox: 'Text box', searchbox: 'Search box', combobox: 'List', listbox: 'List', checkbox: 'Checkbox',
  radio: 'Choice', switch: 'Switch', slider: 'Slider', spinbutton: 'Number', tab: 'Tab', menuitem: 'Menu item', option: 'Option',
  image: 'Picture', img: 'Picture', heading: 'Heading', cell: 'Table cell', table: 'Table', form: 'Form', list: 'List',
};

/** What the message carries for `element`, as the surface's `elementContext` (chat/session/session.js). */
export const carried = (element) => JSON.stringify({ source: SOURCE, ...element });

/** A message in two parts: { text, context }, the person's words and what came from a page. */
export function splitContext(message) {
  const at = String(message).indexOf(MARKER);
  return at < 0 ? { text: String(message), context: '' } : { text: message.slice(0, at), context: message.slice(at + MARKER.length) };
}

/** { text, context, element } when the message carries something pointed at, otherwise null. */
export function pointedIn(message) {
  if (typeof message !== 'string') return null;
  const { text, context } = splitContext(message);
  let element;
  try { element = JSON.parse(context); } catch { return null; }
  if (element?.source !== SOURCE || !/^https?:\/\//i.test(element.url)) return null;
  if (!Object.entries(element).every(([name, value]) => Object.hasOwn(FIELDS, name) && typeof value === FIELDS[name] && (name !== 'position' || isPlace(value)))) return null;
  return { text, context, element };
}

/** The element in a few words, such as "Button: Add to cart". */
export function tagText({ role = '', name = '', text = '' }) {
  const words = (name || text).replace(/\s+/g, ' ').trim();
  const kind = Object.hasOwn(KINDS, role) ? KINDS[role] : text ? 'Text' : 'Part of the page';
  return words ? `${kind}: ${words.length > 60 ? words.slice(0, 59) + '…' : words}` : kind;
}

/** The tag under a message; pressed, it asks the app to show the element again (agent-link.js). */
export function pointedTag(element, chat) {
  const tag = Object.assign(document.createElement('button'), { type: 'button', className: 'bubble-pointed', textContent: tagText(element) });
  tag.title = [element.url, element.title, element.role, element.name, element.text].filter(Boolean).join('\n');
  tag.addEventListener('click', () => {
    const { chatAgent, session } = chat()?.dataset ?? {};
    tag.dispatchEvent(new CustomEvent('agent-browser:point', { bubbles: true, detail: { agentId: chatAgent || 'shared_default', chat: session || '', element } }));
  });
  return tag;
}
