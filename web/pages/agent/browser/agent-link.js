// Brings the agent's browser calls to the browser on this page and their results back
// (docs/browser-page.md, "The agent in this browser"). The app keeps one of these for all agents.
// It asks the server for work only while a chat with the agent has a run going or the agent's
// Browser page is shown, and not again until then once the agent uses another browser.
import { isLiveRunStatus } from '../../../chat/core/run-status.js';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { csrf } from '../../../shell/api.js';
import { chatNames } from './chat-names.js';
import { chatOf, linkTo, readLink, setChat, want } from './page-link.js';
import { keep, readKept } from './store.js';

/** How long a question to the person stays; the server waits two minutes for a result. */
const ASK_MS = 90_000;
const RETRY_MS = 5000;
/** How long a taken call may wait for its chat's earlier one; the server waits two minutes in all. */
const TURN_MS = 30_000;
const NOT_AGREED = 'The person did not allow this, so it was not done. Do not ask again for the same thing.';
const BUSY = 'The person was still answering another question, so this was not done. Try it once more.';
const PAGE = crypto.randomUUID();
const later = (ms) => new Promise((done) => { setTimeout(done, ms); });

async function send(agentId, path, body) {
  const answer = await fetch('/api/v3/browser/page/work' + path, {
    method: 'POST', credentials: 'same-origin', cache: 'no-store', body: JSON.stringify({ page: PAGE, ...body }),
    headers: { 'content-type': 'application/json', 'x-browser-agent': agentId, 'x-csrf-token': await csrf() },
  });
  return { status: answer.status, body: await answer.json().catch(() => ({})) };
}

/** Where the websites the person agreed to are kept, beside the browser's cookies (store.js). */
export const agreedKey = (agentId, userId) => JSON.stringify([userId, agentId, 'agreed sites']);

/** One question at a time; true, false, or null when the time ran out behind another one. */
let questions = Promise.resolve();
function ask(agentId, chat, { title, text, yes, no }) {
  const until = Date.now() + ASK_MS;
  const turn = questions.then(async () => {
    const other = chat !== chatOf(agentId) && (await chatNames.read([chat])).get(chat);
    const left = until - Date.now();
    if (left < 3000) return null;
    return confirmDialog({ title, text: [text, other && `Asked in the chat “${other}”.`].filter(Boolean).join('\n\n'), approveLabel: yes, cancelLabel: no, signal: AbortSignal.timeout(left) });
  });
  questions = turn.catch(() => {});
  return turn;
}

/** Does one call in the browser, asking the person where the agent may not decide: what `result` takes. */
async function perform(agentId, userId, call) {
  const { browserForAgent } = await import('./page.js');
  const view = await browserForAgent(agentId, userId);
  if (!view) throw new Error('The person opened the browser of another agent.');
  const key = agreedKey(agentId, userId);
  let agreed = call.ask_sites ? await readKept(key) ?? [] : [];
  let yes;
  for (let asked = 0; asked < 5; asked++) {
    const got = await view.agent(call, { yes, agreed });
    if (!got.ask) return got;
    const answer = await ask(agentId, call.session, got.ask);
    if (!answer) return got.output ? { output: got.output } : { error: answer === null ? BUSY : NOT_AGREED, started: false };
    // The run may have been stopped while the person thought about it.
    if ((await send(agentId, '/ack', { id: call.id })).status !== 200) return null;
    if (got.ask.site) { agreed = [...agreed, got.ask.site]; await keep(key, agreed); } else yes = got.ask.mark;
  }
  return { error: 'The page kept changing while the person was asked. Read the page again.', started: false };
}

/** The calls of each chat, one after another; those of other chats go on meanwhile. */
const turns = new Map();
async function work(agentId, userId, call) {
  if ((await send(agentId, '/ack', { id: call.id })).status !== 200) return;
  const taken = Date.now();
  const turn = (turns.get(call.session) ?? Promise.resolve()).then(() => answer(agentId, userId, call, Date.now() - taken > TURN_MS))
    .catch((error) => console.warn('browser:', error?.message));
  turns.set(call.session, turn);
  void turn.then(() => { if (turns.get(call.session) === turn) turns.delete(call.session); });
}

async function answer(agentId, userId, call, late) {
  let result;
  try { result = late ? { error: BUSY, started: false } : await perform(agentId, userId, call); }
  catch (error) { result = { error: error?.message || String(error), started: error?.started === true }; }
  if (!result) return;
  // Reading and scrolling follow another call, which gave the link already.
  if (result.output && !['read', 'scroll', 'close'].includes(call.args.action)) {
    result.output.page_link = linkTo(agentId, result.output.url, { chat: call.session, tab: result.output.tab });
    if (/^https?:/.test(result.output.url)) result.output.page_link_note = 'The page is open in the app on the person\'s device now. After opening a page for them, or when they ask to see it, give them the newest page_link, unchanged, as a Markdown link.';
  }
  const { status } = await send(agentId, '/result', { id: call.id, ...result });
  if (status === 413) await send(agentId, '/result', { id: call.id, error: 'The page has too much to send at once.', started: true });
}

// A window opened by such a link: its address is read here, before followLinks takes it out.
const opened = readLink(window.location.href);
if (opened?.url) want(opened);

/** Links in chat messages open a new window, which would start an empty browser: these stay here. */
function followLinks(userId) {
  // Taken once: a reload later shows the page that is open then, not the link's again.
  const here = new URL(window.location.href);
  if (readLink(here.href)?.url) {
    for (const name of ['page', 'pageChat', 'pageTab']) here.searchParams.delete(name);
    window.history.replaceState(window.history.state, '', here.href);
  }
  document.addEventListener('click', (event) => {
    if (event.defaultPrevented || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const link = readLink(event.target.closest?.('a[href]')?.href || '');
    if (!link) return;
    event.preventDefault();
    want(link);
    const hash = `#/agents/${encodeURIComponent(link.agentId)}/browser`;
    if (window.location.hash !== hash) window.location.hash = hash;
    else void import('./page.js').then((page) => page.arriveAt(link.agentId, userId)).catch((error) => console.warn('browser:', error?.message));
  });
}

/** Starts it for the signed-in person; `agents()` lists their agents as the shell knows them. */
export function linkAgentBrowser({ userId, agents }) {
  /** The chats on this page: surface → { agentId, id, live }. */
  const chats = new Map();
  let shown = null;
  /** Agents asked for now, and those that use another browser. */
  const asking = new Set();
  const off = new Set();

  const has = (agentId) => agents().some((agent) => agent.id === agentId && agent.browserControl);
  function wanted(agentId) {
    for (const surface of chats.keys()) if (!surface.isConnected) chats.delete(surface);
    return (shown?.agentId === agentId && shown.element.isConnected)
      || [...chats.values()].some((chat) => chat.live && chat.agentId === agentId);
  }

  /** What tells the server which of the person's windows to ask first: the one with the chat in it. */
  const here = (agentId) => ({
    chats: [...chats].filter(([surface, chat]) => surface.isConnected && chat.agentId === agentId && chat.id).map(([, chat]) => chat.id),
    visible: !document.hidden,
  });

  async function follow(agentId) {
    if (!agentId || asking.has(agentId) || off.has(agentId) || !has(agentId)) return;
    asking.add(agentId);
    try {
      while (wanted(agentId)) {
        let got;
        try { got = await send(agentId, '', here(agentId)); } catch { got = { status: 0 }; }
        if (got.status === 401 || got.status === 403 || got.body?.off) { off.add(agentId); break; }
        if (got.status !== 200) { await later(RETRY_MS); continue; }
        if (got.body.call) await work(agentId, userId, got.body.call).catch((error) => console.warn('browser:', error?.message));
      }
    } finally { asking.delete(agentId); }
  }

  function update(surface, change) {
    const chat = { agentId: '', id: '', live: false, ...chats.get(surface) };
    const next = { ...chat, ...change };
    chats.set(surface, next);
    // A new run may find another setting than the last one did.
    if (next.live && (!chat.live || chat.agentId !== next.agentId)) off.delete(next.agentId);
    if (next.live) void follow(next.agentId);
  }

  followLinks(userId);
  document.addEventListener('chat:session', ({ target, detail }) => {
    const agentId = String(detail.session?.agent_id || '');
    const chat = String(detail.session?.id || '');
    update(target, { agentId, id: chat });
    if (!agentId || chatOf(agentId) === chat) return;
    setChat(agentId, chat);
    if (has(agentId)) void import('./page.js').then((page) => page.chatChanged(agentId, userId)).catch(() => {});
  });
  document.addEventListener('chat:runs', ({ target, detail }) => update(target, { live: (detail.runs || []).some((run) => isLiveRunStatus(run.status)) }));
  document.addEventListener('agent-browser:shown', ({ detail }) => {
    shown = detail;
    off.delete(detail.agentId);
    void follow(detail.agentId);
  });
}
