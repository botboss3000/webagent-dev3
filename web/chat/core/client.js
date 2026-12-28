import { createAdministratorNotices, repositoryNoticeRenderer } from './administrator-notices.js';
import { decisions } from './decisions.js';
import { readConversation, saveConversation, extendConversation, forgetConversation, mergeDelta } from './conversation-cache.js';

// V3 transport only: cookie/CSRF request policy is supplied by the shell.
/**
 * Builds the v3 chat transport around the shell-authenticated request helper and an SSE stream.
 * Stream epochs fence stale sessions; snapshot recovery fills gaps after delivery or connection failures.
 * @param {object} options Supplies request, notices, stream creation, and timer adapters.
 * @returns {object} Session, run, attachment, voice, approval, and recovery request methods.
 * Errors from the initial session request propagate; stream recovery retries back off to 30 s
 * and continue until a snapshot succeeds or the session closes.
 */
// Locates the v3 chat transport and sequence-based stream recovery
// cacheUser names the signed-in user for the conversation cache; '' disables it. `surface` is the
// chat the client serves: its repository notices go to that chat's action panel.
export function createChatClient({request, note, issues, clearNoticeFrom = () => {}, createStream, EventSourceClass = EventSource,
  setTimeoutFn = globalThis.setTimeout, clearTimeoutFn = globalThis.clearTimeout, cacheUser = () => '', surface = null}) {
  const administratorNotices = createAdministratorNotices({ request, render: repositoryNoticeRenderer(surface || globalThis.document) });
  let source = null, epoch = 0, current = null;
  // How much of the open session's history this tab holds: its lowest loaded seq and the
  // chat's first seq (from the server). Set before the first draw, so the transcript knows at
  // once whether older messages wait on the server.
  let loaded = null;
  // A chat paused while unused keeps its drawn state here, so resumeIdle() only catches up.
  let paused = null;
  /** Records the loaded part from an answer's messages and first_seq (0 when it has none). */
  function holdLoaded(id, messages, firstSeq, historyRevision) {
    const seqs = (messages || []).map((item) => item.seq).filter(Number.isSafeInteger);
    const first = seqs.length ? Math.min(...seqs) : 0;
    loaded = {id, first, firstSeq: Number.isSafeInteger(firstSeq) ? firstSeq : first, historyRevision};
  }
  // Whether the open session has messages older than the loaded part.
  const olderWaiting = (id) => !!loaded && loaded.id === id && loaded.first > 0 && loaded.first > loaded.firstSeq;
  // Reflects connection state in the chat toggle when the shell control exists.
  function setConnecting(connecting) {
    if (surface?.dataset?.chatSecondary) return;
    const button = document.getElementById('chat-toggle-btn');
    if (!button) return;
    button.classList.toggle('connection-connecting', connecting);
    button.title = connecting ? 'Chat connecting…' : 'Toggle chat panel';
  }
  // Invalidates the active epoch, cancels its retry, and closes notices and stream state.
  function disconnect() {
    ++epoch;
    if (current && current.retry !== null) clearTimeoutFn(current.retry);
    if (current?.reopen) clearTimeoutFn(current.reopen);
    if (current?.reviewTimer) { clearTimeoutFn(current.reviewTimer); current.reviewTimer = null; }
    current = null; loaded = null; paused = null;
    administratorNotices.stop(); source?.close(); source = null; setConnecting(false);
  }
  // Tells the chat elements the newest activity seq, or that the stream reconnected, so activity
  // groups refresh on a push instead of a timer.
  function announceActivity(detail) {
    if (typeof CustomEvent === 'function') globalThis.document?.dispatchEvent?.(new CustomEvent('v3:activity-seq', {detail}));
  }
  // Rejects callbacks from any connection or session superseded by disconnect/open.
  function valid(state) { return current === state && state.epoch === epoch; }
  // A tab shown again starts its runs over with one full read (a safety net; the cursor
  // itself cannot miss a change).
  globalThis.document?.addEventListener?.('visibilitychange', () => {
    if (current && globalThis.document.visibilityState === 'visible') current.runCursor = null;
  });
  // The run part of a snapshot query: the previous answer's run cursor, so the server sends
  // only the runs written since (it does so only together with a message delta).
  function runsAfter(state) {
    return state?.runCursor ? '&runs_after=' + encodeURIComponent(state.runCursor) : '';
  }
  /**
   * Keeps the open session's newest runs whole: an answer with `runs_delta` carries only the
   * runs written since the cursor, and `run_window` the ids of the newest 100 in order. Returns
   * the answer with `runs` set to the whole list, or null when the window names a run this
   * tab never received (a gap: the caller reads every run once more).
   */
  function mergeRuns(state, data) {
    const sent = Array.isArray(data?.runs) ? data.runs : [];
    if (data?.runs_delta === true && Array.isArray(data.run_window) && state.runCursor) {
      const known = new Map(state.runList);
      for (const run of sent) known.set(run.id, run);
      const window = data.run_window.map((id) => known.get(id));
      if (window.some((run) => !run)) { state.runCursor = null; return null; }
      state.runList = new Map(window.map((run) => [run.id, run]));
    } else {
      state.runList = new Map(sent.map((run) => [run.id, run]));
    }
    // An answer without a cursor (an older server) starts the next read over with every run.
    state.runCursor = typeof data?.run_cursor === 'string' ? data.run_cursor : null;
    return { ...data, runs: [...state.runList.values()] };
  }
  // The run-notice cards (`notice:<run id>`) a reader holds. The server deletes such a card
  // with no message announcing it (its run resumed, or a stalled loop serves again), so each
  // read names the newest 50 held and the answer's removed_notices says which are gone.
  const isNotice = (id) => typeof id === 'string' && id.startsWith('notice:');
  function noticesQuery(ids) {
    const held = [...ids].filter(isNotice).slice(-50);
    return held.length ? '&notices=' + encodeURIComponent(held.join(',')) : '';
  }
  /** The ids an answer names as removed, minus any it also delivers (a card written again
   *  between the server's two reads). */
  function removedNotices(data) {
    const delivered = new Set((data?.messages || []).map((item) => item.id));
    return (Array.isArray(data?.removed_notices) ? data.removed_notices : []).filter((id) => isNotice(id) && !delivered.has(id));
  }
  /** Forgets removed cards, so a card written again under the same id (the run fails again) is delivered anew. */
  function forgetNotices(state, removed) {
    for (const id of removed) { state.notices.delete(id); state.seen.delete(id); }
  }
  /** Reads `path` (a session snapshot) with the run cursor and the held notice ids, and merges
   *  its runs; a gap reads the runs once more without the cursor. */
  async function readRuns(state, path) {
    const data = await request(path + runsAfter(state) + noticesQuery(state.notices));
    if (!valid(state)) return data;
    const removed = removedNotices(data);
    forgetNotices(state, removed);
    const merged = mergeRuns(state, data) || mergeRuns(state, await request(path));
    return { ...merged, removed_notices: removed };
  }
  // Validates and deduplicates one sequenced event before publishing it to the panel.
  // Invalid events or a rejected render throw so the caller can request snapshot recovery.
  function deliver(state, item, recovered = false) {
    if (!Number.isSafeInteger(item.seq) || item.seq <= 0 || typeof item.id !== 'string')
      throw Error('Invalid chat event');
    // A drawn message comes again only when its review moved on (it changes without a new seq).
    const review = item.admission ? item.admission.status + ':' + (item.admission.error || '') : '';
    if (state.seen.has(item.id) && (!recovered || (state.reviews.get(item.id) || '') === review)) return;
    // The browser can commit Last-Event-ID before rendering. Recover failures
    // through a snapshot rather than relying on stream replay alone.
    if (state.publish(item, {recovered}) === false) throw Error('Chat message was not rendered');
    state.seen.add(item.id);
    if (review) state.reviews.set(item.id, review); else state.reviews.delete(item.id);
    if (isNotice(item.id)) state.notices.add(item.id);
    state.last = Math.max(state.last, item.seq);
    watchReviews(state);
  }
  // The stream does not announce a review's verdict, so while a message waits for one the chat
  // reads again: every 2 s for the first minute, then every 15 s (the sender's limit can hold it).
  function watchReviews(state) {
    const waiting = [...state.reviews.values()].some((review) => /^(pending_review|reviewing):/.test(review));
    if (!waiting) { state.reviewReads = 0; return; }
    if (state.reviewTimer) return;
    state.reviewTimer = setTimeoutFn(() => {
      state.reviewTimer = null;
      if (!valid(state)) return;
      state.reviewReads += 1;
      void recover(state).then(() => { if (valid(state)) watchReviews(state); });
    }, state.reviewReads < 30 ? 2000 : 15000);
  }
  /** Fills message gaps from a session snapshot, coalescing concurrent recovery requests. */
  async function recover(state) {
    if (!valid(state)) return;
    if (state.inFlight) { state.again = true; return state.inFlight; }
    if (state.retry !== null) { clearTimeoutFn(state.retry); state.retry = null; }
    state.inFlight = (async () => {
      try {
        do {
          state.again = false;
          // Recovery only needs what is past state.last (plus recent in-place changes).
          const data = await readRuns(state, '/sessions/' + encodeURIComponent(state.id) +
            '?since=' + state.last + '&history_revision=' + state.historyRevision + '&tail=1');
          if (!valid(state)) return;
          const historyRevision=data.session?.history_revision||0;
          if(historyRevision!==state.historyRevision){
            if(historyRevision>state.historyRevision){state.historyChanged=true;state.metadataChanged(data.session);}
            return;
          }
          if(state.historyChanged)return;
          // Include gaps below a newer live event; ID deduplication keeps rows.
          for (const item of [...data.messages].sort((a,b) => a.seq-b.seq)) deliver(state, item, true);
          state.last = Math.max(state.last, data.last_seq || 0);
          const viewRevision=data.app_view?.revision||0;
          if(viewRevision<=state.appViewRevision)data.app_view=null;
          else state.appViewRevision=viewRevision;
          state.componentRevision=data.component_revision||0;
          if (data.live_update) state.liveUpdate = data.live_update;
          if (data.look_version && data.look_version !== state.lookVersion) {
            state.lookVersion = data.look_version;
            state.lookChanged?.({version: data.look_version, live_update: state.liveUpdate, snapshot: true});
          }
          state.snapshotChanged(data);
        } while (state.again && valid(state));
        state.failures = 0;
        if(issues)issues.resolve('chat_sync',state.id);else clearNoticeFrom('chat-sync');
      } catch(error) {
        if (!valid(state)) return;
        // Deleted, or no longer open to this reader: the browser keeps no copy of it either.
        if (error?.status === 404) void forgetConversation(cacheUser(), state.id);
        issues?.fail('chat_sync',error,state.id);
        if (++state.failures === 4 && !issues) note("Couldn't sync chat history", 'chat-sync');
        // Keeps retrying with backoff capped at 30 s, so the sync notice clears once the server answers again.
        state.retry = setTimeoutFn(() => {state.retry = null; void recover(state);}, Math.min(30000, 1000 * 2 ** (state.failures-1)));
      } finally { state.inFlight = null; }
    })();
    return state.inFlight;
  }
  // Tracks this session's run statuses and recovers the transcript after terminal changes.
  function updateRuns(items) {
    const state = current;
    if (!state) return;
    for (const run of items) {
      if (run.session_id !== state.id) continue;
      const previous = state.runs.get(run.id);
      state.runs.set(run.id, run.status);
      if (previous !== run.status && ['completed','failed','stopped'].includes(run.status)) void recover(state);
    }
  }
  /** Loads a snapshot, invokes render, then opens the session SSE stream and its callbacks. */
  async function open(id, render, publish, metadataChanged = () => {}, snapshotChanged = () => {}, step = () => {}, lookChanged = () => {}) {
    disconnect();
    const turn = epoch;
    // A cached copy makes this a delta request: only messages past its last_seq (and the
    // newest few, which can still change) come back, unless the history was rewritten.
    step('reading the saved copy');
    const user = cacheUser(), cached = await readConversation(user, id).catch(() => null);
    step('asking the server');
    // Without a saved copy only the newest part is read (tail=1), as if the reader's place
    // were at the end; older messages load as the reader scrolls up (older()).
    // The saved copy's notice cards are named too: one the server deleted since is left out of
    // the drawn and the saved messages, however old it is.
    const query = (cached ? '?since=' + cached.last_seq + '&history_revision=' + cached.history_revision + '&' : '?') + 'tail=1' +
      noticesQuery((cached?.messages || []).map((item) => item.id));
    let data;
    try { data = await request('/sessions/' + encodeURIComponent(id) + query); }
    catch (error) { if ([401, 403, 404].includes(error?.status)) void forgetConversation(user, id); throw error; }
    if (data.delta) data = {...data, messages: mergeDelta(cached?.messages || [], data)};
    const gone = new Set(removedNotices(data));
    if (gone.size) data = {...data, messages: data.messages.filter((item) => !gone.has(item.id))};
    holdLoaded(id, data.messages, data.first_seq, data.session?.history_revision || 0);
    // A saved copy holding only the newest part is marked partial; older pages extend it.
    void saveConversation(user, id, {history_revision: data.session?.history_revision || 0,
      last_seq: data.last_seq || 0, messages: data.messages, partial: olderWaiting(id)}).catch(() => {});
    if (turn !== epoch) { step('replaced by a newer open'); return; }
    step('drawing');
    render(data);
    const state = current = {id, epoch:turn, publish, metadataChanged, snapshotChanged, historyRevision:data.session?.history_revision||0,historyChanged:false,last:data.last_seq || 0,
      componentRevision:data.component_revision||0,appViewRevision:data.app_view?.revision||0,lookVersion:data.look_version||'',liveUpdate:data.live_update||null,lookChanged,seen:new Set(data.messages.map(item => item.id)),
      notices:new Set(data.messages.map(item => item.id).filter(isNotice)), runs:new Map((data.runs || []).map(run => [run.id,run.status])),
      runList:new Map(), runCursor:null, inFlight:null, again:false, retry:null, failures:0, reviewTimer:null, reviewReads:0,
      reviews:new Map(data.messages.filter(item => item.admission).map(item => [item.id, item.admission.status + ':' + (item.admission.error || '')]))};
    mergeRuns(state, data);
    watchReviews(state);
    administratorNotices.start(id);
    // Opening counts as a visit for the experimental keep-alive; reconnects do not.
    void request('/sessions/' + encodeURIComponent(id) + '/visit', 'POST', {}).catch(() => {});
    connect(state);
  }
  /** Closes the stream of an unused chat but keeps what it has drawn, for resumeIdle(). */
  function pauseIdle() {
    const state = current, hold = loaded;
    disconnect();
    if (state) paused = {state, hold};
  }
  /** Resumes a paused chat without redrawing it: the stream reopens after the last delivered
   *  message and recover() fetches only what changed while paused (a rewritten history still
   *  reopens through metadataChanged). False when nothing is paused; the caller then opens. */
  function resumeIdle() {
    if (!paused) return false;
    const {state, hold} = paused;
    paused = null;
    state.epoch = epoch; state.retry = null; state.failures = 0; state.runCursor = null;
    current = state; loaded = hold;
    administratorNotices.start(state.id);
    connect(state);
    void recover(state).then(() => { if (valid(state)) watchReviews(state); });
    return true;
  }
  /** Opens the live stream after `state.last` and wires its events to the state's callbacks. */
  function connect(state) {
    const {metadataChanged, lookChanged} = state;
    const streamUrl='/api/v3/sessions/' + encodeURIComponent(state.id) + '/events?after=' + state.last;
    source = createStream ? createStream(streamUrl) : new EventSourceClass(streamUrl);
    setConnecting(true);
    source.addEventListener('queue_updated', () => { if (valid(state)) void recover(state); });
    // A look change is ephemeral (never replayed): it names the version to repaint at, and the
    // snapshot is the catch-up path if the frame was missed.
    source.addEventListener('config_updated', event => {
      if (!valid(state)) return;
      try {
        const look = JSON.parse(event.data);
        if (!look?.look_version || look.look_version === state.lookVersion) return;
        lookChanged({version: look.look_version, scope: look.scope, live_update: state.liveUpdate});
      } catch { /* an unreadable frame is not a reason to drop the stream */ }
    });
    source.addEventListener('session_updated', event => { if (valid(state)) {try {const summary=JSON.parse(event.data).session,activitySeq=JSON.parse(event.data).activity_seq;if(Number.isSafeInteger(activitySeq))announceActivity({session_id:state.id,seq:activitySeq});if((summary?.history_revision||0)>state.historyRevision)state.historyChanged=true;metadataChanged(summary,JSON.parse(event.data).people,JSON.parse(event.data).withdrawn,JSON.parse(event.data).help);if((JSON.parse(event.data).app_view_revision||0)>state.appViewRevision||(JSON.parse(event.data).component_revision||0)>state.componentRevision)void recover(state);} catch {metadataChanged();}} });
    // Validates each SSE payload; rendering/parse failures trigger snapshot recovery.
    source.onmessage = event => {
      if (!valid(state)||state.historyChanged) return;
      try { deliver(state, JSON.parse(event.data)); }
      catch { void recover(state); }
    };
    // Marks transport loss and starts bounded snapshot recovery for the current epoch.
    // A refused reconnect (an error status, such as a 502 while the app restarts) closes an
    // EventSource for good; open a new stream after the last delivered message, backing off to 30 s.
    const stream = source;
    source.onerror = () => {
      if (!valid(state)) return;
      setConnecting(true); void recover(state);
      if (stream.readyState !== 2 || state.reopen) return;
      const delay = Math.min(30000, 1000 * 2 ** Math.min(5, state.reopens || 0));
      state.reopens = (state.reopens || 0) + 1;
      state.reopen = setTimeoutFn(() => { state.reopen = null; if (valid(state) && source === stream) connect(state); }, delay);
    };
    // Clears the connection indicator and, on a reconnect, checks for messages missed while
    // disconnected. The first open needs no check: the stream resumes after the snapshot's last_seq.
    let opened = false;
    source.onopen = () => { if (valid(state)) {setConnecting(false); state.reopens = 0; if (opened) {state.runCursor = null; void recover(state); announceActivity({session_id:state.id,reconnect:true});} opened = true;} };
  }
  /** The next older page of the open session (up to 50 messages below the loaded part), stored in
   *  the saved copy; [] when nothing older exists. A rewritten history (409) is left to recover(),
   *  which reopens the chat. */
  async function older(id) {
    const state = current;
    if (!state || state.id !== id || !olderWaiting(id)) return [];
    const hold = loaded;
    let page;
    try {
      page = await request('/sessions/' + encodeURIComponent(id) + '?before=' + hold.first + '&history_revision=' + hold.historyRevision);
    } catch (error) {
      if (error?.status === 409 && valid(state)) void recover(state);
      throw error;
    }
    if (!valid(state) || loaded !== hold) return [];
    const messages = (page.messages || []).filter((item) => Number.isSafeInteger(item.seq) && item.seq < hold.first);
    for (const item of messages) if (isNotice(item.id)) state.notices.add(item.id);
    holdLoaded(id, messages.length ? messages : [{seq: hold.first}], page.first_seq, hold.historyRevision);
    if (!messages.length) loaded.firstSeq = loaded.first;
    void extendConversation(cacheUser(), id, {history_revision: hold.historyRevision, messages, partial: olderWaiting(id)}).catch(() => {});
    return messages;
  }
  return {
    open, disconnect, pauseIdle, resumeIdle, updateRuns, older,
    ...decisions(request),
    /** Whether the open session has messages older than the loaded part, on the server. */
    hasOlder: (id) => olderWaiting(id),
    /** The open session's newest message seq, as the stream and snapshots delivered it. */
    lastSeq: (id) => (current && current.id === id ? current.last : 0),
    /** One message by seq, for Refresh message: a one-row older page, not the whole history. */
    message: async (id, seq) => {
      const revision = current && current.id === id ? current.historyRevision : null;
      if (revision === null || !Number.isSafeInteger(seq)) return null;
      const page = await request('/sessions/' + encodeURIComponent(id) + '?before=' + (seq + 1) + '&history_revision=' + revision + '&limit=1');
      return (page.messages || []).find((item) => item.seq === seq) || null;
    },
    /** Applies one revision-fenced queued-message delivery choice. */
    delivery:(id,mid,body)=>request('/sessions/'+encodeURIComponent(id)+'/messages/'+encodeURIComponent(mid)+'/delivery','PATCH',body),
    /** Resumes a held delivery queue with its expected revision and request ID. */
    resumeQueue:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/queue/resume','POST',body),
    /** A session's first user message, trimmed: a sub-agent's starting prompt (Spawns panel). */
    firstMessage:id=>request('/sessions/'+encodeURIComponent(id)+'/first-message'),
    /** Rewinds a session transcript to the requested public message boundary. */
    undo:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/undo','POST',body),
    /** Forks a session from the supplied message boundary. */
    fork:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/fork','POST',body),
    /** Reads the caller sharing state for a session. */
    sharing:id=>request('/sessions/'+encodeURIComponent(id)+'/sharing'),
    /** Creates a session invitation from the supplied request and expiry. */
    invite:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/invitations','POST',body),
    /** Revokes one invitation belonging to the session. */
    revokeInvite:(id,invite,body)=>request('/sessions/'+encodeURIComponent(id)+'/invitations/'+encodeURIComponent(invite),'DELETE',body),
    /** One open link's token, made again for copying. */
    inviteLink:(id,invite)=>request('/sessions/'+encodeURIComponent(id)+'/invitations/'+encodeURIComponent(invite)+'/link','POST',{}),
    /** Lets the people who joined make links too, or stops that. */
    peopleInvite:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/people-invite','PUT',body),
    /** Takes `user` out of the chat; one's own id leaves it. */
    removePerson:(id,user)=>request('/sessions/'+encodeURIComponent(id)+'/people/'+encodeURIComponent(user),'DELETE'),
    /** The people's own messages: the newest page, or the one `{after}` or `{before}` a seq. */
    peopleMessages:(id,place={})=>request('/sessions/'+encodeURIComponent(id)+'/people-messages?'+new URLSearchParams({...place,limit:50})),
    /** Writes one message to the people in the chat; the agent never reads it. */
    writePeople:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/people-messages','POST',body),
    /** Marks the people's messages up to `seq` as read. */
    readPeople:(id,seq)=>request('/sessions/'+encodeURIComponent(id)+'/people-messages/read','POST',{seq}),
    /** Asks the agent's staff for help; `open: true` is the chat owner's yes to letting them in. */
    help:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/help','POST',body),
    /** The chat owner's yes or no to a request the agent suggested. */
    answerHelp:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/help/answer','POST',body),
    /** Cancels or closes the open request `request_id`. */
    closeHelp:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/help','DELETE',body),
    /** Reads recorded usage totals for one session. */
    usage:id=>request("/sessions/"+encodeURIComponent(id)+"/usage"),
    /** Reads one run's log events after `after` (the activity group's source). */
    runLogs:(id,run,after=0)=>request("/sessions/"+encodeURIComponent(id)+"/runs/"+encodeURIComponent(run)+"/logs?after="+after),
    /** Reads administrator context-compaction settings. */
    contextConfig:()=>request("/admin/context-compaction"),
    /** Saves administrator context-compaction settings with PUT. */
    saveContextConfig:body=>request("/admin/context-compaction","PUT",body),
    /** Reads one session snapshot containing public messages and run state. */
    snapshot:async id=>{const state=current;const data=await request('/sessions/'+encodeURIComponent(id)+'?tail=1');
      return state&&state.id===id&&valid(state)?mergeRuns(state,data):data;},
    /** The run-progress read: for the open session, only what changed since its drawn transcript
     *  (messages past its last seq plus the newest 50, with runs, panels and the session row);
     *  otherwise, once its history was rewritten, or while it holds no message yet (an empty or
     *  not yet drawn chat), the full snapshot. Its messages are not drawn: the stream and
     *  recover() own the transcript. Its runs are always the whole newest list: a delta answer's
     *  changed runs are merged into the tab's copy (mergeRuns). `line` (the tab shows a queued run)
     *  asks for the reader's place in the agent's people-at-once line (`line_place`); `looking`
     *  (web/push/looking.js) says the person is looking at this chat now. */
    poll:(id,{line=false,looking=''}={})=>{const asked=(line?'&line=1':'')+(looking?'&looking='+encodeURIComponent(looking):'');const state=current;const held=state&&state.id===id&&!state.historyChanged&&Number.isSafeInteger(state.last)&&state.last>0&&Number.isSafeInteger(state.historyRevision)&&state.historyRevision>=0;
      if(held)return readRuns(state,'/sessions/'+encodeURIComponent(id)+'?since='+state.last+'&history_revision='+state.historyRevision+'&tail=1'+asked);
      return request('/sessions/'+encodeURIComponent(id)+'?tail=1'+asked).then(data=>state&&state.id===id&&valid(state)?mergeRuns(state,data):data);},
    /** Uploads a staged attachment to the selected session. */
    upload:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/attachments','POST',body),
    /** Requests a server-generated description for an uploaded attachment. */
    describeUpload:(id,aid)=>request('/sessions/'+encodeURIComponent(id)+'/attachments/'+encodeURIComponent(aid)+'/describe','POST',{}),
    /** Removes a staged attachment from a session. */
    removeUpload:(id,aid)=>request('/sessions/'+encodeURIComponent(id)+'/attachments/'+encodeURIComponent(aid),'DELETE'),
    /** Sends a dictation audio frame for the selected session. */
    voiceAudio:(id,body)=>request('/sessions/'+encodeURIComponent(id)+'/voice/audio','POST',body),
    /** Reads the runtime's voice capabilities for one session. */
    voiceCapabilities:id=>request('/sessions/'+encodeURIComponent(id)+'/voice/capabilities'),
    /** Reads session-specific mode/model and composer capability state. */
    controls: id => request('/sessions/' + encodeURIComponent(id) + '/controls'),
    /** Saves a session's execution-mode selection with PUT. */
    mode: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/mode', 'PUT', body),
    browser: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/browser', 'PUT', body),
    browserDevices: () => request('/browser/devices', 'GET'),
    /** Saves a session's model selection with PUT. */
    model: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/model', 'PUT', body),
    /** Lists sessions for the requested lifecycle status. */
    sessions: (status = 'active') => request('/sessions?status=' + encodeURIComponent(status)),
    /** Searches sessions in pages of 20, optionally continuing a prior cursor. */
    search: ({q, status = 'active', continuation}) => {
      const params = new URLSearchParams({q, status, limit: '20'});
      if (continuation) params.set('continuation', continuation);
      return request('/sessions/search?' + params);
    },
    /** Applies revision-fenced title or pin metadata changes. */
    patch: (id, body) => request('/sessions/' + encodeURIComponent(id), 'PATCH', body),
    /** Archives a session with the caller's metadata revision. */
    archive: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/archive', 'POST', body),
    /** Unarchives an archived session using its current revision. */
    unarchive: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/unarchive', 'POST', body),
    /** Permanently deletes an archived session through the same revision fence. */
    delete: (id, body) => request('/sessions/' + encodeURIComponent(id), 'DELETE', body),
    /** Acknowledges messages through a durable sequence cursor. */
    /** Creates a session from the supplied agent and request identity. */
    create: body => request('/sessions', 'POST', {...body, reuse_draft: true}),
    /** Submits one user message and its attachment IDs to a session. */
    send: (id, body) => request('/sessions/' + id + '/messages', 'POST', body),
    /** Lists background work that a conversation stop leaves running. */
    background: id => request('/sessions/' + encodeURIComponent(id) + '/background'),
    /** Total stop: also ends the conversation's background work. */
    stopSession: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/stop', 'POST', body),
    compact: (id, body) => request('/sessions/' + encodeURIComponent(id) + '/compact', 'POST', body),
    /** An agent operator's approve/deny of the compaction-trigger fix proposed on a failed run. */
    contextRemedy: (id, run, body) => request('/sessions/' + encodeURIComponent(id) + '/runs/' + encodeURIComponent(run) + '/context-remedy', 'POST', body),
    /** Resumes a paused or stopped run. */
    resume: (id, body) => request('/runs/' + id + '/resume', 'POST', body)
  };
}
