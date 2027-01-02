// What the person sees and touches of the browser (docs/browser-page.md): address bar, tabs, the
// website's picture, files and messages. Texts that come from websites are only ever set as text.
import { confirmDialog, promptDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { carouselHost, makeCarousel } from '../../../components/carousel/carousel.js';
import { icon } from '../../../components/icon/icon.js';
import { openPopover } from '../../../components/popover/popover.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { BrowserClient } from './client.js';
import { agreedKey } from './agent-link.js';
import { chatNames } from './chat-names.js';
import { createPoint } from './point.js';
import { createOverlay } from './overlay.js';
import { createSignInCard } from './sign-in-card.js';
import { runsOf } from './page-link.js';
import { door, ask } from './door.js';
import { forget, keeps } from './store.js';
import { createSiteBar, problemText, readRules } from './sites.js';

const SEARCH = 'https://search.brave.com/search?q=';
const MAX_LISTED = 5;
/** How long the agent waits for a browser that is starting. */
const START_MS = 60_000;
const PROBLEMS = {
  blocked: 'This address can’t be opened here.',
  dns: 'No website was found at this address.',
  tls: 'This website has no valid security certificate, so it was not opened.',
  timeout: 'The website took too long to answer.',
  connect: 'The website could not be reached.',
  limit: 'That is a lot at once. Wait a minute and try again.',
  refused: 'The browser is not available with this agent.',
  not_allowed: 'This website is not one of this agent’s allowed sites, so it was not opened.',
};
const REASONS = {
  timeout: 'The website took too long; this is what arrived.',
  aborted: 'Stopped.',
  'navigation-failed': 'The website could not be opened.',
  'step-cap': 'The website kept working without finishing.',
};

const NOTHING = 'Nothing is open here. Enter an address above. If the agent opened a page in another window or on another device, press the link in its message.';

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), { className, textContent: text });

function iconButton(name, label) {
  const button = Object.assign(node('button', 'btn btn-icon btn-quiet'), { type: 'button', title: label, innerHTML: icon(name, 18) });
  button.setAttribute('aria-label', label);
  return button;
}

/** What was typed as an address: a web address as it is, a site name with https, the rest a search. */
export function addressOf(text) {
  const typed = text.trim();
  if (/^https?:\/\//i.test(typed)) return typed;
  if (/^[^\s]+\.[^\s]+$/.test(typed)) return 'https://' + typed;
  return SEARCH + encodeURIComponent(typed);
}

const sizeOf = (bytes) => (bytes < 1e5 ? Math.ceil(bytes / 1000) + ' KB' : (bytes / 1e6).toFixed(1) + ' MB');
const modifiersOf = (event) => (event.altKey ? 1 : 0) | (event.ctrlKey || event.metaKey ? 2 : 0) | (event.shiftKey ? 8 : 0);

/**
 * A browser with everything around it: { element, agent(call, answer), arrive(link), showTab(id),
 * inChat(id), tabs(chat), signIn(chat), answerSignIn(id, yes), readAgain(), answered(), freed(tab, ms), heard(chat, message), handBack(tab), close() }. `element` may
 * leave the page and come back; the browser goes on in between. `agent` does one call of the agent
 * (agent.js `run`) once the browser is ready. `chat` is the one the person has open, '' for none.
 */
export function createBrowserView({ id, agent, chat: firstChat = '' }) {
  const element = node('div', 'agent-browser');
  const bar = node('form', 'agent-browser-bar');
  const back = iconButton('arrow-left', 'Back');
  const forward = iconButton('arrow-right', 'Forward');
  const reload = iconButton('refresh', 'Reload');
  const address = Object.assign(node('input', 'ac-input'), { type: 'text', inputMode: 'url', enterKeyHint: 'go', autocomplete: 'off', autocapitalize: 'off', spellcheck: false, placeholder: 'Search or enter an address' });
  address.setAttribute('aria-label', 'Address');
  const add = iconButton('plus', 'New tab');
  const tabRow = node('div', 'agent-browser-tabs');
  const strip = node('div', 'agent-browser-strip');
  const stage = node('div', 'agent-browser-stage');
  const typing = node('textarea', 'agent-browser-typing');
  const files = node('div', 'list agent-browser-files');
  const foot = node('div', 'agent-browser-foot');
  const status = node('p', 'agent-browser-status');
  const again = Object.assign(node('button', 'btn btn-sm', 'Try again'), { type: 'button', hidden: true });
  const clear = Object.assign(node('button', 'btn btn-sm btn-quiet', 'Clear browsing data'), { type: 'button' });
  bar.append(back, forward, reload, address, add);
  back.disabled = forward.disabled = tabRow.hidden = files.hidden = true;
  typing.setAttribute('aria-label', 'Type on the website');
  typing.setAttribute('autocapitalize', 'off');
  status.setAttribute('role', 'status');
  foot.append(status, again, clear);
  element.append(bar, tabRow, stage, files, foot, typing);
  const empty = node('p', 'agent-browser-empty', NOTHING);
  empty.hidden = true;

  /** What the line says when there is nothing else to say. */
  let idle = '';
  void keeps().then((kept) => {
    if (kept) return;
    idle = `This browser keeps nothing ${door().website ? 'for this chat' : 'here'}: tabs, sign-ins and allowed websites are gone when you leave or reload the page.`;
    if (!status.textContent) say('');
  });
  const say = (text, bad = false) => { status.textContent = text || idle; status.classList.toggle('is-bad', bad); };

  // Out of sight the picture has no size; the website keeps the last one instead of shrinking.
  let size = { width: 800, height: 600, scale: 1 };
  function measure() {
    const { width, height } = stage.getBoundingClientRect();
    if (!width || !height) return false;
    size = { width: Math.max(280, Math.round(width)), height: Math.max(200, Math.round(height)), scale: Math.min(2, window.devicePixelRatio || 1) };
    return true;
  }
  const client = new BrowserClient({ id, agent, rules: () => readSites(), view: () => { measure(); return size; } });
  let sizing = 0;
  const watcher = new ResizeObserver(() => {
    clearTimeout(sizing);
    sizing = setTimeout(() => { if (measure()) client.call('size', size).catch(() => {}); }, 150);
  });
  watcher.observe(stage);

  // Why the browser was ended is said once it can be used again (`ready`).
  const run = (name, args) => client.call(name, args).catch((error) => { if (!error.restarted) say(error.message, true); });
  async function go(name, args) {
    say('Loading…');
    const result = await run(name, args);
    if (!result) return;
    if (result.problem?.reason) say(problemText(result.problem), true);
    else if (result.ok === false) say(PROBLEMS[result.problem] || REASONS[result.reason] || REASONS['navigation-failed'], result.reason !== 'aborted');
    else say('');
    return result.ok !== false;
  }

  // ── Address bar and tabs ──
  let loading = false;
  bar.addEventListener('submit', (event) => {
    event.preventDefault();
    if (!address.value.trim()) return;
    address.blur();
    void go('open', { url: addressOf(address.value) });
  });
  address.addEventListener('focus', () => address.select());
  back.addEventListener('click', () => go('back'));
  forward.addEventListener('click', () => go('forward'));
  reload.addEventListener('click', () => (loading ? run('stop') : go('reload')));
  add.addEventListener('click', async () => {
    if (siteBar.newTab(add)) return;
    await run('newTab');
    address.focus();
  });
  // An agent that is kept to its sites keeps the person to them too, and offers them here instead of the field.
  const siteBar = createSiteBar({ address, open: (url) => go('open', { url }), add: (url) => go('newTab', { url }), openMenu: openPopover, arrow: icon('caret', 14) });
  let reading = 0;
  let readFor = '';
  /** Reads where the person may go in the chat they are in; the newest answer counts. */
  async function readSites() {
    const mine = ++reading;
    const chat = chatNow;
    const rules = await readRules(agent, chat, ask);
    if (mine !== reading) return rules;
    readFor = chat;
    siteBar.setRules(rules);
    add.disabled = siteBar.closed;
    if (element.dataset.ready) void run('rules', { rules });
    drawEmpty();
    return rules;
  }
  /** The rules may have changed: a site was allowed, or the person was away, also on the settings page. What was read last stays when the app does not answer. */
  const readAgain = () => { if (element.dataset.ready) readSites().catch((error) => console.debug('[browser]', error.message)); };
  const onReturn = () => { if (!document.hidden && element.isConnected) readAgain(); };
  document.addEventListener('visibilitychange', onReturn);
  document.addEventListener('browser-sites-changed', readAgain);
  /** Ends the questions that still stand when the browser is closed for good. */
  const over = new AbortController();
  let last = null;
  function drawEmpty() {
    if (!last) return;
    empty.textContent = last.problem ? problemText(last.problem) : last.unopened ? 'This page is not open yet. Press Reload to open it.' : siteBar.nothing || NOTHING;
  }
  element.addEventListener('click', (event) => { if (event.target.closest('button:enabled')) requestTouchVibration(event); });

  // Each chat has its own tabs, and so has the person ('' as chat): the row shows those of one, the menu the others.
  const groups = Object.assign(node('select', 'ac-input ctl-select agent-browser-groups'), { hidden: true });
  groups.setAttribute('aria-label', 'Whose tabs');
  groups.addEventListener('change', () => go('group', { chat: groups.value }));
  async function drawGroups(tabs) {
    const chats = [...new Set(tabs.map((tab) => tab.chat))];
    groups.hidden = chats.length < 2;
    const now = tabs.find((tab) => tab.active)?.chat ?? '';
    const draw = (names) => {
      groups.replaceChildren(...chats.map((chat) => {
        const name = chat ? names.get(chat) || (chat === chatNow ? 'This chat' : 'Another chat') : 'Opened by you';
        return Object.assign(document.createElement('option'), { value: chat, textContent: `${name} (${tabs.filter((tab) => tab.chat === chat).length})` });
      }));
      groups.value = now;
    };
    const drawing = groups.drawing = {};
    draw(chatNames.known);
    if (groups.hidden) return;
    const names = await chatNames.read(chats);
    if (groups.drawing === drawing) draw(names);
  }

  tabRow.append(groups, strip);
  const stopStrip = makeCarousel(strip);
  carouselHost(strip).classList.add('agent-browser-strip-host');

  let drawn = '';
  let shownTab = 0;
  const showTab = () => strip.querySelector('[aria-pressed="true"]')?.parentElement.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  function drawTabs(all) {
    const text = JSON.stringify(all);
    if (text === drawn) return; // an open menu stays open
    drawn = text;
    void drawGroups(all);
    const now = all.find((tab) => tab.active)?.chat ?? '';
    const tabs = all.filter((tab) => tab.chat === now);
    tabRow.hidden = all.length < 2;
    strip.replaceChildren(...tabs.map((tab) => {
      const cell = node('span', 'agent-browser-tab');
      const pick = Object.assign(node('button', 'btn btn-sm', tab.title || 'New tab'), { type: 'button' });
      pick.setAttribute('aria-pressed', String(tab.active));
      pick.addEventListener('click', () => go('tab', { id: tab.id }));
      const close = iconButton('close', 'Close ' + (tab.title || 'New tab'));
      close.classList.add('btn-sm');
      close.addEventListener('click', () => go('closeTab', { id: tab.id }));
      cell.append(pick, close);
      return cell;
    }));
    const at = tabs.findIndex((tab) => tab.active);
    if (at < 0 || tabs[at].id === shownTab) return; // the person may have scrolled the row
    shownTab = tabs[at].id;
    showTab();
  }

  // ── What the browser reports ──
  /** Why the browser had to start again, until it is there. */
  let restarted = '';
  function start() {
    again.hidden = true;
    say('Starting the browser. The first time it downloads 7 MB…');
    void client.start();
  }
  again.addEventListener('click', start);
  clear.addEventListener('click', async () => {
    const sure = await confirmDialog({ title: 'Clear browsing data?', text: 'This closes all tabs and removes the cookies, sign-ins and website data of this browser, and the websites you allowed the agent here.' + (door().website ? '' : ' Sign-ins you saved in your account stay there, and this browser no longer keeps them up to date.'), approveLabel: 'Clear', danger: true, signal: over.signal });
    if (!sure) return;
    files.replaceChildren();
    files.hidden = true;
    say('Clearing…');
    const [userId, agentId] = JSON.parse(id);
    await forget(agreedKey(agentId, userId));
    due = null;
    await client.clear();
  });
  client.addEventListener('ready', () => {
    element.dataset.ready = 'true';
    again.hidden = true; // Clear starts it too
    // The page may have got its final size while the browser was still starting.
    measure();
    void run('size', size);
    if (restarted) say(restarted, true);
    else say('');
    restarted = '';
    tellRuns();
    overlay.ready();
    point.ready();
    inChat(chatNow);
    showDue();
  });
  client.addEventListener('failed', ({ detail }) => { say(detail.text, true); again.hidden = false; });
  client.addEventListener('crashed', ({ detail }) => { restarted = detail.text; say('Starting the browser again…'); });
  client.addEventListener('tabs', () => document.dispatchEvent(new CustomEvent('agent-browser:tabs', { detail: { agentId: agent } })));
  client.addEventListener('stopped', ({ detail }) => say(problemText(detail.problem), true));
  client.addEventListener('outdated', readAgain);
  // ── A sign-in that could be saved (signin-watch.js): over its own tab, and in the chat the tab belongs to. ──
  let signIns = [];
  async function answerSignIn(card, yes) {
    const got = await client.call('signIn', { id: card, yes });
    void client.save(); // what the person chose stays after a reload
    return got;
  }
  const signInCard = createSignInCard(answerSignIn);
  const signInOf = (fits) => signIns.find(({ tab }) => last?.tabs.some((each) => each.id === tab && fits(each))) ?? null;
  function drawSignIn() { signInCard.show(signInOf((tab) => tab.active)); }
  client.addEventListener('sign-ins', ({ detail: { cards } }) => {
    signIns = cards;
    drawSignIn();
    document.dispatchEvent(new CustomEvent('agent-browser:sign-in', { detail: { agentId: agent } }));
  });
  client.addEventListener('refused', () => say(PROBLEMS.refused, true));
  client.addEventListener('log', ({ detail }) => console.debug('[browser]', detail.text));
  client.addEventListener('state', ({ detail: { state } }) => {
    const url = /^about:/.test(state.url) ? '' : state.url;
    if (document.activeElement !== address) address.value = url;
    siteBar.setUrl(url);
    last = state;
    drawSignIn();
    drawEmpty();
    empty.hidden = (Boolean(url) && !state.unopened) || state.loading;
    back.disabled = !state.back;
    forward.disabled = !state.forward;
    if (loading !== state.loading) {
      ({ loading } = state);
      const label = loading ? 'Stop loading' : 'Reload';
      reload.innerHTML = icon(loading ? 'close' : 'refresh', 18);
      reload.title = label;
      reload.setAttribute('aria-label', label);
    }
    drawTabs(state.tabs);
    overlay.draw(state);
  });

  // ── A link that was pressed, and the chat the person is in ──
  /** { url, chat, tab } of a link, shown as soon as the browser is ready, also when it is started again first. */
  let due = null;
  function showDue() {
    if (!due || !element.dataset.ready) return;
    const what = due;
    due = null;
    void go(what.show ? 'tab' : 'visit', what.show ? { id: what.show } : what).then((opened) => opened && what.element && point.again(what.element));
  }
  /** The person comes to the page, with the link that led here or null. */
  function arrive(link) {
    showTab(); // the row may have been drawn while the page was closed
    if (!link?.url) return;
    due = link;
    if (!again.hidden) start(); // it failed before; the link is another try
    showDue();
  }
  /** The person chose the tab `id` in the chat. */
  function pickTab(tab) {
    due = { show: tab };
    if (!again.hidden) start();
    showDue();
  }
  /** The person has the chat `id` open: its tabs come forward. */
  let chatNow = firstChat;
  const inChat = (chat) => {
    chatNow = chat;
    if (!element.dataset.ready) return;
    void run('chat', { id: chat });
    if (chat !== readFor) readAgain();
  };

  client.addEventListener('dialog', async ({ detail }) => {
    const { tab, kind, message, defaultValue } = detail;
    if (kind === 'alert') { say('The website says: ' + message); return; }
    // Never over another page of the app, and only when a press of the person can be repeated.
    if (!detail.again || !element.isConnected) { say(`The website asked “${message}”. It got No.`); return; }
    const options = { title: 'The website asks', text: message, approveLabel: 'Yes', cancelLabel: 'No', signal: over.signal };
    const answer = kind === 'prompt'
      ? await promptDialog({ ...options, approveLabel: 'Send', label: 'Answer', value: defaultValue || '' })
      : await confirmDialog(options);
    if (answer !== null && answer !== false) void run('answerYes', { tab, kind, message, text: answer === true ? undefined : answer });
  });

  client.addEventListener('file', ({ detail: { file } }) => {
    const row = node('div', 'list-row');
    const text = node('span', 'list-text');
    text.append(node('span', 'list-title', file.name), node('span', 'list-hint', `${sizeOf(file.size)} from ${file.site}`));
    const control = node('span', 'list-control');
    const save = Object.assign(node('button', 'btn btn-sm', 'Save'), { type: 'button' });
    save.setAttribute('aria-label', 'Save ' + file.name);
    const drop = iconButton('close', 'Remove ' + file.name);
    const gone = () => { row.remove(); files.hidden = !files.childElementCount; };
    drop.addEventListener('click', gone);
    save.addEventListener('click', async () => {
      const got = await run('file', { id: file.id });
      if (!got) return;
      const url = URL.createObjectURL(new Blob([got.bytes], { type: 'application/octet-stream' }));
      Object.assign(document.createElement('a'), { href: url, download: got.name }).click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
      gone();
    });
    control.append(save, drop);
    row.append(text, control);
    files.append(row);
    while (files.childElementCount > MAX_LISTED) files.firstChild.remove();
    files.hidden = false;
  });

  // ── Mouse, touch and keyboard ──
  // Typing goes into a field nobody sees, so phone keyboards, accents and other input methods work.
  const focusTyping = () => typing.focus({ preventScroll: true });
  client.addEventListener('canvas', ({ detail: { canvas } }) => {
    delete element.dataset.ready;
    canvas.setAttribute('role', 'img');
    canvas.setAttribute('aria-label', 'The website');
    empty.hidden = true;
    signIns = [];
    drawSignIn();
    stage.replaceChildren(canvas, empty, signInCard.element);
    overlay.lay();
    listen(canvas);
  });
  function listen(canvas) {
    const spot = (event) => {
      const box = canvas.getBoundingClientRect();
      return { x: event.clientX - box.left, y: event.clientY - box.top };
    };
    let finger = null;
    let moved = 0;
    canvas.addEventListener('pointerdown', (event) => {
      const at = spot(event);
      canvas.setPointerCapture(event.pointerId);
      if (event.pointerType !== 'mouse') { finger = { ...at, from: at, far: 0 }; return; }
      client.input('pointer-down', { ...at, button: event.button, modifiers: modifiersOf(event) });
      focusTyping();
    });
    canvas.addEventListener('pointermove', (event) => {
      const at = spot(event);
      if (finger) {
        const deltaX = finger.x - at.x;
        const deltaY = finger.y - at.y;
        finger.far += Math.abs(deltaX) + Math.abs(deltaY);
        if (finger.far > 8) client.input('wheel', { ...finger.from, deltaX, deltaY });
        Object.assign(finger, at);
      } else if (event.pointerType === 'mouse' && performance.now() - moved > 30) {
        moved = performance.now();
        client.input('pointer-move', { ...at, button: 0, modifiers: modifiersOf(event) });
      }
    });
    canvas.addEventListener('pointerup', (event) => {
      const at = spot(event);
      if (!finger) {
        client.input('pointer-up', { ...at, button: event.button, modifiers: modifiersOf(event) });
        void readMarked();
        return;
      }
      const tap = finger.far <= 8;
      finger = null;
      if (!tap) return;
      for (const tag of ['pointer-move', 'pointer-down', 'pointer-up']) client.input(tag, { ...at, button: 0 });
      focusTyping();
    });
    canvas.addEventListener('pointercancel', () => { finger = null; });
    canvas.addEventListener('mousedown', (event) => event.preventDefault()); // keeps the focus on the typing field
    canvas.addEventListener('contextmenu', (event) => event.preventDefault());
    canvas.addEventListener('wheel', (event) => {
      event.preventDefault();
      const unit = [1, 32, canvas.clientHeight][event.deltaMode] || 1;
      client.input('wheel', { ...spot(event), deltaX: event.deltaX * unit, deltaY: event.deltaY * unit, modifiers: modifiersOf(event) });
    }, { passive: false });
  }

  // Copying must happen at once, so what is marked on the website is read right after it is marked.
  let marked = '';
  const readMarked = async () => { marked = await client.call('selection').catch(() => ''); };
  const press = (key, modifiers = 0) => { for (const tag of ['key-down', 'key-up']) client.input(tag, { key, modifiers }); };
  for (const kind of ['copy', 'cut']) {
    typing.addEventListener(kind, (event) => {
      if (!marked) return;
      event.preventDefault();
      event.clipboardData.setData('text/plain', marked);
      if (kind === 'cut') press('Delete');
    });
  }
  typing.addEventListener('keydown', (event) => {
    if (event.isComposing || event.key === 'Unidentified') return;
    const command = event.ctrlKey || event.metaKey;
    if (event.key.length === 1 && !command) return; // arrives as input, below
    if (command && 'vcx'.includes(event.key.toLowerCase())) return;
    event.preventDefault();
    press(event.key, modifiersOf(event));
    if (event.shiftKey || command) void readMarked();
  });
  typing.addEventListener('beforeinput', (event) => {
    if (event.inputType !== 'deleteContentBackward') return;
    event.preventDefault();
    press('Backspace');
  });
  function sendTyped() {
    const text = typing.value;
    typing.value = '';
    if (text.length === 1 && text !== '\n') press(text);
    else if (text) client.input('insert-text', text);
  }
  typing.addEventListener('input', (event) => { if (!event.isComposing) sendTyped(); });
  typing.addEventListener('compositionend', sendTyped);

  // ── The agent ──
  const DOING = { open: 'opens a page', navigate: 'opens a page', read: 'reads the page', click: 'presses a control', type: 'types', press: 'presses a key', scroll: 'scrolls' };
  const ready = () => new Promise((done, fail) => {
    if (element.dataset.ready) { done(); return; }
    if (!again.hidden) start(); // it failed before; the agent's call is another try
    const timer = setTimeout(() => fail(Object.assign(new Error('The browser did not start in time. Try again.'), { kind: 'page_not_started' })), START_MS);
    client.addEventListener('ready', () => { clearTimeout(timer); done(); }, { once: true });
    client.addEventListener('failed', ({ detail }) => { clearTimeout(timer); fail(Object.assign(new Error(detail.text), { kind: 'page_not_started' })); }, { once: true });
  });
  let working = 0;
  /** A question about a control stands: it stays pointed out until `answered`. */
  let asking = false;
  async function agentCall(call, { yes, agreed }) {
    const tell = (text) => document.dispatchEvent(new CustomEvent('agent-browser:doing', { detail: { agentId: agent, chat: call.session, text } }));
    if (!element.dataset.ready) tell('The browser starts…');
    await ready();
    working++;
    overlay.done();
    element.dataset.agent = 'working';
    const doing = `The agent ${DOING[call.args.action] || 'is working'}…`;
    say(doing);
    tell(doing);
    try {
      const got = await client.call('agent', { call, yes, agreed });
      if (got.held) { say(''); tell(''); return got; }
      asking = Boolean(got.ask);
      const asks = got.ask ? 'The agent asks you something.' : '';
      say(asks);
      if (asks) tell(asks);
      return got;
    } catch (error) {
      // The worker ended under it. Opening or reading a page can be done again; of a press or text nobody knows how far it got.
      const acted = ['click', 'type', 'press'].includes(call.args.action);
      // The browser still runs: only this call went wrong.
      if (error.restarted === undefined) throw Object.assign(new Error(`The browser could not do this: ${error.message}`), { started: acted, kind: 'page_engine' });
      const next = acted ? 'Nobody knows whether the website took it: open the page again and read it before you repeat anything.'
        : 'No page is open now: open the address again.';
      throw Object.assign(new Error(`${error.restarted ? error.message : 'The browser was closed or cleared meanwhile.'} ${next}`), { started: acted, kind: 'page_restarted' });
    } finally {
      if (!--working) delete element.dataset.agent;
      if (!asking) overlay.done();
    }
  }
  // ── Who has control (control.js) ──
  const tellRuns = () => { if (element.dataset.ready) void run('runs', { chats: runsOf(agent) }); };
  document.addEventListener('agent-browser:runs', tellRuns);
  // Captured: the chat tells it to its own element only.
  const onSent = ({ detail }) => { if (element.dataset.ready) void run('sent', { chat: detail.sessionId }); };
  document.addEventListener('chat:sent', onSent, true);

  const overlay = createOverlay({ element, stage, client, run });
  const point = createPoint({ agent, element, stage, client, say });
  add.before(point.button);

  start();
  return {
    element,
    agent: agentCall,
    /** The person answered the agent's question. */
    answered() { asking = false; overlay.done(); },
    /** Resolves with what keeps the agent out of the tab, '' for nothing, at the latest after `ms`. */
    freed: (tab, ms) => client.call('freed', { tab, ms }),
    heard: (chat, message) => client.call('heard', { chat, message }),
    async handBack(tab) { await ready(); await client.call('handBack', { id: tab }); },
    arrive,
    showTab: pickTab,
    inChat,
    /** The kept tabs, those of `chat` with a new picture when the browser can make one soon; undefined before they are read. */
    async tabs(chat) {
      if (chat && element.dataset.ready) await Promise.race([client.call('pictures', { chat }).catch(() => {}), new Promise((done) => { setTimeout(done, 1500); })]);
      return client.tabs();
    },
    readAgain,
    /** The card that stands in a tab of `chat`, or null; and the person's answer to it. */
    signIn: (chat) => signInOf((tab) => tab.chat === chat),
    answerSignIn,
    async close() {
      over.abort();
      document.removeEventListener('visibilitychange', onReturn);
      document.removeEventListener('browser-sites-changed', readAgain);
      document.removeEventListener('agent-browser:runs', tellRuns);
      document.removeEventListener('chat:sent', onSent, true);
      overlay.close();
      watcher.disconnect();
      stopStrip();
      point.close();
      await client.close();
    },
  };
}
