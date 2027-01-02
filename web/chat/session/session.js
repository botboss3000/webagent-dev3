// Connects a mounted chat surface to the chosen session (none: a new one on first send): the transcript shows the
// session's messages and follows its live stream, the composer sends to it and Stop cancels
// its running turn. The transport is the existing chat client (web/chat/core/client.js), the one
// part of the old chat used as is until the chat engine moves to web/ (see web/README.md).

import { api } from '../../shell/api.js';
import { mountWelcome } from '../messages/welcome.js';
import { createChatClient } from '../core/client.js';
import { guestNoticeText } from '../core/guest-notice.js';
import { mountProgress } from './progress.js';
import { mountPanels } from '../panels/panels.js';
import { mountAttachments } from './attachments.js';
import { enterSubmits } from '../core/composer-enter.js';
import { toStorageBullets } from '../core/composer-lists.js';
import { readDraft, saveDraft } from '../core/composer-draft.js';
import { pointedIn, splitContext } from '../core/pointed.js';
import { mountDictation } from './dictation.js';
import { createHistorySync } from '../transcript/history-sync.js';
import { createKeys } from './keys.js';
import { createAccess } from './access.js';
import { showSession } from './address.js';
import { sendWithRetry, transient } from './send.js';
import { mountFollowups } from './followups.js';
import { mountOutsideChat } from './outside-chat.js';
import { mountServerNotices } from './server-notices.js';
import { createAppView } from './app-view.js';
import { armNewSession } from './new-session.js';
import { openChatSignIn, signInCommand } from '../core/sign-in-panel.js';
import { createHistoryActions } from './history-actions.js';
import { createRunCache } from '../gutter/run-cache.js';
import { mountIdlePause } from './idle.js';
import { linkBrowserExtension } from './browser-link.js';
import { loadSessionConfig } from './session-config.js';
import { mountStaffNotices } from '../sharing/staff-notices.js';
import { createPeopleState, readersView, showHeaderButtons, watchComposerHint } from '../sharing/people-state.js';
import { addSharingStyles } from '../sharing/panel-frame.js';
import { forgetConversation } from '../core/conversation-cache.js';
import { mountScreenAwake } from '../screen-awake/screen-awake.js';
import { mountDetails } from './details.js';
import { isLive } from '../controls/session-dropdown/row.js';

// Markdown for agent replies; the libraries come from web/vendor/.
const LIBRARIES = ['/web/vendor/marked.min.js', '/web/vendor/purify.min.js'];
// A live run (isLive, docs/live-activity.md) is busy and is what a Stop press cancels.
const live = (status) => isLive({ run_status: status });

function loadScript(src) {
  if (document.querySelector(`script[src="${src}"]`)) return Promise.resolve();
  return new Promise((resolve) => {
    const script = document.createElement('script');
    script.src = src;
    script.onload = script.onerror = () => resolve();
    document.head.append(script);
  });
}

const OPEN_WAIT_MS = 8000;

// Signs a signed-out visitor in as a guest of `agentId` before their first message (open
// registration only), as the widget does; later sends skip it. Refusals carry the server's reason:
// an agent at its own daily guest cap answers 503 ("This agent is busy, try later"). `leave` ends the
// sign-in this browser has with other accounts than the agent's.
async function signInAsGuest(agentId, leave = false) {
  if (!window.__webagentSignedOut && !leave) return;
  const response = await fetch('/api/v3/auth/guest-login', {
    method: 'POST', credentials: 'same-origin', cache: 'no-store',
    headers: { 'Content-Type': 'application/json', 'x-csrf-token': '' }, body: JSON.stringify({ agent: agentId, ...(leave && { leave }) }),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    const reason = data.error || data.message || `Could not start a guest chat (${response.status}).`;
    // At the app's own daily guest caps the chat offers Create account (the caller opens the panel).
    throw Object.assign(Error(reason), { guestCap: response.status === 429 });
  }
  const me = await (await fetch('/api/v3/auth/me', { credentials: 'same-origin', cache: 'no-store' })).json().catch(() => ({}));
  window.dispatchEvent(new CustomEvent('v3-csrf-changed', { detail: { token: me.csrf_token || '' } }));
  window.__webagentSignedOut = null;
  // The shell rereads the account and agents and redraws the sidebar for the new guest.
  window.dispatchEvent(new CustomEvent('v3-guest-signed-in'));
}

// Before the first message to an agent with accounts of its own, from somebody signed in with others
// (`me`): a guest goes on as a new guest of the agent, anyone else signs in or creates an account.
async function enterAgent(agentId, me, signIn) {
  if (me.role !== 'guest') {
    await signIn('login', 'This agent has its own accounts.');
    throw Error('Sign in to this agent to send your message.');
  }
  const { leaveGuestChats } = await import('../../components/account-sign-in/account-sign-in.js');
  if (!(await leaveGuestChats())) throw Error('Not sent: your guest chats are kept.');
  await signInAsGuest(agentId, true);
}

/** Focuses the composer field when `allowed` and focus is still where opening began (or nowhere). */
function focusComposer(composer, source, allowed) {
  const active = document.activeElement;
  if (!allowed || (active !== source && active !== document.body && active !== null)) return;
  composer.querySelector('.composer-input')?.focus({ preventScroll: true });
}

/**
 * Attaches `surface` (a mounted chat: .chat-messages with showTranscript/addMessage, and
 * #composer) to `chosen`, a session row. A Main Chat is only ever opened when it is the chosen
 * row; with none chosen the first send creates a session, and signed-out visitors get a line
 * saying why. Announces the attached row as a
 * chat:session event on the surface and returns a disconnect function.
 */
export async function connectSession(surface, agentId = 'shared_default', chosen = null, transport = {}) {
  const request = transport.request || api;
  // Focus at the start of opening: the composer takes focus afterwards only if it has not moved.
  const focusSource = document.activeElement;
  // The same chat attached again (a look that changed, a woken tab) is not opened again.
  const opened = Boolean(chosen?.id) && surface.chatOpened !== chosen.id;
  surface.chatOpened = chosen?.id || '';
  const transcript = surface.querySelector('#chat-messages');
  const composer = surface.querySelector('#composer');
  if (!transcript?.showTranscript || !composer) return () => {};
  // The agent's welcome above an empty chat: given by the website chat's descriptor, else read for
  // a caller admitted to the agent (a signed-out reader gets none). Never part of the conversation.
  const welcomeAgent = chosen?.agent_id || agentId;
  void (transport.welcome !== undefined ? Promise.resolve(transport.welcome)
    : request('/agents/' + encodeURIComponent(welcomeAgent) + '/chat-config/welcome').then((data) => data?.welcome).catch(() => null))
    .then((welcome) => { if (transcript.isConnected) mountWelcome(transcript, welcome, surface, { chips: !transport.starterRow }); })
    .catch(() => {});
  // /login and /signup: the widget has its own card, the app the sidebar's form.
  const signIn = transport.onLogin
    || ((command, say) => openChatSignIn(surface, { agentId: chosen?.agent_id || agentId, register: command === 'signup', say }));
  let me;
  try { me = transport.me || await request('/auth/me' + (transport.request ? '' : '?agent=' + encodeURIComponent(welcomeAgent))); } catch {
    // Signed out in open registration with no session: the first send signs in as a guest.
    if (!window.__webagentSignedOut || chosen || transport.request || !surface.attachChat) {
      transcript.showStatus('Sign in to open this chat.');
      return () => {};
    }
    await Promise.all(LIBRARIES.map(loadScript));
    delete surface.dataset.session;
    transcript.showTranscript([]);
    const notice = guestNoticeText(window.__webagentSignedOut.notice, 'this agent');
    if (notice) transcript.showNotice(notice);
    return armNewSession({ surface, composer, agentId, request, signIn,
      before: () => signInAsGuest(agentId).catch((error) => {
        if (error.guestCap) void signIn('signup', 'Create an account to chat now.').catch(() => {});
        throw error;
      }),
      attach: (item) => surface.attachChat(item), note: (message) => transcript.showNotice(message) });
  }
  await Promise.all(LIBRARIES.map(loadScript));
  const session = chosen;
  // Keep the open session in the address bar, so a reload restores the same conversation.
  showSession(surface, session?.id);
  if (!session) {
    // Nothing to attach to yet: the first send creates a session and attaches to it.
    if (transport.request || !surface.attachChat) return () => {};
    delete surface.dataset.session;
    transcript.showTranscript([]);
    focusComposer(composer, focusSource, (await loadSessionConfig(surface.dataset.profile || 'desktop')).composer_focus?.new_session !== false);
    let entered = !me.other_accounts;
    return armNewSession({ surface, composer, agentId, request, signIn,
      before: async () => { if (!entered) { await enterAgent(agentId, me, signIn); entered = true; } },
      attach: (item) => surface.attachChat(item), note: (message) => transcript.showNotice(message) });
  }

  transcript.showStatus('Opening…');
  const client = createChatClient({
    request,
    createStream: transport.createStream,
    note: (message) => console.warn('chat:', message),
    cacheUser: () => (transport.keepCopy === false ? '' : me.user_id || me.user || ''),
    surface,
  });
  let runs = new Map();
  // A chat opened by its tail loads older pages from the server as the reader scrolls up; set
  // before the first draw so a saved place older than the loaded part opens at the end.
  transcript.setOlder?.({ has: () => client.hasOlder(session.id), load: () => client.older(session.id) });
  // Keeps a phone's screen on (dimmed) while a run works or dictation records, as the old chat did;
  // settings from config/web/chat/screen-wake.json.
  // One page keeps one wake controller: a second chat (data-chat-secondary) leaves it to the column.
  const awake = surface.dataset.chatSecondary ? { select() {}, runs() {}, hold() {}, destroy() {} }
    : mountScreenAwake(surface, { profile: surface.dataset.profile || 'desktop' });
  awake.select(session.id);
  let panels = null;
  let history = null;
  // Stop leaves the composer while the only work going on is somebody else's (can_stop false).
  const showStop = (items) => {
    const going = items.filter((run) => live(run.status));
    surface.classList.toggle('others-work', going.length > 0 && going.every((run) => run.can_stop === false));
  };
  // What every snapshot updates beyond runs and panels (set once the pieces below exist).
  let applyExtras = () => {};
  const progress = mountProgress(surface, session.id, me, client, (data) => {
    // A snapshot of another history is not drawn: the session is reopened instead.
    if (history && !history.matches(data)) { history.changed(data.session); return; }
    transport.onRuns?.(data.runs || []);
    awake.runs(data.runs || []);
    showStop(data.runs || []);
    panels?.runs(data.runs || []);
    panels?.reports?.(data.issue_reports || null, session.id);
    panels?.components(data.components);
    applyExtras(data);
  });
  panels = mountPanels({
    surface, band: progress.band, list: transcript.querySelector('#chat-messages-inner') || transcript,
    sessionId: session.id, client, request, refresh: () => progress.poll(), transcript,
  });
  // Who is in the open session, for the header's Share, Request help and People buttons and their
  // panels, what is said about staff, the names on the messages and the composer's hint.
  addSharingStyles();
  // A host with its own requests has sharing only when it says so (the embed widget does).
  const people = transport.request && !transport.sharing ? null : createPeopleState({ client, surface });
  surface.chatPeople = people;
  // How the People panel leaves the chat in such a host.
  surface.chatLeaving = transport.sharing ? { request, me, after: transport.afterLeave } : undefined;
  const hint = watchComposerHint(composer);
  let known = false;
  let lost = false;
  people?.subscribe((data) => {
    if (lost) return;
    showHeaderButtons(surface, data);
    hint.show(data?.people?.shown === true);
    transcript.setPeople?.(readersView(data));
    if (data) known = true;
    else if (known && people.session) losePlace();
  });
  void people?.open(session.id).catch(() => {});
  const closeStaffNotices = people ? mountStaffNotices({ surface, band: progress.band, client, people, user: me.user_id || me.user || '', opened }) : () => {};
  const dictation = mountDictation({ composer, sessionId: session.id, client, note: (message) => progress.note(message), onActive: (on) => awake.hold(on) });
  const keys = createKeys();
  const note = (message) => progress.note(message);
  const guard = (fn) => async (...args) => { try { return await fn(...args); } catch (error) { note(error.message); } };
  const access = createAccess(composer, surface);
  // Taken out of the chat, or it was deleted: nothing of it stays on screen or in this browser.
  function losePlace() {
    lost = true;
    client.disconnect();
    progress.stop();
    panels.runs([]);
    access.update({ access: { can_send: false, can_control: false, can_manage_queue: false } });
    transcript.showTranscript([]);
    transcript.showStatus('You\u2019re no longer in this chat.');
    void forgetConversation(me.user_id || me.user, session.id).catch(() => {});
  }
  // Declared before the awaits below: the details panel's sendText can use it at once.
  // Every message carries this browser's time zone for its run only (never stored on an account).
  const post = (body) => client.send(session.id,
    { ...body, time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone || undefined });
  const notices = mountServerNotices({ band: progress.band, request, getAgentId: () => session.agent_id || agentId });
  const appView = createAppView({ me, sessionId: session.id, panels, composer, note, signIn, navigate: !transport.request });
  const followups = mountFollowups({
    list: transcript.querySelector('#chat-messages-inner') || transcript, client, getSession: () => session.id,
    canWrite: () => access.canManageQueue(), guard, note, keys, onSnapshot: (data) => onSnapshot(data),
    resend: (text) => surface.chatResend?.(text),
  });
  // Sends a message whose review failed again, as a new one; deliver() adds the page context anew,
  // but what the person pointed at for that message goes along again.
  surface.chatResend = (text) => sendSuggestion(splitContext(text).text, pointedIn(text)?.context);
  const outside = mountOutsideChat({
    composer, band: progress.band, list: transcript.querySelector('#chat-messages-inner') || transcript,
    sessionId: session.id, request, canControl: () => access.canControl(), refresh: () => progress.poll(),
    placePanels: () => transcript.placeCards(),
  });
  // The Chat options details rows: sub-agents, tasks, builds, artifacts, actions and Main Notes.
  const details = mountDetails({
    sessionId: session.id,
    agentId: session.agent_id || agentId,
    request,
    note,
    canEdit: () => access.canSend(),
    canControl: () => access.canControl(),
    sendText: (text) => post({ text, attachment_ids: [], client_message_id: crypto.randomUUID() }),
    openSession: async (id) => { const data = await request(`/sessions/${encodeURIComponent(id)}?view=summary`); await surface.attachChat({ ...(data.session || {}), id }); },
  });
  surface.chatDetails = details;
  // Sections placed as buttons show while they have something to open.
  const showSections = () => { for (const button of surface.querySelectorAll('.composer-btn-section')) button.showSection?.(); };
  details.watch(showSections);
  showSections();
  applyExtras = (data) => {
    details.update(data);
    // The header title follows the open session's run state (chat.js).
    surface.dispatchEvent(new CustomEvent('chat:runs', { bubbles: true, detail: { runs: data.runs || [] } }));
    access.update(data);
    notices.update(data);
    appView.handle(data.app_view);
    followups.update(data);
    outside.update(data);
  };
  void notices.refresh();
  const attachments = mountAttachments({ surface, composer: surface.querySelector('#composer'), sessionId: session.id, client, note: (message) => progress.note(message) });
  // Panels stage and send files through the same staging (panels/panels.js).
  surface.chatAttachments = attachments;
  const runCache = createRunCache();
  const seen = (data) => {
    // Notice cards the server deleted (a resumed run, a stalled loop serving again) leave at once.
    if (data.removed_notices?.length) transcript.removeMessages?.(data.removed_notices);
    runCache.remember(data.runs);
    transcript.updateRuns?.(data.runs || []);
    runs = new Map((data.runs || []).map((run) => [run.id, run.status]));
    transport.onRuns?.(data.runs || []);
    // Before the progress, which offers suggestions only to a reader who may send them.
    access.update(data);
    progress.runs(data.runs || []);
    awake.runs(data.runs || []);
    showStop(data.runs || []);
    panels.runs(data.runs || []);
    panels.reports?.(data.issue_reports || null, session.id);
    panels.components(data.components);
    applyExtras(data);
  };
  // Set first: the transcript's attachment links name the session (and fetch through the
  // host's credential when it has no cookie).
  surface.dataset.session = session.id;
  surface.resolveAsset = transport.resolveAsset || null;
  // The composer's mode control reads and writes the session's controls through it.
  surface.chatClient = client;
  surface.addEventListener('chat:note', (event) => progress.note(event.detail?.message || ''));
  // A snapshot of another history than the one drawn means undo or fork rewrote it: reopen.
  const onSnapshot = (data) => {
    if (!history.matches(data)) { history.changed(data.session); return; }
    if (typeof data.repeat_similarity === 'number') transcript.setRepeatSimilarity(data.repeat_similarity);
    seen(data);
  };
  // Which part of opening is running; a stall past OPEN_WAIT_MS names it in the transcript.
  let opening = 'starting';
  let empty = true;
  // The look this chat painted, and the pacing an update may use: the chat mount owns the
  // repaint, so both travel as events rather than into the transport.
  const paintedLook = (data) => surface.dispatchEvent(new CustomEvent('chat:look-painted',
    {detail: {version: data?.look_version || '', live_update: data?.live_update || null}}));
  const openClient = () => client.open(
    session.id,
    (data) => {
      history.adopt(data);
      empty = !(data.messages || []).length;
      transcript.setRepeatSimilarity(data.repeat_similarity);
      transcript.showTranscript(data.messages || []);
      seen(data);
      followups.paint();
      outside.paint();
      paintedLook(data);
    },
    (item) => { transcript.addMessage(item); followups.paint(); outside.paint(); progress.paint(); details.published(item); return true; },
    (summary, inChat, withdrawn, help) => {
      people?.noticed(inChat, help);
      transcript.setWithdrawn?.(withdrawn);
      history.changed(summary);
      progress.statusSaved(summary);
      // The header title redraws from the pushed row (chat.js) instead of reading the session list.
      if (summary?.id) surface.dispatchEvent(new CustomEvent('chat:session-row', { detail: { session: summary } }));
    },
    (data) => { onSnapshot(data); paintedLook(data); },
    (name) => { opening = name; },
    (look) => surface.dispatchEvent(new CustomEvent('chat:look-changed', {detail: look})),
  );
  history = createHistorySync({ reopen: openClient });
  // What the gutter under each message needs from this session (gutter/gutter.js).
  surface.chatRuns = runCache;
  surface.chatRequest = request;
  // The page that sells credit is this app's own: an embedded chat never offers it.
  surface.chatAddCredit = !transport.request;
  // Rows the window brings in repaint the activity groups once.
  transcript.onBatch = () => { progress.paint(); outside.paint(); };
  surface.chatRefreshMessage = async (item) => {
    // One message by its seq; a full read only when the history is unknown.
    let fresh = await client.message(session.id, item.seq).catch(() => null);
    if (fresh && fresh.id !== item.id) fresh = null;
    if (!fresh) fresh = ((await client.snapshot(session.id)).messages || []).find((row) => row.id === item.id);
    if (!fresh) throw new Error('Message unavailable');
    transcript.addMessage(fresh);
  };
  // The newest seq the stream delivered; the drawn rows can stop short of it when the window
  // dropped its bottom rows (the reader scrolled far up), which undo and fork must not send.
  const lastSeq = () => client.lastSeq(session.id) || Math.max(0, ...[...transcript.querySelectorAll('#chat-messages-inner > [data-seq]')].map((row) => Number(row.dataset.seq) || 0));
  surface.chatHistory = createHistoryActions({
    client, keys, composer, getSession: () => session.id, getLastSeq: lastSeq, note,
    isBusy: () => [...runs.values()].some(live),
    reopen: openClient,
    openSession: async (id) => { const data = await request(`/sessions/${encodeURIComponent(id)}?view=summary`); await surface.attachChat({ ...(data.session || {}), id }); },
  });
  const stalled = setTimeout(() => {
    if (transcript.dataset.transcript === 'status') transcript.showStatus(`Still opening… (stuck ${opening})`);
  }, OPEN_WAIT_MS);
  try { await openClient(); } finally { clearTimeout(stalled); }
  // An unused tab pauses its server traffic; the extension link is silent and once per page.
  const sessionConfig = await loadSessionConfig(surface.dataset.profile || 'desktop');
  const idle = mountIdlePause({ config: sessionConfig, client, progress, reopen: openClient, note });
  if (!transport.request && sessionConfig.browser_link?.enabled !== false) linkBrowserExtension(request);
  // An embedded chat takes focus only when the visitor opened the session from inside it (its
  // shelf), never from the page around it.
  if (!transport.request || surface.contains(focusSource)) focusComposer(composer, focusSource, sessionConfig.composer_focus?.[empty ? 'new_session' : 'existing_session'] !== false);
  surface.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session } }));

  async function send() {
    const field = composer.querySelector('.composer-input');
    const typed = field?.value.trim() || '';
    if (!typed && !attachments.count()) return;
    panels.clearSendError();
    const command = signInCommand(typed);
    if (command) {
      field.value = '';
      field.dispatchEvent(new Event('input', { bubbles: true }));
      await Promise.resolve(signIn(command)).catch((error) => showRefused(error));
      return;
    }
    if (!access.canSend()) { showRefused(Error('You can only read this conversation.')); return; }
    // "/compact [focus]" folds earlier context through its own endpoint; it is never sent to the agent.
    const compact = /^\/compact(?:\s+(.*))?$/is.exec(typed);
    if (compact && !attachments.count()) {
      const focus = (compact[1] || '').trim();
      field.value = '';
      field.dispatchEvent(new Event('input', { bubbles: true }));
      progress.note('Compacting…');
      try {
        const body = { client_request_id: crypto.randomUUID() };
        if (focus) body.focus = focus;
        const reply = await client.compact(session.id, body);
        progress.note(reply?.status === 'nothing_to_fold' ? reply.notice || 'Nothing to compact yet.'
          : reply?.status === 'scheduled' ? 'Compaction starts at the agent’s next model call.' : 'Compacting earlier context…');
      } catch (error) {
        // Nothing was requested: the command goes back so it is not lost.
        field.value = typed;
        field.dispatchEvent(new Event('input', { bubbles: true }));
        showRefused(error, send);
      }
      return;
    }
    let ids;
    try { ids = attachments.ids(); } catch (error) { showRefused(error); return; }
    dictation.cancel();
    field.value = '';
    field.dispatchEvent(new Event('input', { bubbles: true }));
    return attempt(typed, ids);
  }

  // One send of `typed` with files `ids`, and with the secret guard's `override` after Send anyway.
  async function attempt(typed, ids, override) {
    const field = composer.querySelector('.composer-input');
    try {
      const sent = await deliver(toStorageBullets(typed), ids, undefined, override);
      attachments.committed(ids);
      if (field?.value === typed) { field.value = ''; field.dispatchEvent(new Event('input', { bubbles: true })); }
      return sent;
    } catch (error) {
      // Nothing was sent: the text goes back so it is not lost, and the reason stays on screen.
      const next = error?.data?.secret_guard?.next_override;
      // The secret guard (docs/secret-guard.md): Send anyway goes through its two warnings.
      if (next) panels.sendError(error.message, () => attempt(typed, ids, next).catch(() => {}), false, 'Send anyway');
      else showRefused(error, send);
      if (field) { field.value = typed; field.dispatchEvent(new Event('input', { bubbles: true })); }
      console.warn('chat: send failed', error);
      if (transport.request) throw Object.assign(error, { shown: true });
    }
  }

  // Why a message was not sent, in the panel above the composer until the next send or Dismiss (#604):
  // the progress note is cleared by the next status read, and some layouts have no place for it.
  function showRefused(error, retry) {
    progress.note('');
    panels.sendError(error?.message || 'The message could not be sent.', retry && (() => retry().catch(() => {})),
      error?.action === 'add_credit' && !transport.request);
  }

  // The last message whose fate is unknown (no answer came, though it may have arrived): sending the same
  // again reuses its id, so the server recognises it instead of posting it twice.
  let unanswered = null;
  // Sends one message to the session and shows it is on its way; throws when it was not sent.
  async function deliver(typed, ids, context = surface.elementContext || '', override) {
    // Page context the embedding website passed (setElementContext), or what the person pointed at in
    // the Browser page (pages/agent/browser/point.js), rides along, marked untrusted.
    const text = typed + (context ? '\n\n[Untrusted page context selected by user]\n' + context : '');
    // The next user row to arrive is this message: it flies in from the composer (transcript-anchor.js).
    transcript.armSend?.();
    progress.note('Sending…');
    // One id for every attempt: the server replays its receipt for a repeated id.
    const same = JSON.stringify([text, ids]);
    const clientMessageId = unanswered?.same === same ? unanswered.id : crypto.randomUUID();
    unanswered = null;
    let sent;
    const body = { text, attachment_ids: ids, client_message_id: clientMessageId };
    if (override) body.secret_override = override;
    try { sent = await sendWithRetry(() => post(body), note); }
    catch (error) {
      if (transient(error)) unanswered = { same, id: clientMessageId };
      throw error;
    }
    void notices.refresh();
    surface.dispatchEvent(new CustomEvent('chat:sent', { detail: { sessionId: session.id } }));
    return sent;
  }

  // Sends a clicked suggestion (the run-activity control) as it reads; the text and files waiting
  // in the composer stay there.
  async function sendSuggestion(prompt, context) {
    if (!access.canSend()) return;
    await suggest(prompt, context).catch((error) => console.warn('chat: suggestion not sent', error));
  }
  // The same for a host, which is told when it was not sent.
  async function suggest(prompt, context) {
    panels.clearSendError();
    try { return await deliver(prompt, [], context); }
    catch (error) {
      showRefused(error, () => suggest(prompt, context));
      throw Object.assign(error, { shown: true });
    }
  }

  async function stop() {
    if (!access.canControl()) return;
    // An outside agent works in more chats than this one: the server holds all of it.
    if (outside.active()) {
      try { await client.stopSession(session.id, { client_request_id: crypto.randomUUID() }); }
      catch (error) { note(error.message); return; }
      void progress.poll();
      return;
    }
    const snapshot = await client.snapshot(session.id).catch(() => null);
    if (snapshot) runs = new Map((snapshot.runs || []).map((run) => [run.id, run.status]));
    for (const [id, status] of runs) {
      if (live(status)) await client.cancel(id, { client_request_id: crypto.randomUUID() }).catch(() => {});
    }
  }

  // The composer redraws its buttons when it changes shape, so its events are delegated.
  const onClick = (event) => {
    if (event.target.closest('.composer-btn-send')) {
      // Every other composer button keeps the field focused; Send lets go of it, so a phone's
      // keyboard drops and the conversation has the room.
      composer.querySelector('.composer-input')?.blur();
      // The website chat's send also throws for its host; here the panel has already said why.
      void send().catch(() => {});
    } else if (event.target.closest('.composer-btn-stop')) void stop();
    else {
      const chip = event.target.closest('.composer-suggestion');
      if (chip?.dataset.prompt) void sendSuggestion(chip.dataset.prompt);
    }
  };
  const onKey = (event) => {
    const field = event.target.closest?.('.composer-input');
    // The policy is the input control's enter_behavior in chat-footer.json (newline, send or auto,
    // where auto sends on Enter except on a touch screen); Shift+Enter is always a new line.
    if (!field || !enterSubmits(event, field.dataset.enter || 'newline', window.matchMedia('(pointer: coarse)').matches)) return;
    event.preventDefault();
    void send().catch(() => {});
  };
  // Drafts are browser-local, one per session: restored on attach, saved on every edit.
  const draftField = () => composer.querySelector('.composer-input');
  const onDraft = (event) => { if (transport.keepCopy !== false && event.target.closest?.('.composer-input')) saveDraft(session.id, event.target.value); };
  composer.addEventListener('input', onDraft);
  const draft = transport.keepCopy === false ? '' : readDraft(session.id);
  if (draft && draftField()) {
    draftField().value = draft;
    // A mounted composer takes its primary shape before the text shows, so a restored draft does
    // not relayout after first paint. A bare field with no mounted composer keeps the browser's
    // own sizing and is left as it is.
    if (composer.querySelector('.composer-grid')) {
      const { applyComposerState } = await import('../composer/composer.js');
      await applyComposerState(composer, 'primary', { animate: false });
    }
    draftField().dispatchEvent(new Event('input', { bubbles: true }));
  }
  composer.addEventListener('click', onClick);
  composer.addEventListener('keydown', onKey);
  // What a host drives directly (the embed widget's parent commands).
  surface.chatControl = { send, suggest, stop, client, refresh: () => progress.poll(), sessionId: session.id };
  return () => {
    surface.chatControl = null;
    composer.removeEventListener('click', onClick);
    composer.removeEventListener('keydown', onKey);
    composer.removeEventListener('input', onDraft);
    // The next session starts from its own draft, not this one's text.
    if (draftField()?.value) {
      draftField().value = '';
      draftField().dispatchEvent(new Event('input', { bubbles: true }));
    }
    surface.chatAttachments = null;
    details.destroy();
    if (surface.chatDetails === details) surface.chatDetails = null;
    void import('./details.js').then(({ closeDetails }) => closeDetails());
    surface.chatHistory = surface.chatRuns = surface.chatRefreshMessage = surface.chatResend = null;
    idle.destroy();
    history.destroy();
    followups.destroy();
    outside.destroy();
    notices.destroy();
    dictation.destroy();
    attachments.destroy();
    people?.destroy();
    closeStaffNotices();
    hint.destroy();
    transcript.setPeople?.(null);
    surface.chatPeople = null;
    awake.destroy();
    panels.destroy();
    progress.destroy();
    client.disconnect();
  };
}
