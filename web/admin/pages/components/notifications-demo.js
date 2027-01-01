// Notifications on the Components page: every kind as the card that pops up in the open app, drawn by the
// app's own card (shell/pops/card.js), and as a device shows it. Nothing is asked of the server or sent.
// The words of the device buttons are those of the notification worker (push/worker.js); its test compares them.
import { brand } from '../../../shared-assets/brand/brand.js';
import { applyChatLook } from '../../../components/appearance/chat-look.js';
import { copyLook } from '../../../components/appearance/panel-look.js';
import { createCard } from '../../../shell/pops/card.js';
import { node, paragraph, withChoices } from './sample-tools.js';

const AGENT = { id: 'sample', name: 'Basil & Ember', avatar_color: '#B45309' };
const LOOK = { theme: { base: { light: '#1d3a2f', dark: '#1d3a2f' }, accent: { light: '#7fd1a5', dark: '#7fd1a5' } } };
const press = (label, said, main = false) => ({ label, main, run: async () => said });

// A question with one or two short options has those as its buttons; any other has Answer.
const TABLES = ['By the window', 'On the terrace'];

// `says` and `buttons` are what a device gets; `ways` what the card offers.
export const KINDS = {
  approval: { name: 'Needs your approval', item: { type: 'needs', agent: AGENT, severity: 'warning', title: 'Saturday booking', text: 'Needs your approval: Send email.' },
    ways: { detail: 'to: dana@example.com, subject: Your table on Saturday', buttons: [press('Approve', 'Approved', true), press('Deny', 'Denied')] },
    says: ['Saturday booking', 'Needs your approval: Send email.'], buttons: ['Review', 'Deny'] },
  question: { name: 'Asks a question', item: { type: 'needs', agent: AGENT, severity: 'warning', title: 'Saturday booking', text: 'Asks you: Which table do you want?' },
    ways: { buttons: [...TABLES.map((table) => press(table, 'Answered'))] },
    says: ['Saturday booking', 'Asks you: Which table do you want?'], buttons: TABLES },
  help: { name: 'Somebody asks for a person', item: { type: 'help', agent: AGENT, severity: 'warning', title: 'Robin asks for a person', text: 'A question about a refund' },
    ways: { buttons: [], reply: { label: 'Join and reply', send: async () => 'Sent' } },
    says: [AGENT.name, 'Someone in a chat asks for a person.'], buttons: ['Join the chat'] },
  finished: { name: 'Finished', item: { type: 'finished', agent: AGENT, title: 'Weekly menu', text: 'Finished: the menu for next week is ready.' }, later: true,
    says: ['Weekly menu', 'Finished: the menu for next week is ready.'], buttons: ['See the result', 'Remind me in 1 hour'] },
  together: { name: 'Several finished', item: { type: 'finished', agent: AGENT, title: 'Weekly menu', text: 'Finished: the menu is ready.', count: 3 }, later: false,
    says: [AGENT.name, 'Finished 3 tasks. Newest: Weekly menu. Finished: the menu is ready.'], buttons: ['See all'] },
  failed: { name: 'Failed', item: { type: 'failed', agent: AGENT, severity: 'critical', title: 'Order flour', text: 'Could not do it: the shop did not answer.' }, later: true,
    says: ['Order flour', 'Could not do it: the shop did not answer.'], buttons: ['See what happened', 'Remind me in 1 hour'] },
  model: { name: 'Model problem', item: { type: 'model', severity: 'warning', title: 'A model is not working', text: `It affects ${AGENT.name}.` },
    says: [brand.name, 'Model problem: Sample model is not working.'], buttons: ['See the agents'] },
  message: { name: 'Message from the team', item: { type: 'message', title: 'Your question about invoices', text: 'New message from the team' },
    says: [brand.name, 'New message from the team: Your question about invoices'], buttons: ['Read it'] },
};
// An approval once the person allowed approving there.
const ALLOWED = { approval: { says: ['Saturday booking', 'Approve Send email? to: dana@example.com, subject: Your table on Saturday'], buttons: ['Approve', 'Deny'] } };

const kinds = { key: 'kind', label: 'About', options: Object.entries(KINDS).map(([id, { name }]) => [id, name]) };

// The look of a made-up agent, so the card is plainly not the app's.
async function wearSample(card) {
  const source = node('div');
  source.hidden = true;
  card.after(source);
  applyChatLook(source, LOOK);
  card.dataset.panel = 'popup';
  copyLook(source, card);
}

/** The pop-up card of each kind; Dismiss and answers only put the sample away. */
export function popUpDemo() {
  const host = node('div');
  void withChoices(host, [kinds], (stage, { kind }) => {
    const { item, ways, later } = KINDS[kind];
    const frame = node('div', 'g-notice-card');
    const gone = () => frame.replaceChildren(paragraph('card-note', 'Put away. Choose a kind to see it again.'));
    stage.append(frame);
    const card = createCard(item, { open: () => {}, close: gone, later: later ? async () => 'You will be reminded' : null, done: gone, wear: async () => {} });
    frame.append(card.element);
    if (item.agent) void wearSample(card.element);
    if (ways) card.offer({ buttons: [], ...ways });
  });
  return host;
}

/** The same kinds as a device shows them. The buttons are drawn only: on a device the worker answers them. */
export function deviceDemo() {
  const host = node('div');
  void withChoices(host, [
    kinds,
    { key: 'device', label: 'On', options: [['android', 'Android'], ['computer', 'A computer'], ['iphone', 'iPhone or iPad']] },
    { key: 'allowed', label: 'Approve button on devices' },
  ], (stage, { kind, device, allowed }) => {
    const { says: [title, text], buttons } = (allowed && ALLOWED[kind]) || KINDS[kind];
    const note = node('div', 'g-device-note');
    note.dataset.device = device;
    const mark = Object.assign(node('img'), { src: '/web/shared-assets/brand/icon-192.png', alt: '', width: 34, height: 34 });
    const words = node('div', 'g-device-words');
    words.append(node('small', '', `${brand.name} · now`), node('strong', '', title), node('span', '', text));
    note.append(mark, words);
    if (device !== 'iphone') {
      const row = node('div', 'g-device-buttons');
      row.append(...buttons.map((label) => node('span', '', label)));
      note.append(row);
    }
    stage.append(note);
    if (device === 'iphone') stage.append(paragraph('card-note', 'An iPhone shows no buttons here. A tap opens the chat or page.'));
  });
  return host;
}
