// The samples of the chat's controls and elements on the Components page. Each is drawn by the chat's own
// code, in a real header or message box, on a made-up chat: nothing here reads or changes a real session.
// A part with settings gets the Chat designer's list of them under its sample (part-options.js).
//
// A new chat part adds its entry to `chatComponents` (web/components/components.js) and its sample here.

import { agentStylesOf, isLightTheme, seedChatConfig } from '../../../components/chat-config/chat-config.js';
import { paintSurface } from '../../../components/appearance/appearance.js';
import { appChatDocs, changedDocs, partOptionsList } from './part-options.js';
import { AGENT, detailsOf, peopleOf, sampleClient, sampleRequest, SESSION } from './chat-sample-data.js';
import { CHAT_BASE, COMPONENTS_BASE, chatModule, choiceRow, createStage, failed, firstValues, linkCss, node, paragraph, whenShown } from './sample-tools.js';

const css = (path) => linkCss(new URL(path, CHAT_BASE).href);
const SAMPLE_AGENT = 'components-page-sample';
// What a part tells the page around it; a sample keeps these to itself.
const KEPT = ['chat:note', 'chat:new-session', 'chat:session-shelf', 'chat:window', 'chat:attach-files'];
const TOLD = {
  'chat:new-session': 'In a chat, this starts a new session.',
  'chat:session-shelf': 'In a chat, this opens the list of sessions.',
  'chat:window': 'In a corner chat, this moves, minimizes, closes or docks the window.',
};

/* A made-up chat around one sample: what the chat's parts look for on the surface they are in. */
function sampleChat(stage, id, { state = {} } = {}) {
  const chat = node('div', 'g-chat');
  chat.dataset.session = `sample-${id}`;
  chat.dataset.chatMount = '';
  chat.dataset.chatPreview = '1';
  chat.chatAgentMeta = AGENT;
  chat.chatClient = sampleClient();
  chat.chatRequest = sampleRequest;
  const said = paragraph('card-note g-chat-said', '');
  said.setAttribute('role', 'status');
  for (const name of KEPT) {
    chat.addEventListener(name, (event) => {
      event.stopPropagation();
      said.textContent = event.detail?.message || (event.detail?.files ? 'In a chat, the chosen files wait in the message box.' : TOLD[name] || '');
    });
  }
  // Escape closes an open sharing panel, which listens on the document, and not this subpage with it.
  chat.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || !chat.querySelector('.chat-shelf')) return;
    event.stopPropagation();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
  });
  if (state.running) chat.classList.add('session-live');
  if (state.window) chat.dataset.chatWindow = 'yes';
  stage.append(chat, said);
  return chat;
}

/* Tells the controls of a drawn header or message box which agent, session and people they show. */
function introduce(chat, { help = 'ask', unread = 0 } = {}) {
  for (const part of chat.querySelectorAll('[data-chat-control], [data-composer-control]')) {
    part.showAgent?.(AGENT);
    part.showSession?.(SESSION, AGENT);
    part.showSharing?.({ share: true, help, people: true, unread: Number(unread) });
    part.showSection?.();
  }
  chat.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: {} } }));
}

const EMPTY = { left: [], center: [], right: [] };

/* The chat's header with the given rows of controls. */
async function drawHeader(chat, docs, rows) {
  css('header/header.css');
  css('header.css');
  const { mountChatHeader } = await chatModule('header/header.js');
  const doc = { ...docs['chat-header.json'], ...(rows ? { rows } : {}) };
  const head = node('div', 'chat-panel-head');
  chat.append(head);
  seedChatConfig({ agent: SAMPLE_AGENT, profile: 'desktop', docs: { 'chat-header.json': doc } });
  await mountChatHeader(head, 'desktop', SAMPLE_AGENT);
  return head;
}

/* The chat's message box; `ids` puts these controls at its left, null keeps the app's own layout. */
async function drawComposer(chat, docs, { ids = null, text = '', stage = '', above = [] } = {}) {
  css('composer/composer.css');
  css('controls/input/input.css');
  css('composer-above.css');
  const { mountComposer } = await chatModule('composer/composer.js');
  const doc = { ...docs['chat-footer.json'] };
  if (ids) {
    const layout = (own) => ({ ...own, above: { rows: { 1: { controls: above, align: 'center' } } }, left: undefined, right: undefined, below: undefined,
      rows: { 1: { left: ids.left || [], center: ['input'], right: ids.right || ['send'] } } });
    for (const name of ['idle', 'compact', 'primary']) doc[name] = layout(doc[name]);
  }
  const box = node('div', 'composer');
  if (stage) box.dataset.composerState = stage;
  chat.append(box);
  seedChatConfig({ agent: SAMPLE_AGENT, profile: 'desktop', docs: { 'chat-footer.json': doc } });
  await mountComposer(box, 'desktop', SAMPLE_AGENT);
  const field = box.querySelector('.composer-input');
  if (text && field) {
    field.value = text;
    field.dispatchEvent(new Event('input', { bubbles: true }));
  }
  return box;
}

/* One header button in the real header. */
const headerControl = (id, more = {}) => ({
  part: 'header-control', sub: () => id, ...more,
  async draw(stage, { docs, values }) {
    const chat = sampleChat(stage, id, { state: more.state?.(values) });
    if (more.people) chat.chatPeople = await peopleOf(values);
    // A sharing panel opens inside the chat's card, as in the app.
    const card = node('div', 'chat-surface');
    chat.append(card);
    await drawHeader(card, docs, [{ ...EMPTY, right: more.ids || [id] }]);
    introduce(chat, values);
  },
});

/* One message box button in the real message box, beside the field and Send. */
const composerControl = (id, more = {}) => ({
  part: 'composer-control', sub: () => id, ...more,
  async draw(stage, { docs, values }) {
    const chat = sampleChat(stage, id, { state: more.state?.(values) });
    if (more.surface) await more.surface(chat);
    const right = more.right ? [id, 'send'] : id === 'send' ? ['send'] : undefined;
    if (more.docs) docs = more.docs(docs);
    await drawComposer(chat, docs, { ids: { left: more.right || id === 'send' ? [] : [id], right }, text: values.text ? 'Is my order on its way?' : '' });
    introduce(chat, values);
  },
});

/* A bubble row of a made-up message, in a transcript of its own. */
async function drawMessages(stage, docs, messages, { people = null, clamp = false } = {}) {
  css('messages/messages.css');
  css('gutter/gutter.css');
  css('session/outside-chat.css');
  const [{ createBubbleRow }, { noticeRow }, { KINDS, kindOf }] = await Promise.all(['messages/bubble.js', 'messages/notice-rows.js', 'messages/row-kinds.js'].map(chatModule));
  const chat = sampleChat(stage, 'messages');
  const host = node('div', 'chat-messages g-chat-messages');
  const list = node('div', 'chat-messages-inner');
  host.append(list);
  chat.append(host);
  const spec = { ...docs['chat-messages.json'] };
  if (clamp) spec.user_clamp = { ...spec.user_clamp, enabled: true };
  if (typeof spec.gap_px === 'number') host.style.setProperty('--bubble-gap', `${spec.gap_px}px`);
  const paint = (element, surface) => paintSurface(element, surface, agentStylesOf(spec));
  for (const message of messages) {
    const kind = kindOf(message);
    const how = { ...KINDS[kind], ...(spec.kinds?.[kind] || {}) };
    const row = how.render === 'bubble' ? null : noticeRow(message, how, host);
    list.append(row || createBubbleRow(message, { spec, how, paintSurface: paint, host, people }));
  }
  return chat;
}

const ago = (seconds) => Math.floor(Date.now() / 1000) - seconds;
const said = (role, content, more = {}) => ({ id: `sample-${role}`, seq: 1, role, content, created_at: ago(300), ...more });
const LONG_REPLY = '**Your order is on its way.**\n\nIt left the warehouse this morning:\n\n- two shirts\n- one scarf\n\nThe tracking code is `AB-1042`.';

const USER_LOOKS = {
  plain: () => [said('user', 'Can you check my order?')],
  long: () => [said('user', Array.from({ length: 14 }, (_, line) => `Line ${line + 1} of a long message.`).join('\n'))],
  other: () => [said('user', 'I can take this one.', { author_id: 'bo', author_name: 'Bo' })],
  staff: () => [said('user', 'Hello, this is the shop.', { author_id: 'cy', author_name: 'Cy', author_staff: true })],
  withdrawn: () => [said('user', 'Never mind.', { withdrawn: true })],
};
const AGENT_LOOKS = {
  plain: () => [said('assistant', LONG_REPLY)],
  after_stop: () => [said('assistant', 'I had already sent the letter.', { message_kind: 'after_stop' })],
  agent_message: () => [said('assistant', 'The report is ready.', { role: 'agent', message_kind: 'agent_message', author_name: 'Report helper' })],
  not_reviewed: () => [said('assistant', 'We open at nine.', { not_reviewed: true })],
};
const NOTICE_LOOKS = {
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

const menu = (options) => Object.entries(options);
const readers = { reader: 'ann', people: { bo: { name: 'Bo' }, cy: { name: 'Cy', staff: true } } };

/* The run-activity control's contents, as the chat fills them for a run's state. */
async function fillActivity(chat, docs, state) {
  css('core/composer-progress.css');
  const { promptsFor, suggestionChip } = await chatModule('controls/run-activity/run-activity.js');
  const box = chat.querySelector('.composer-run-activity');
  if (box) box.dataset.state = state;
  const progress = chat.querySelector('.composer-progress-slot');
  if (progress && state === 'running') {
    const bar = Object.assign(node('button', 'chat-activity-bar has-tools'), { type: 'button' });
    bar.append(node('span', 'chat-activity-text', 'Reading the order… · 12s'), node('span', 'chat-activity-chevron', '›'));
    const wrap = node('div', 'chat-activity-wrapper');
    wrap.append(bar);
    progress.append(wrap);
  }
  const tray = chat.querySelector('.composer-suggestions-slot');
  const failedPrompts = JSON.parse(box?.dataset.failedPrompts || 'null') || undefined;
  const chips = node('div', 'composer-suggestions');
  chips.setAttribute('role', 'group');
  chips.setAttribute('aria-label', 'Suggested next prompts');
  chips.append(...promptsFor(state, [{ status: 'completed', suggestions: ['Add tests', 'Explain the change', 'Release it'] }], failedPrompts).map(suggestionChip));
  if (chips.childElementCount) tray?.append(chips);
  // The chat's own chip paint (session/progress.js) follows a mounted session, so the sample paints them itself.
  const { fontStack } = await import('../../../components/appearance/fonts.js');
  const look = docs['chat-footer.json'].chips || {};
  for (const button of chat.querySelectorAll('.composer-suggestion, .chat-activity-bar')) {
    if (look.surface) await paintSurface(button, look.surface, agentStylesOf(docs['chat-footer.json']));
    button.style.fontFamily = fontStack(look.font) || '';
    if (look.weight) button.style.fontWeight = String(look.weight);
  }
}

const RUN_STATES = [['running', 'Running'], ['completed', 'Finished'], ['failed', 'Failed']];
const WINDOW_BUTTONS = ['window-grip', 'window-minimize', 'window-dock', 'window-close'];
const SECTION_BUTTONS = ['sub-agents', 'tasks', 'issues', 'builds', 'artifacts', 'actions', 'main-notes'];

/* The real session details, over made-up answers; the row of Chat options and the buttons read them. */
async function addDetails(chat) {
  const { mountDetails } = await chatModule('session/details.js');
  chat.chatDetails = await detailsOf(mountDetails, chat.dataset.session);
}

/* The view a Chat options row opens, under the row it opens from. */
async function drawOption(stage, id, surface = () => {}) {
  linkCss(new URL('control-popover-panel/control-popover-panel.css', COMPONENTS_BASE).href);
  css('controls/chat-options/chat-options.css');
  const chat = sampleChat(stage, id);
  await surface(chat);
  const { panelItem } = await chatModule(`controls/${id}/${id}.js`);
  const view = node('div');
  const context = {
    session: chat.dataset.session, surface: chat, client: chat.chatClient, anchor: chat, kind: 'sheet',
    state: () => chat.chatClient.controls(), note: (message) => chat.dispatchEvent(new CustomEvent('chat:note', { detail: { message } })),
    push: (_title, opened) => view.replaceChildren(opened), back: () => view.replaceChildren(), close() {}, invalidate() {},
  };
  const rows = node('div', 'chat-options-panel');
  rows.append(...[await panelItem(context)].flat().filter(Boolean));
  chat.append(rows, view);
  if (!rows.childElementCount) throw new Error(`${id} has no row`);
  return rows;
}

/**
 * How each chat part is drawn: `draw(stage, {docs, values})`, the `choices` over it, and the Chat designer
 * part whose settings go under it (`part`, with `sub(values)` naming the control).
 */
const PARTS = {
  header: {
    part: 'header',
    choices: [{ key: 'rows', label: 'Buttons', options: [['app', 'The app’s own'], ['corner', 'Corner chat'], ['full', 'Three rows']] }, { key: 'unread', label: 'Unread messages' }],
    async draw(stage, { docs, values }) {
      const chat = sampleChat(stage, 'header', { state: { window: true } });
      chat.chatPeople = await peopleOf({ unread: values.unread ? 3 : 0 });
      const card = node('div', 'chat-surface');
      chat.append(card);
      const rows = {
        corner: [{ left: ['window-grip', 'agent-avatar', 'agent-name'], center: [], right: ['new-session', 'window-minimize', 'window-close'] }],
        full: [{ left: ['sidebar'], center: ['agent-name'], right: ['new-session'] }, { left: ['agent-avatar'], center: [], right: ['session-title'] }, { ...EMPTY, right: ['share', 'request-help', 'people'] }],
      }[values.rows];
      await drawHeader(card, docs, rows);
      introduce(chat, { unread: values.unread ? 3 : 0 });
    },
  },
  composer: {
    part: 'composer',
    choices: [{ key: 'state', label: 'State', options: [['idle', 'Empty'], ['compact', 'One line'], ['primary', 'Several lines']] }, { key: 'running', label: 'Agent is replying' }],
    async draw(stage, { docs, values }) {
      const chat = sampleChat(stage, 'composer', { state: values });
      await drawComposer(chat, docs, { stage: values.state, text: { compact: 'Is my order on its way?', primary: 'Is my order on its way?\nI need it by Friday.' }[values.state] });
      introduce(chat);
    },
  },
  send: composerControl('send', { choices: [{ key: 'text', label: 'Text in the field', value: true }] }),
  stop: composerControl('stop', { right: true, choices: [{ key: 'running', label: 'Agent is replying', value: true }], state: (values) => values }),
  mic: composerControl('mic', { right: true }),
  attach: composerControl('attach'),
  mode: composerControl('mode'),
  models: composerControl('models'),
  'chat-options': composerControl('chat-options', {
    surface: addDetails,
    // The Chat designer row asks the server what the agent's level may change; it has a card of its own.
    docs(docs) {
      const footer = docs['chat-footer.json'], own = footer.controls?.['chat-options'] || {};
      return { ...docs, 'chat-footer.json': { ...footer, controls: { ...footer.controls, 'chat-options': { ...own, items: (own.items || []).filter((id) => id !== 'chat-configurator') } } } };
    },
  }),
  input: {
    part: 'field',
    choices: [{ key: 'text', label: 'Text', options: [['', 'None'], ['Is my order on its way?', 'One line'], ['Dear shop,\n1. two shirts\n2. one scarf', 'Several lines']] }],
    async draw(stage, { docs, values }) {
      const chat = sampleChat(stage, 'input');
      await drawComposer(chat, docs, { ids: {}, text: values.text });
    },
  },
  'run-activity': {
    part: 'composer-control', sub: () => 'run-activity', more: [['chips', 'Chips and progress']],
    choices: [{ key: 'run', label: 'Newest run', options: RUN_STATES }],
    async draw(stage, { docs, values }) {
      const chat = sampleChat(stage, 'run-activity');
      await drawComposer(chat, docs, { ids: {}, above: ['run-activity'] });
      await fillActivity(chat, docs, values.run);
    },
  },
  progress: {
    part: 'chips',
    async draw(stage, { docs }) {
      const chat = sampleChat(stage, 'progress');
      await drawComposer(chat, docs, { ids: {}, above: ['progress'] });
      await fillActivity(chat, docs, 'running');
    },
  },
  browser: {
    async draw(stage) {
      const rows = await drawOption(stage, 'browser', (chat) => {
        // A tab's picture is a JPEG, as the agent's browser sends it.
        const canvas = Object.assign(node('canvas'), { width: 160, height: 100 });
        const brush = canvas.getContext('2d');
        [['#eef4fb', 0, 0, 160, 100], ['#1d6fd8', 0, 0, 160, 18], ['#b8cbe4', 14, 34, 90, 10], ['#b8cbe4', 14, 54, 120, 10], ['#b8cbe4', 14, 74, 60, 10]].forEach(([fill, ...box]) => { brush.fillStyle = fill; brush.fillRect(...box); });
        const picture = canvas.toDataURL('image/jpeg');
        const tabs = [{ id: 't1', title: 'Order 1042', url: 'https://example.com/orders/1042', picture }, { id: 't2', title: 'Delivery times', url: 'https://example.com/delivery', picture }];
        chat.chatBrowser = { tabs: async () => tabs, open: () => chat.dispatchEvent(new CustomEvent('chat:note', { detail: { message: 'In a chat, this shows the browser tab.' } })) };
      });
      rows.firstElementChild.click();
    },
  },
  details: {
    part: 'header-control', sub: (values) => values.section, covers: SECTION_BUTTONS,
    choices: [{ key: 'section', label: 'Settings below are for', options: [['tasks', 'Tasks'], ['sub-agents', 'Sub-agents'], ['issues', 'Issues tracker'], ['builds', 'Builds'], ['artifacts', 'Artifacts'], ['actions', 'Actions'], ['main-notes', 'Main Notes']] }],
    async draw(stage, { docs }) {
      const chat = sampleChat(stage, 'details');
      await addDetails(chat);
      await drawHeader(chat, docs, [{ ...EMPTY, right: SECTION_BUTTONS }]);
      introduce(chat);
      chat.chatDetails.watch(() => introduce(chat));
      chat.append(paragraph('card-note', 'Press a button to open its panel. The same seven are rows of Chat options.'));
    },
  },
  sidebar: headerControl('sidebar'),
  'session-title': headerControl('session-title'),
  'agent-name': headerControl('agent-name'),
  'agent-avatar': headerControl('agent-avatar'),
  'new-session': headerControl('new-session'),
  'session-button': headerControl('session-button'),
  share: headerControl('share', { people: true, choices: [{ key: 'links', label: 'Links already made', value: true }] }),
  'request-help': headerControl('request-help', { people: true, choices: [{ key: 'help', label: 'Request', options: [['ask', 'Not asked'], ['asked', 'Asked'], ['joined', 'Staff joined']] }] }),
  people: headerControl('people', { people: true, choices: [{ key: 'unread', label: 'Unread messages', options: [['0', 'None'], ['3', '3'], ['120', '120']] }] }),
  'window-buttons': {
    part: 'header-control', sub: (values) => values.button, covers: WINDOW_BUTTONS,
    choices: [{ key: 'button', label: 'Settings below are for', options: [['window-grip', 'Move'], ['window-minimize', 'Minimize'], ['window-dock', 'Dock'], ['window-close', 'Close']] }],
    async draw(stage, { docs }) {
      const chat = sampleChat(stage, 'window-buttons', { state: { window: true } });
      await drawHeader(chat, docs, [{ ...EMPTY, right: WINDOW_BUTTONS }]);
    },
  },
  'bubble-user': {
    part: 'bubble-user',
    choices: [{ key: 'look', label: 'Message', options: [['plain', 'Your own'], ['long', 'Long'], ['other', 'Another person’s'], ['staff', 'Staff'], ['withdrawn', 'Taken back']] }],
    draw: (stage, { docs, values }) => drawMessages(stage, docs, USER_LOOKS[values.look](), { people: ['other', 'staff'].includes(values.look) ? readers : null, clamp: values.look === 'long' }),
  },
  'bubble-agent': {
    part: 'bubble-agent',
    choices: [{ key: 'look', label: 'Message', options: [['plain', 'Reply'], ['agent_message', 'From another agent'], ['after_stop', 'Written after a stop'], ['not_reviewed', 'Not reviewed']] }],
    draw: (stage, { docs, values }) => drawMessages(stage, docs, AGENT_LOOKS[values.look]()),
  },
  'notice-row': {
    choices: [{ key: 'look', label: 'Line', options: menu({ background: 'Background work', stopped: 'Stopped run', failed: 'Failed run', resumable: 'Run that can go on', audit: 'Build audit', system: 'Status line' }) }],
    draw: (stage, { docs, values }) => drawMessages(stage, docs, NOTICE_LOOKS[values.look]()),
  },
  welcome: {
    choices: [{ key: 'starters', label: 'Starter questions', value: true }],
    async draw(stage, { values }) {
      css('messages/messages.css');
      const { mountWelcome } = await chatModule('messages/welcome.js');
      const chat = sampleChat(stage, 'welcome');
      mountWelcome(chat, { text: 'Hello! I can help with orders, sizes and returns.', starters: values.starters ? ['Where is my order?', 'How do returns work?'] : [] }, chat);
    },
  },
  'session-row': {
    choices: [{ key: 'state', label: 'Session', options: [['quiet', 'Quiet'], ['live', 'Agent is replying'], ['pinned', 'Pinned'], ['main', 'Main chat']] }],
    async draw(stage, { values }) {
      for (const path of ['session/shelf.css', 'controls/session-dropdown/row.css', 'controls/session-dropdown/session-list.css', 'session-avatar/session-avatar.css']) css(path);
      const [{ createBlock, fillBlock, setLiveRing }, { agentAvatarElement }] = await Promise.all([chatModule('controls/session-dropdown/row.js'), import('../../../components/agent-avatar/agent-avatar.js')]);
      const chat = sampleChat(stage, 'session-row');
      const live = values.state === 'live';
      const row = Object.assign(node('button', 'chat-shelf-row'), { type: 'button' });
      const avatar = node('span', 'session-row-agent-icon' + ({ main: ' session-row-agent-main', pinned: ' sess-title-agent-warning' }[values.state] || ''));
      avatar.append(agentAvatarElement(AGENT, 18));
      setLiveRing(avatar, live, 18);
      const item = { ...SESSION, ...(live ? { run_status: 'running' } : {}), pinned: values.state === 'pinned', main_chat: values.state === 'main' };
      row.append(avatar, fillBlock(createBlock(), item, values.state === 'main' ? 'Main Chat' : item.title));
      chat.append(row);
    },
  },
  'staged-files': {
    async draw(stage, { docs }) {
      const { mountAttachments } = await chatModule('session/attachments.js');
      const chat = sampleChat(stage, 'staged-files');
      const composer = await drawComposer(chat, docs, { ids: { left: ['attach'] } });
      const picture = '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><rect width="80" height="80" fill="#7fd1a5"/></svg>';
      // The staging area listens on its own surface, so the sample's message under it is not used here.
      mountAttachments({ surface: chat, composer, sessionId: chat.dataset.session, client: chat.chatClient });
      chat.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files: [new File([picture], 'shirt.svg', { type: 'image/svg+xml' }), new File(['Two shirts'], 'order.txt', { type: 'text/plain' })] } }));
      chat.nextElementSibling.textContent = '';
    },
  },
  launcher: {
    part: 'launcher',
    choices: [{ key: 'message', label: 'New message beside it', value: true }, { key: 'minimized', label: 'Chat is minimized' }],
    async draw(stage, { docs, values }) {
      css('widget/window.css');
      const { createChatLauncher, createLauncherBubbles, themedProfile } = await chatModule('widget/window.js');
      const chat = sampleChat(stage, 'launcher');
      chat.classList.add('g-launcher');
      const launcher = createChatLauncher({ agent: AGENT, profile: themedProfile(docs['chat-widget.json'], isLightTheme(chat)), storageKey: 'webagent.components.launcher' });
      chat.append(launcher.element);
      launcher.show(values.minimized ? 'minimized' : 'closed');
      if (values.message) createLauncherBubbles(launcher).setItems([{ id: 'sample', text: 'Need a hand? Ask me anything.' }]);
    },
  },
  'typing-ellipsis': {
    async draw(stage) {
      css('elements/typing-ellipsis/style.css');
      const { createTypingEllipsis } = await chatModule('elements/typing-ellipsis/index.js');
      const dots = createTypingEllipsis({});
      // It starts hidden; a running reply shows it.
      dots.update([{ state: 'running' }]);
      stage.append(dots.element);
    },
  },
  table: {
    async draw(stage) {
      css('messages/messages.css');
      stage.append((await chatModule('messages/rich.js')).create());
    },
  },
};

/** The control ids of registry.js a card shows besides its own. */
export const alsoCovers = (id) => PARTS[id]?.covers || [];
/** The chat parts this file can draw. */
export const drawnParts = () => Object.keys(PARTS);

/** Draws the sample of one chat part, its choices over it and its settings under it. */
export function chatPartSample(id, body) {
  const spec = PARTS[id];
  whenShown(body, async () => {
    try {
      const base = await appChatDocs();
      const draft = {};
      const values = firstValues(spec.choices || []);
      const settings = node('div', 'g-part-settings');
      const draw = () => redraw((stage) => spec.draw(stage, { docs: changedDocs(base, draft), values }));
      // A slider moves many times a second: one redraw at a time, and always one for the last value.
      let drawing = false, again = false;
      const change = async () => {
        if (drawing) { again = true; return; }
        drawing = true;
        do { again = false; await draw(); } while (again);
        drawing = false;
      };
      let listed = null;
      const list = () => {
        const sub = spec.sub?.(values) || '';
        if (!spec.part || listed === sub) return;
        listed = sub;
        const lists = [[spec.part], ...(spec.more || [])].map(([part, title]) => partOptionsList({ docs: base, part, sub, title, draft, onChange: change }));
        settings.replaceChildren(...lists.filter(Boolean));
      };
      if (spec.choices) body.append(choiceRow(spec.choices, values, () => { list(); void change(); }));
      const redraw = createStage(body);
      list();
      await change();
      if (settings.childElementCount) body.append(settings);
      body.dataset.sampleReady = 'yes';
    } catch (error) {
      failed(body, error);
    }
  });
}
