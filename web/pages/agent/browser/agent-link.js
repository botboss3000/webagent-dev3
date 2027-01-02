// Brings the agent's browser calls to the browser on this page and their results back
// (docs/browser-page.md, "The agent in this browser"). The app keeps one of these for all agents.
// It asks the server for work only while a chat with the agent has a run going or the agent's
// Browser page is shown, and not again until then once the agent uses another browser.
import { liveRun } from '../../../chat/browser/place.js';
import { isLiveRunStatus } from '../../../chat/core/run-status.js';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { chatNames } from './chat-names.js';
import { ask as askApp } from './door.js';
import { chatOf, forgetLinks, readLink, setChat, setRuns, want } from './page-link.js';
import { keep, readKept } from './store.js';
import { nowHere } from './visitor.js';

/** How long a question to the person stays; the server waits two minutes for a result. */
const ASK_MS = 90_000;
const RETRY_MS = 5000;
/** The server answers a question for work within 25 seconds. Without an answer by then, or after this page was hidden or
 *  offline a while, the connection is gone although nothing says so, as when a phone wakes: it asks again. */
const ASKED_MS = 40_000;
const HIDDEN_MS = 20_000;
/** How long a result is sent again when the connection is down; the server waits two minutes for it. */
const RESULT_MS = 100_000;
/** How often the server is asked again whether this page may do a call, and after how long. */
const ACK_TRIES = 5;
const ACK_MS = 1000;
/** How long a taken call may wait for its chat's earlier one; the server waits two minutes in all. */
const TURN_MS = 30_000;
/** How long a call waits for the person to give the tab back, and how often the server is asked whether the run still does. */
const CONTROL_MS = 60_000;
const STILL_MS = 2500;
const THEIRS = {
  person: 'The person has control of this tab, so this was not done. Do not try again now: end your turn and tell them in the chat that you go on when they send a message. Then read the page first.',
  point: 'The person is pointing at something in this tab and may be writing about it, so this was not done. Do not try again now: end your turn; their message comes in the chat.',
  scroll: 'The person is scrolling in this tab, so this was not done. Do not try again now: end your turn and tell them in the chat that you go on when they send a message.',
  closed: 'The browser was closed or started again while the person had this tab, so this was not done. Read the page before you go on.',
};
const NOT_AGREED = 'The person did not allow this, so it was not done. Do not ask again for the same thing.';
const BUSY = 'The person was still answering another question, so this was not done. Try it once more.';
const PAGE = crypto.randomUUID();
/** What the agent does in the browser for a chat, said to its card (web/chat/browser/card.js); '' when a call ended. */
const tellChat = (agentId, chat, text) => document.dispatchEvent(new CustomEvent('agent-browser:doing', { detail: { agentId, chat, text } }));
const later = (ms) => new Promise((done) => { setTimeout(done, ms); });

/** `life` is that of the person's link (linkAgentBrowser): { signal, asks(chat) }. Nothing of it is sent once it ended. */
async function send(agentId, path, body, { signal }, cut = signal) {
  const answer = await askApp('work' + path, { agent: agentId, signal: cut, body: { page: PAGE, ...body } });
  const got = await answer.json().catch(() => ({}));
  signal.throwIfAborted(); // an answer cut off by the end of the link is no answer
  return { status: answer.status, body: got };
}

const AWAY = 'The app could not be reached for a moment, so this was not done. Try it again.';
/** Takes the call, or asks whether its run still waits. A server that fails for a moment is asked again: it may have noted that
 *  this page took the call, and then no other page does it. To ask twice changes nothing.
 *  Throws when no answer came: that is not the same as a run that was stopped. */
async function ack(agentId, call, life) {
  for (let left = ACK_TRIES; ; left--) {
    const got = await send(agentId, '/ack', { id: call.id }, life).catch((error) => { if (life.signal.aborted) throw error; return { status: 0, body: {} }; });
    if (got.status && got.status < 500) return got;
    if (left <= 1) throw Object.assign(new Error(AWAY), { kind: 'page_failed' });
    await later(ACK_MS);
  }
}

/** Asks for the next call with what `here` says, and gives up on a connection that is gone. */
async function next(agentId, here, life) {
  const stop = new AbortController();
  const end = () => stop.abort();
  let hidden = document.hidden ? Date.now() : 0;
  const seen = () => {
    if (document.hidden) hidden = Date.now();
    else if (hidden && Date.now() - hidden > HIDDEN_MS) end();
  };
  const timer = setTimeout(end, ASKED_MS);
  life.signal.addEventListener('abort', end);
  window.addEventListener('online', end);
  document.addEventListener('visibilitychange', seen);
  try { return await send(agentId, '', here, life, stop.signal); }
  finally {
    clearTimeout(timer);
    life.signal.removeEventListener('abort', end);
    window.removeEventListener('online', end);
    document.removeEventListener('visibilitychange', seen);
  }
}

/** Where the websites the person agreed to are kept, beside the browser's cookies (store.js). */
export const agreedKey = (agentId, userId) => JSON.stringify([userId, agentId, 'agreed sites']);

/** One question at a time; true, false, or null when the time ran out behind another one. */
let questions = Promise.resolve();
function ask(agentId, chat, { title, text, yes, no }, { signal, asks }) {
  const until = Date.now() + ASK_MS;
  const turn = questions.then(async () => {
    const other = chat !== chatOf(agentId) && (await chatNames.read([chat])).get(chat);
    const left = until - Date.now();
    if (left < 3000 || signal.aborted) return null;
    asks(chat);
    const stop = new AbortController();
    const end = () => stop.abort();
    const timer = setTimeout(end, left);
    signal.addEventListener('abort', end);
    return confirmDialog({ title, text: [text, other && `Asked in the chat “${other}”.`].filter(Boolean).join('\n\n'), approveLabel: yes, cancelLabel: no, signal: stop.signal })
      .finally(() => { clearTimeout(timer); signal.removeEventListener('abort', end); });
  });
  questions = turn.catch(() => {});
  return turn;
}

/** Does one call in the browser, asking the person where the agent may not decide: what `result` takes. */
async function perform(agentId, userId, call, life) {
  const { browserForAgent } = await import('./page.js');
  // It may have waited behind another call while the person left: their browser must not start again for the next one.
  if (life.signal.aborted) return null;
  const view = await browserForAgent(agentId, userId);
  if (!view) throw Object.assign(new Error('The person opened the browser of another agent.'), { kind: 'page_other_agent' });
  const key = agreedKey(agentId, userId);
  let agreed = call.ask_sites ? await readKept(key) ?? [] : [];
  let yes;
  for (let asked = 0; asked < 5; asked++) {
    const got = await view.agent(call, { yes, agreed });
    if (got.held) {
      const by = await controlBack(agentId, view, call, got.held, life);
      if (by === null) return null;
      if (by) return { error: THEIRS[by], started: false, kind: 'page_held' };
      // When the person closed that tab, the call must not go to another one of the chat.
      call.args = { ...call.args, tab: got.held.tab };
      asked--;
      continue;
    }
    if (!got.ask) return got;
    const answer = await ask(agentId, call.session, got.ask, life);
    view.answered();
    if (!answer) return got.output ? { output: got.output } : { error: answer === null ? BUSY : NOT_AGREED, started: false, kind: answer === null ? 'page_busy' : 'page_not_agreed' };
    // The run may have been stopped while the person thought about it.
    try { if ((await ack(agentId, call, life)).status !== 200) return null; }
    catch (error) {
      // What was already done is told as it is, as after a No.
      if (got.output && !life.signal.aborted) return { output: got.output };
      throw error;
    }
    if (got.ask.site) { agreed = [...agreed, got.ask.site]; await keep(key, agreed); } else yes = got.ask.mark;
  }
  return { error: 'The page kept changing while the person was asked. Read the page again.', started: false, kind: 'page_changing' };
}

/** The server's word on the person's newest message, with the time it came: a call may wait before it is done. */
const heardNow = (spoke) => spoke && { ...spoke, got: Date.now() };

/** Chat → when a call of it last waited for the person to give a tab back. */
const waited = new Map();
/** Waits until the person gives the tab back: '' then, what keeps the agent out (THEIRS) when they do not, null when the run was stopped. */
async function controlBack(agentId, view, call, { tab }, life) {
  const until = call.taken + CONTROL_MS;
  for (;;) {
    waited.set(call.session, Date.now());
    const left = until - Date.now();
    const by = await view.freed(tab, Math.max(0, Math.min(STILL_MS, left))).catch(() => 'closed');
    const still = await ack(agentId, call, life);
    if (still.status !== 200) return null;
    if (!by || by === 'closed') return by;
    // A message of theirs from another window gives it back too.
    call.spoke = heardNow(still.body.spoke);
    await view.heard(call.session, call.spoke);
    if (left <= 0) return view.freed(tab, 0).catch(() => 'closed');
  }
}

/** The calls of each chat, one after another; those of other chats go on meanwhile. */
const turns = new Map();
async function work(agentId, userId, call, life) {
  if ((await ack(agentId, call, life)).status !== 200) return;
  call.taken = Date.now();
  call.spoke = heardNow(call.spoke);
  const turn = (turns.get(call.session) ?? Promise.resolve()).then(async () => {
    let late = Date.now() - call.taken > TURN_MS;
    // Behind a call that waited for the tab, this one is not too late: it goes on, or hears the same at once.
    if (late && waited.get(call.session) > call.taken) {
      const still = await ack(agentId, call, life).catch(() => null);
      if (still && still.status !== 200) return;
      late = !still;
    }
    await answer(agentId, userId, call, late, life);
  })
    .catch((error) => console.warn('browser:', error?.message));
  turns.set(call.session, turn);
  void turn.then(() => { if (turns.get(call.session) === turn) turns.delete(call.session); });
}

async function answer(agentId, userId, call, late, life) {
  let result;
  try { result = late ? { error: BUSY, started: false, kind: 'page_busy' } : await perform(agentId, userId, call, life); }
  catch (error) { result = { error: error?.message || String(error), started: error?.started === true, kind: error?.kind || 'page_failed' }; }
  tellChat(agentId, call.session, '');
  if (!result || life.signal.aborted) return;
  // The app restarts or the connection is down: what was done on the website must not get lost.
  let status = 0;
  for (;;) {
    status = await send(agentId, '/result', { id: call.id, ...result }, life).then((got) => got.status, () => 0);
    if (life.signal.aborted) return;
    if (status && status < 500) break;
    if (Date.now() - call.taken > RESULT_MS) throw new Error('The result could not be sent.');
    await later(RETRY_MS);
  }
  if (status === 413) await send(agentId, '/result', { id: call.id, error: 'The page has too much to send at once.', started: true, kind: 'page_too_large' }, life);
}

// A window opened by such a link: its address is read here, before followLinks takes it out.
const opened = readLink(window.location.href);
if (opened?.url) want(opened);

/** Links in chat messages open a new window, which would start an empty browser: these stay here. `openLink`
 *  opens one where there is no Browser page to go to. */
function followLinks(userId, agents, openLink, signal) {
  const byId = (link) => ({ ...link, agentId: agents().find((agent) => agent.shortName === link.agentId)?.id || link.agentId });
  if (opened?.url && byId(opened).agentId !== opened.agentId) want(byId(opened));
  // Taken once: a reload later shows the page that is open then, not the link's again.
  const here = new URL(window.location.href);
  if (readLink(here.href)?.url) {
    for (const name of ['page', 'pageChat', 'pageTab']) here.searchParams.delete(name);
    window.history.replaceState(window.history.state, '', here.href);
  }
  document.addEventListener('click', (event) => {
    if (event.defaultPrevented || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const read = readLink(event.target.closest?.('a[href]')?.href || '');
    if (!read) return;
    const link = byId(read);
    event.preventDefault();
    show(link);
  }, { signal });
  // The tag of something the person pointed at (chat/core/pointed.js).
  document.addEventListener('agent-browser:point', ({ detail: { agentId, chat, element } }) => {
    show({ agentId, url: element.url, chat: element.persons_tab ? '' : chat, tab: element.tab, element });
  }, { signal });
  function show(link) {
    if (openLink) { openLink(link); return; }
    want(link);
    const hash = `#/agents/${encodeURIComponent(link.agentId)}/browser`;
    if (window.location.hash !== hash) window.location.hash = hash;
    else void import('./page.js').then((page) => page.arriveAt(link.agentId, userId)).catch((error) => console.warn('browser:', error?.message));
  }
}

/**
 * Starts it for the signed-in person or a visitor (`userId` is visitor.js `keptAs`); `agents()` lists their agents as the shell knows them. A website's chat
 * (web/embed/browser.js) has no Browser page and may be closed or change its person: it gives `website`, with
 * `visible()`, whether the person sees the chat, and `asks(chat)`, which hears that the agent asks them something.
 * Returns { session(surface, session), runs(surface, runs), end() }: `end` stops everything of this person.
 */
export function linkAgentBrowser({ userId, agents, website = null }) {
  void nowHere(userId);
  const mine = new AbortController();
  const { signal } = mine;
  const life = { signal, asks: website?.asks ?? (() => {}) };
  /** The chats on this page: surface → { agentId, id, live, runs }. */
  const chats = new Map();
  let shown = null;
  /** Agents asked for now, and those that use another browser. */
  const asking = new Set();
  const off = new Set();

  const has = (agentId) => agents().some((agent) => agent.id === agentId && agent.browserControl);
  function wanted(agentId) {
    if (signal.aborted) return false;
    for (const surface of chats.keys()) if (!surface.isConnected) chats.delete(surface);
    return (shown?.agentId === agentId && shown.element.isConnected)
      || [...chats.values()].some((chat) => chat.live && chat.agentId === agentId);
  }

  /** What tells the server which of the person's windows to ask first: the one with the chat in it. */
  const here = (agentId) => ({
    chats: [...chats].filter(([surface, chat]) => surface.isConnected && chat.agentId === agentId && chat.id).map(([, chat]) => chat.id),
    visible: !document.hidden && (website?.visible() ?? true),
  });

  /** The run a call belongs to: a chat has one at work at a time. */
  const runOf = (id) => liveRun([...chats.values()].find((chat) => chat.id === id && chat.live)?.runs ?? []);

  /** The card of the browser in each chat on this page (web/chat/browser/card.js). */
  const cards = new Map();
  async function showCard(surface, agentId, id) {
    cards.get(surface)?.destroy();
    cards.delete(surface);
    if (!id || !has(agentId) || surface.closest('[data-chat-preview]')) return;
    const { mountChatBrowser } = await import('../../../chat/browser/card.js');
    const chat = chats.get(surface);
    if (signal.aborted || !surface.isConnected || cards.has(surface) || chat?.id !== id) return;
    const toPage = website ? undefined : () => { window.location.hash = `#/agents/${encodeURIComponent(agentId)}/browser`; };
    const card = mountChatBrowser({ surface, agentId, userId, chat: id, toPage });
    cards.set(surface, card);
    card.runs(chat.runs);
  }

  async function follow(agentId) {
    if (!agentId || asking.has(agentId) || off.has(agentId) || !has(agentId)) return;
    asking.add(agentId);
    try {
      while (wanted(agentId)) {
        let got;
        const asked = Date.now();
        try { got = await next(agentId, here(agentId), life); } catch { got = { status: 0, again: Date.now() - asked > RETRY_MS }; }
        if (signal.aborted) break;
        // A website's chat renews its own sign-in; this ends when it cannot.
        if ((got.status === 401 && !website) || got.status === 403 || got.body?.off) { off.add(agentId); break; }
        if (got.status !== 200) { if (!got.again) await later(RETRY_MS); continue; }
        if (got.body.call) await work(agentId, userId, { ...got.body.call, run: runOf(got.body.call.session) }, life).catch((error) => console.warn('browser:', error?.message));
      }
    } finally { asking.delete(agentId); }
  }

  function update(surface, change) {
    const chat = { agentId: '', id: '', live: false, runs: [], ...chats.get(surface) };
    const next = { ...chat, ...change };
    chats.set(surface, next);
    // A new run may find another setting than the last one did.
    if (next.live && (!chat.live || chat.agentId !== next.agentId)) off.delete(next.agentId);
    if (next.live) void follow(next.agentId);
    const runs = new Map();
    for (const { agentId, id, live } of chats.values()) if (id) runs.set(agentId, [...runs.get(agentId) ?? [], { id, live }]);
    setRuns(runs);
  }

  /** The website's chat opens the page over its conversation, where a card stands ready for it. */
  const openLink = website && ((link) => {
    const surface = [...chats.keys()].find((item) => item.isConnected && item.chatBrowser && chats.get(item).agentId === link.agentId);
    surface?.chatBrowser.follow(link);
  });

  followLinks(userId, agents, openLink, signal);
  function session(target, opened) {
    const agentId = String(opened?.agent_id || (website && agents()[0].id) || '');
    const chat = String(opened?.id || '');
    update(target, { agentId, id: chat });
    void showCard(target, agentId, chat).catch((error) => console.warn('browser:', error?.message));
    if (!agentId || chatOf(agentId) === chat) return;
    setChat(agentId, chat);
    if (has(agentId)) void import('./page.js').then((page) => page.chatChanged(agentId, userId)).catch(() => {});
  }
  function runs(target, items) {
    const runs = items || [];
    update(target, { runs, live: runs.some((run) => isLiveRunStatus(run.status)) });
    cards.get(target)?.runs(runs);
  }
  document.addEventListener('chat:session', ({ target, detail }) => session(target, detail.session), { signal });
  document.addEventListener('chat:runs', ({ target, detail }) => runs(target, detail.runs), { signal });
  document.addEventListener('agent-browser:shown', ({ detail }) => {
    shown = detail;
    off.delete(detail.agentId);
    void follow(detail.agentId);
  }, { signal });
  return {
    session, runs,
    end() {
      if (signal.aborted) return;
      mine.abort();
      for (const card of cards.values()) card.destroy();
      cards.clear();
      chats.clear();
      forgetLinks();
      chatNames.forget();
      void import('./page.js').then((page) => page.endBrowser()).catch(() => {});
    },
  };
}
