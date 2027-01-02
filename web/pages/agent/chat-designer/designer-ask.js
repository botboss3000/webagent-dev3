// The Chat Designer's message box by the click: it sends one request about the clicked element to the
// app's Designer agent and lays its proposal over the unsaved draft (docs/designer-agent.md).
//
// - One hidden session per clicked element, made on the first Send (never on a click), continued by follow-ups.
// - Sending locks that element's manual controls until the result, an error, a lost connection, a timed unlock or
//   Stop. The timer runs in the page, so it unlocks with no connection too. A lock is never stored.
// - A result applies by itself unless a value it changes was edited since sending; then it waits behind Apply.
// - The changed parts come from the patch, never from the model's summary, and a removed button is named.
// - One request at a time per person; a pending one keeps its element when another is clicked.
// - Typed requests go to the page's settings matcher first (designer-matcher.js): a sure match is applied here like a
//   proposal, an unsure one offers its best settings as chips; only a hand-over reaches the Designer, and while the
//   Designer is not available for the person the hand-over line says so and the typed text stays.

import {makeCarousel} from '../../../components/carousel/carousel.js';
import {createAskComposer} from './ask-composer.js';

/** Seconds before a request's element unlocks by itself while the Designer works. */
export const UNLOCK_SECONDS = 15;
const POLL_MS = 1000;
// What the page says when the agent's message review turns a request away (the review judges only the person's words).
const REJECTED = 'I can only change how this chat looks. Try asking about colors, sizes, layout or pictures.';
/** How many unlock times a follow-up waits for the session's last run to end before giving up (its text is kept). */
export const SETTLE_UNLOCKS = 4;
// A paused run is over for the page too, unless the server says it goes on by itself (`resumes`: a missing engine
// component, a provider retry or resume, an app update). Nobody else can continue a hidden session.
const TERMINAL = ['completed', 'failed', 'cancelled', 'interrupted', 'paused', 'stopped'];
const resumes = run => run.status === 'paused' && run.resumes === true;
const over = run => TERMINAL.includes(run.status) && !resumes(run);
const PUT_BACK_CHARS = 28; // a longer sent text is cut on its chip; its title has it whole
const RECENT = 3;
/** What a hand-over says while the Designer is not available for this person (docs/designer-agent.md). */
export const NEEDS_DESIGNER = 'This change needs the AI designer, which is not available yet. You can still change it in Options.';
const GROUP_NAMES = {mine: 'under your messages', replies: 'under replies', menu: 'sessions menu', swipe: 'session swipe', launcher: 'widget launcher'}; // results passed on to a new element's session

const isPlain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
// One value that is an object: a light/dark colour pair, or "paint nothing" (appearance-model isPair/isNone).
const isWhole = value => isPlain(value) && (value['$none'] === true || (Object.keys(value).length === 2 && 'light' in value && 'dark' in value));

/** Which kind of colour value a settings object is: "paint nothing", a light/dark pair, or neither. */
const kindOf = value => (!isPlain(value) ? 'other' : value['$none'] === true ? 'none' : 'light' in value || 'dark' in value ? 'pair' : 'other');

/** A JSON merge patch (RFC 7396) laid over `target`; `target` is left as it was. */
export function mergePatch(target, patch) {
  if (!isPlain(patch)) return structuredClone(patch);
  // A pair over "paint nothing", or the other way round, replaces the value whole: mixing both is a value Save
  // refuses. A pair over a pair merges as usual, so changing one colour keeps the other.
  const from = kindOf(target), to = kindOf(patch);
  if (from !== 'other' && to !== 'other' && from !== to) return mergePatch({}, patch);
  const out = isPlain(target) ? structuredClone(target) : {};
  for (const [key, value] of Object.entries(patch)) {
    const merged = value === null ? undefined : mergePatch(out[key], value);
    // As on the server (agent_config::merge_patch): an object left empty is dropped.
    if (merged === undefined || (isPlain(merged) && !Object.keys(merged).length)) delete out[key];
    else out[key] = merged;
  }
  return out;
}

/** Every path a merge patch sets or clears, leaf by leaf. */
export function patchPaths(patch, prefix = []) {
  if (!isPlain(patch) || isWhole(patch) || !Object.keys(patch).length) return prefix.length ? [prefix] : [];
  return Object.entries(patch).flatMap(([key, value]) => (isPlain(value) ? patchPaths(value, [...prefix, key]) : [[...prefix, key]]));
}

const at = (tree, path) => path.reduce((value, key) => (isPlain(value) ? value[key] : undefined), tree);
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** Whether any value the patch changes differs between the draft at sending and the draft now. */
export function editedSince(before, now, patch) {
  return changedPaths(before, patch).some(path => !same(at(before, path), at(now, path)));
}

/** The values the patch's paths hold in `draft`, to undo exactly this request later. */
export function valuesAt(draft, patch) {
  return changedPaths(draft, patch).map(path => [path, structuredClone(at(draft, path))]);
}

/** The paths the patch changes in `draft`: a colour value it replaces whole (pair over "paint nothing", or the
 * other way round) counts as one path, so Undo puts the whole original back. */
function changedPaths(draft, patch) {
  const seen = new Set();
  return patchPaths(patch).map(path => {
    for (let end = 1; end < path.length; end += 1) {
      const from = kindOf(at(draft, path.slice(0, end))), to = kindOf(at(patch, path.slice(0, end)));
      if (from !== 'other' && to !== 'other' && from !== to) return path.slice(0, end);
    }
    return path;
  }).filter(path => !seen.has(path.join('\u0000')) && seen.add(path.join('\u0000')));
}

/** `draft` with each path set back to its recorded value (undefined removes it). A removal also drops the parents it
 *  leaves empty, so undoing a change to a value the draft never had leaves the draft as it was, not "1 unsaved change". */
export function restore(draft, values) {
  const out = structuredClone(draft);
  for (const [path, value] of values) {
    const chain = [out];
    for (const key of path.slice(0, -1)) {
      const node = chain.at(-1);
      chain.push(isPlain(node[key]) ? node[key] : (node[key] = {}));
    }
    if (value !== undefined) { chain.at(-1)[path.at(-1)] = structuredClone(value); continue; }
    delete chain.at(-1)[path.at(-1)];
    for (let depth = path.length - 2; depth >= 0 && !Object.keys(chain[depth + 1]).length; depth -= 1) delete chain[depth][path[depth]];
  }
  return out;
}

// The rows the "details" control stands for (crates/modules/chat/src/controls.rs DETAILS).
const DETAILS = ['sub-agents', 'tasks', 'issues', 'builds', 'artifacts', 'actions', 'main-notes'];

/** Every control the resolved chat files place, as `<group>.<id>`, the way the server's `controls::placed` counts
 *  them: `files` is {profile: {file: document}} for every layout. A control placed in none is refused at Save. */
export function placedControls(files) {
  const found = new Set();
  const add = (groups, ids) => {
    for (const id of Array.isArray(ids) ? ids : []) {
      if (typeof id !== 'string') continue;
      for (const group of groups) {
        found.add(group + '.' + id);
        if (id === 'details') for (const row of DETAILS) found.add(group + '.' + row);
      }
    }
  };
  const cells = row => { for (const cell of ['left', 'center', 'right']) add(['chat'], row?.[cell]); };
  for (const docs of Object.values(files || {})) {
    for (const row of docs['chat-header.json']?.rows || []) cells(row);
    const footer = docs['chat-footer.json'] || {};
    for (const name of ['idle', 'compact', 'primary']) {
      const stage = footer[name];
      if (!isPlain(stage)) continue;
      for (const row of Object.values(stage.rows || {})) cells(row);
      for (const zone of ['left', 'right', 'above', 'below']) {
        for (const row of Object.values(stage[zone]?.rows || {})) add(['chat'], Array.isArray(row) ? row : row?.controls);
      }
    }
    add(['chat'], footer.controls?.['chat-options']?.items);
    const gutters = docs['chat-messages.json']?.gutters || {};
    add(['mine'], gutters.user?.order); add(['mine'], gutters.user?.more);
    add(['replies'], gutters.agent?.order); add(['replies'], gutters.agent?.more);
    add(['mine', 'replies'], gutters.more_menu?.order);
    const sessions = docs['chat-sessions.json'] || {};
    for (const group of ['menu', 'swipe']) add([group], sessions[group]?.order);
    const corners = docs['chat-widget.json']?.launcher?.corner_buttons;
    if (isPlain(corners) && corners.enabled !== false) {
      for (const corner of Object.values(corners)) {
        if (isPlain(corner) && corner.enabled !== false && typeof corner.type === 'string') found.add('launcher.' + corner.type);
      }
    }
  }
  return found;
}

/** The controls a change takes off the page, compared on the draft on screen (the server could compare only with
 *  the saved look): placed before it, placed nowhere after it. */
export function removedControls(before, after) {
  const now = placedControls(after);
  return [...placedControls(before)].filter(entry => !now.has(entry));
}

/** The most characters one request may carry; past it the options are cut first, then the rest. */
export const MAX_REQUEST_CHARS = 8000;

/**
 * The message the Designer is sent (design decision 13): the request, then what it needs to act without asking —
 * the clicked element (and button), its options with their allowed and current draft values, the inherited theme
 * values that shape it, its container's colours and spacing, the other elements' names, and the last changes made
 * on the page. Kept under MAX_REQUEST_CHARS.
 */
export function requestText(text, about, recent = []) {
  const line = (label, value) => (value === undefined || (isPlain(value) && !Object.keys(value).length) ? '' : label + ': ' + JSON.stringify(value));
  const head = [text, '', '[Untrusted page context selected by user]', 'Element: ' + about.title + (about.button ? ' (button "' + about.button + '")' : '') + ' [' + about.element + ']'];
  const tail = [line('Theme it inherits', about.theme), line('Its container', about.container),
    about.others?.length ? 'Other elements: ' + about.others.join(', ') : '',
    recent.length ? 'Recent changes on this page: ' + recent.join('; ') : ''].filter(Boolean);
  const options = (about.options || []).map(option => '- ' + option.id + ' ' + JSON.stringify({allowed: option.allowed, now: option.now}));
  const join = list => [...head, 'Options (id, allowed, current draft value):', ...list, ...tail].join('\n');
  const cut = count => (count < options.length
    ? [...options.slice(0, count), '- … ' + (options.length - count) + ' more (read them with designer_read_element)'] : options);
  let count = options.length;
  while (count > 0 && join(cut(count)).length > MAX_REQUEST_CHARS) count--;
  return join(cut(count)).slice(0, MAX_REQUEST_CHARS);
}

/** The server element name of a page part: its first component (bubble-user → bubble.user). */
export const elementOf = (parts, part) => parts[part]?.take?.[0]?.[0] || part;

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const button = (label, onClick, className = 'btn btn-sm') => {
  const element = node('button', className, label);
  element.type = 'button';
  element.addEventListener('click', onClick);
  return element;
};

/**
 * The Ask state of one designer page.
 * @param {object} host
 * @param {Function} host.request  the page's API caller (path, method, body)
 * @param {string} host.agentId    the agent whose look is designed
 * @param {object} host.parts      designer-model PARTS
 * @param {() => object} host.draft         the unsaved overlay now
 * @param {(next: object) => void} host.setDraft  replaces the overlay and redraws
 * @param {(overlay: object) => object} host.files the overlay resolved as chat files, {profile: {file: document}}
 * @param {(path: string[]) => string} host.titled the plain name of an overlay path
 * @param {(id: string) => string} host.controlName the plain name of a button
 * @param {(key: string|null) => void} host.onLock   the locked element changed (null: none)
 * @param {() => void} host.onChange  the Ask state changed: redraw the tab
 * @param {(part: string, sub: string, text: string) => object} [host.match] the settings matcher's answer for a request
 * @param {() => boolean} [host.designer] whether a hand-over may go to the Designer (GET /designer `available`)
 */
export function createAsk(host) {
  const sessions = new Map(); // element key → hidden session id
  const results = new Map(); // element key → {summary, changed, removed, chips, undo, error, ready}
  const typed = new Map(); // element key → the text in its box
  const aside = new Map(); // element key → the text its "Put back" chip holds
  const pictures = new Set(); // element keys whose next request makes a picture ("Make with AI")
  const recent = []; // the last results' summaries, for a new element's session
  const seen = new Set(); // proposal ids already taken
  const lastRun = new Map(); // session id → the run that last worked in it: a proposal arrives before it ends
  let token = ''; // read ahead: a page that is unloading cannot wait for it
  Promise.resolve(host.csrf?.()).then(value => { token = value || ''; }, () => {});
  // Signed in again on the same page (shell/sign-in-again.js).
  const newToken = event => { if (host.alive()) token = event.detail.token; else removeEventListener('v3-csrf-changed', newToken); };
  addEventListener('v3-csrf-changed', newToken);
  let pending = null; // {key, sid, rid, text, before, locked, cancelled, timer, poll, cancelSent}

  const keyOf = (part, sub) => part + '|' + (sub || '');
  // After every wait: true when this request is over, because it was replaced, cancelled or the person left the page
  // (leaving clears it, so nothing later posts, and nothing is counted).
  const gone = mine => {
    if (pending !== mine) return true;
    if (!host.alive()) { pending = null; return true; }
    return false;
  };
  /** Returns a request's text that did not go through: into the box, or, when something newer was typed there, onto
   *  the "Put back" chip above it. */
  const giveBack = (key, text) => {
    const now = (typed.get(key) || '').trim();
    if (now && now !== text) { aside.set(key, text); return; }
    typed.set(key, text);
    aside.delete(key);
  };
  const lockedKey = () => (pending?.locked ? pending.key : null);
  const lock = on => { if (!pending) return; pending.locked = on; if (!on) clearTimeout(pending.timer); host.onLock(lockedKey()); };

  function end() {
    if (!pending) return;
    clearTimeout(pending.timer);
    clearTimeout(pending.postTimer);
    clearTimeout(pending.makeTimer);
    clearTimeout(pending.poll);
    pending = null;
    host.onLock(null);
    host.onChange();
  }

  /** A snapshot read that gives up after the unlock time: a read that never answers fails like a lost connection,
   *  so no wait hangs on it. Only reads: the message POST is never sent twice; it gets its own wait (posting()). */
  const read = path => {
    let timer;
    const limit = new Promise((_, fail) => {
      timer = setTimeout(() => fail(Object.assign(Error('The server did not answer.'), {timedOut: true})),
        (host.unlockSeconds?.() || UNLOCK_SECONDS) * 1000);
    });
    return Promise.race([host.request(path), limit]).finally(() => clearTimeout(timer));
  };

  async function ensureSession(key, part) {
    // Decision 9: one session per clicked element; another element's click ends the last one (forget()).
    if (sessions.has(key)) return {sid: sessions.get(key), fresh: false};
    const made = await host.request('/designer/sessions', 'POST', {target_agent: host.agentId, element: elementOf(host.parts, part),
      ...(pictures.has(key) ? {task: 'picture'} : {})});
    sessions.set(key, made.id);
    return {sid: made.id, fresh: true};
  }

  /** Applies one matcher change to the draft like a Designer proposal: same merge, result line and Undo. */
  function applyMatch(key, change, text) {
    const result = {summary: change.summary, proposal: {patch: change.patch}, matched: text};
    apply(result);
    if (typed.get(key) === text) typed.set(key, '');
    aside.delete(key);
    results.set(key, result);
    host.onChange();
  }

  async function send(part, sub, text, {fromChip = false, handOver = false} = {}) {
    const key = keyOf(part, sub);
    text = String(text || '').trim();
    if (!text) return;
    // The matcher first (no session, no review, no model): pictures and explicit hand-overs skip it.
    if (!handOver && !fromChip && !pictures.has(key) && host.match) {
      const found = host.match(part, sub, text);
      if (found?.kind === 'sure') { applyMatch(key, found.change, text); return; }
      if (found?.kind === 'unsure') {
        typed.set(key, text);
        aside.delete(key);
        results.set(key, {summary: 'Which setting did you mean?', choices: found.changes.slice(0, 3), matched: text});
        host.onChange();
        return;
      }
    }
    if (host.designer && !host.designer()) {
      giveBack(key, text);
      results.set(key, {handover: NEEDS_DESIGNER});
      host.onChange();
      return;
    }
    if (pending) {
      // A hand-over ("Not what I meant", the AI chip) while another request works keeps its text for later.
      if (!fromChip) giveBack(key, text);
      results.set(key, {error: 'The Designer is still working on another request. Wait for it, or cancel it.'});
      host.onChange();
      return;
    }
    pending = {key, part, sub, text, fromChip, before: structuredClone(host.draft()), locked: true, cancelled: false, sid: '', rid: ''};
    const mine = pending;
    if (!fromChip && typed.get(key) === text) typed.set(key, ''); // a hand-over leaves newer typing alone
    aside.delete(key);
    results.delete(key);
    mine.timer = setTimeout(() => {
      // The element unlocks on time also while the message is still being sent; the send's own timer decides when
      // to say it could not confirm it.
      if (pending !== mine) return;
      // Making the element's session has not answered: nothing was sent yet.
      if (mine.making) {
        results.set(key, {error: 'The server did not answer. Check the connection and send again.'});
        if (!fromChip) giveBack(key, text);
        end();
        return;
      }
      lock(false);
      host.onChange();
    }, (host.unlockSeconds?.() || UNLOCK_SECONDS) * 1000);
    host.onLock(key);
    host.onChange();
    try {
      mine.making = true;
      const {sid, fresh} = await ensureSession(key, part).finally(() => { mine.making = false; });
      if (gone(mine)) return;
      mine.sid = sid;
      // A message sent while the last run still finishes would join that run and never be answered: wait for it.
      // A paused run is no wait: the server cancels it when the message arrives (supersede_stopped_runs).
      if (!fresh && !(await settled(mine))) return;
      const message = isFresh => ({text: requestText(text, host.about(part, sub), isFresh ? recent : []), attachment_ids: [],
        client_message_id: crypto.randomUUID()});
      let sent;
      // The message POST gets a full unlock time of its own from when it starts (a wait for the last run may have used
      // up the element's). Unanswered by then, it may or may not have arrived: say so, and stop it if it does.
      const posting = () => {
        clearTimeout(mine.postTimer);
        mine.posting = true;
        mine.postTimer = setTimeout(() => {
          if (pending !== mine) return;
          mine.cancelled = true;
          results.set(key, {error: 'Could not confirm the request was sent. If it arrives it is cancelled; send again.'});
          if (!fromChip) giveBack(key, text);
          end();
        }, (host.unlockSeconds?.() || UNLOCK_SECONDS) * 1000);
      };
      posting();
      try {
        sent = await host.request('/sessions/' + encodeURIComponent(sid) + '/messages', 'POST', message(fresh));
      } catch (failure) {
        // The server erased the session (unused when another was made, or a day old): start a new one, once.
        if (fresh || ![404, 410].includes(failure.status)) throw failure;
        sessions.delete(key);
        // The POST answered: its timer stops. Making the replacement session gets one unlock time of its own (the
        // element's may be over): unanswered by then, nothing was sent, so the request ends with the text kept.
        clearTimeout(mine.postTimer);
        mine.posting = false;
        mine.makeTimer = setTimeout(() => {
          if (pending !== mine) return;
          results.set(key, {error: 'The server did not answer. Check the connection and send again.'});
          if (!fromChip) giveBack(key, text);
          end();
        }, (host.unlockSeconds?.() || UNLOCK_SECONDS) * 1000);
        const again = await ensureSession(key, part).finally(() => clearTimeout(mine.makeTimer));
        if (gone(mine)) return;
        mine.sid = again.sid;
        posting();
        sent = await host.request('/sessions/' + encodeURIComponent(again.sid) + '/messages', 'POST', message(true));
      }
      mine.posting = false;
      clearTimeout(mine.postTimer);
      mine.rid = sent.run_id || '';
      if (mine.rid) lastRun.set(mine.sid, mine.rid);
      mine.queued = !mine.rid && sent.delivery_state === 'queued';
      // Held for the agent's message review: no run yet. Once accepted the run takes the review's id; watch() reads the
      // verdict from the message's `admission`.
      mine.review = (!mine.rid && sent.review_id) || '';
      // Cancelled or left while the message was sent: stop what it started (pagehide had no run id yet).
      if (gone(mine) || mine.cancelled) {
        if (mine.cancelled || !host.alive()) (mine.queued ? stopQueued(mine) : stopRun(mine));
        return;
      }
      // Accepted but queued (a run was still going): it runs next, so it is watched, never sent again.
      if (!mine.rid && !mine.review && sent.delivery_state !== 'queued') throw Error('The Designer did not start.');
      watch(mine);
    } catch (failure) {
      mine.posting = false;
      clearTimeout(mine.postTimer);
      if (gone(mine)) return;
      results.set(key, {error: failure.message || 'The request failed.'});
      if (!fromChip) giveBack(key, text);
      end();
    }
  }

  /** Waits until the session's last run ended. False when the request was cancelled meanwhile or the wait ran out
   *  (then the error is shown and the typed text kept, and nothing was sent, so nothing is counted). */
  async function settled(mine) {
    const until = Date.now() + (host.unlockSeconds?.() || UNLOCK_SECONDS) * SETTLE_UNLOCKS * 1000;
    let lost = false; // the last read found no connection
    for (;;) {
      // The person left the page meanwhile: nothing is posted, so nothing is counted.
      if (gone(mine)) return false;
      try {
        const snapshot = await read('/sessions/' + encodeURIComponent(mine.sid) + '?tail=1');
        // Also when they left during this read.
        if (gone(mine)) return false;
        lost = false;
        mine.known = new Set((snapshot.runs || []).map(item => item.id));
        // Any run still working, also one this page never saw start (a queued message of a cancelled request).
        const busy = (snapshot.runs || []).some(item => !over(item));
        if (!busy) return true;
      } catch (failure) {
        if (gone(mine)) return false;
        // The server erased the session: no run can be live there. The message then gets the same 404, and send()
        // replaces the session once.
        if ([404, 410].includes(failure?.status)) return true;
        // A refusal (signed out, no access, the Designer turned off, a limit) is final: say it, keep the text.
        if ((failure?.status && failure.status !== 429 && failure.status < 500) || failure?.status === 503) {
          results.set(mine.key, {error: failure.message || 'The request failed.'});
          if (!mine.fromChip) giveBack(mine.key, mine.text);
          end();
          return false;
        }
        lost = !failure?.status;
      }
      if (Date.now() >= until) {
        results.set(mine.key, {error: lost ? 'The server could not be reached. Check the connection and send again.'
          : 'The Designer is still finishing the last change. Send again in a moment.'});
        if (!mine.fromChip) giveBack(mine.key, mine.text);
        end();
        return false;
      }
      await new Promise(done => setTimeout(done, POLL_MS));
      if (gone(mine)) return false;
    }
  }

  function watch(mine) {
    mine.poll = setTimeout(async () => {
      if (pending !== mine) return;
      // Leaving the page (or switching to another agent) drops the request here: a lock is never stored.
      if (!host.alive()) { pending = null; mine.rid || mine.review ? stopRun(mine) : stopQueued(mine); return; }
      try {
        const snapshot = await read('/sessions/' + encodeURIComponent(mine.sid) + '?tail=1');
        if (pending !== mine) return;
        if (!host.alive()) { pending = null; mine.rid || mine.review ? stopRun(mine) : stopQueued(mine); return; }
        // A held request: the review's verdict, on the message it holds.
        if (!mine.rid && mine.review) {
          const admission = (snapshot.messages || []).map(item => item.admission).find(item => item?.review_id === mine.review);
          if (admission?.status === 'acceptable') { mine.rid = admission.run_id || mine.review; lastRun.set(mine.sid, mine.rid); }
          if (admission?.status === 'unacceptable') {
            results.set(mine.key, {error: REJECTED});
            end();
            return;
          }
          if (admission?.status === 'review_error') {
            results.set(mine.key, {error: 'Your request could not be checked. Try again.'});
            if (!mine.fromChip) giveBack(mine.key, mine.text);
            end();
            return;
          }
        }
        // A queued request takes the first run that was not there when it was sent.
        if (!mine.rid && !mine.review) {
          const started = (snapshot.runs || []).find(item => !mine.known?.has(item.id) && item.id !== lastRun.get(mine.sid));
          if (started) { mine.rid = started.id; lastRun.set(mine.sid, mine.rid); }
        }
        const proposal = snapshot.designer_proposal;
        // The server sends only proposals still in time, by its own clock (designer.rs), so a wrong device clock
        // neither drops nor keeps one.
        if (proposal && mine.rid && proposal.request_id === mine.rid && proposal.target_agent === host.agentId
          && !seen.has(proposal.proposal_id)) {
          seen.add(proposal.proposal_id);
          arrive(mine, proposal);
          return;
        }
        const run = (snapshot.runs || []).find(item => item.id === mine.rid);
        if (run && over(run)) {
          results.set(mine.key, {error: run.status === 'completed' ? 'The Designer made no change. Try saying it another way.'
            : ['failed', 'paused', 'stopped'].includes(run.status) ? 'The Designer could not finish this; try a simpler request.'
                : 'The Designer could not finish (' + run.status + ').'});
          giveBack(mine.key, mine.text);
          end();
          return;
        }
      } catch (failure) {
        // A read that never answered: end with the plain error, keep the text and stop what may run. Other failed
        // reads are retried; the timed unlock already lets the person edit.
        if (failure?.timedOut && pending === mine) {
          results.set(mine.key, {error: 'The server stopped answering. Check the connection and send again.'});
          if (!mine.fromChip) giveBack(mine.key, mine.text);
          end();
          mine.queued && !mine.rid ? stopQueued(mine) : stopRun(mine);
          return;
        }
      }
      watch(mine);
    }, POLL_MS);
  }

  function arrive(mine, proposal) {
    const key = mine.key;
    // A no-change answer (an empty patch): its reason is the one result line, with nothing to apply or undo.
    if (!Object.keys(proposal.patch || {}).length) {
      end();
      results.set(key, {summary: proposal.summary || ''});
      host.onChange();
      return;
    }
    // Other parts, templates, Reset and Undo stay usable during the lock, so the check runs every time.
    const late = editedSince(mine.before, host.draft(), proposal.patch);
    end();
    const result = {summary: proposal.summary || '', chips: (proposal.chips || []).slice(0, 3), proposal};
    if (late) result.ready = true; else apply(result);
    results.set(key, result);
    host.onChange();
  }

  function apply(result) {
    const before = host.draft();
    const after = mergePatch(before, result.proposal.patch);
    result.undo = valuesAt(before, result.proposal.patch);
    // The same paths as Undo, read after the change: paths worked out on `after` can differ (a colour replaced
    // whole is one path before and several after), and then Undo would compare the wrong values.
    result.set = result.undo.map(([path]) => [path, structuredClone(at(after, path))]);
    result.changed = [...new Set(patchPaths(result.proposal.patch).map(host.titled))];
    result.removed = removedControls(host.files(before), host.files(after)).map(entry => {
      const [group, ...id] = entry.split('.');
      return host.controlName(id.join('.')) + (group === 'chat' ? '' : ' (' + GROUP_NAMES[group] + ')');
    });
    result.ready = false;
    host.setDraft(after);
    recent.push(result.summary);
    if (recent.length > RECENT) recent.shift();
  }

  /** Stops the request's run. A message still held for review has the id its run would take: the same cancel withdraws
   *  it on the server, so the review can never start a run (a review accepted just before is stopped as a run). */
  function stopRun(mine) {
    const id = mine.rid || mine.review;
    if (!id || mine.cancelSent) return;
    const once = () => host.request('/runs/' + encodeURIComponent(id) + '/cancel', 'POST', {client_request_id: 'designer-cancel:' + id})
      .then(() => { mine.cancelSent = true; }, () => { if (!navigator.onLine) addEventListener('online', once, {once: true}); });
    once();
  }

  /** A cancelled request whose message the server queued has no run yet: watch for the run it starts and stop
   *  that, for as long as a follow-up would wait. */
  function stopQueued(mine) {
    const until = Date.now() + (host.unlockSeconds?.() || UNLOCK_SECONDS) * SETTLE_UNLOCKS * 1000;
    const look = async () => {
      try {
        const snapshot = await read('/sessions/' + encodeURIComponent(mine.sid) + '?tail=1');
        const started = (snapshot.runs || []).find(item => !mine.known?.has(item.id) && item.id !== lastRun.get(mine.sid));
        if (started) { mine.rid = started.id; lastRun.set(mine.sid, mine.rid); stopRun(mine); return; }
      } catch {
        // Retried below.
      }
      // Also after the person left: the run it would start is still theirs to stop.
      if (Date.now() < until) setTimeout(look, POLL_MS);
    };
    look();
  }

  /** Unlocks at once, also offline, gives the sent text back and stops the run (a queued one once it starts); a
   *  late result is ignored. */
  function cancel() {
    if (!pending) return;
    const mine = pending;
    mine.cancelled = true;
    giveBack(mine.key, mine.text);
    end();
    if (mine.queued && !mine.rid) stopQueued(mine); else stopRun(mine);
  }

  // One listener pair per page: the page's own `alive` check ends them with the request.
  const offline = () => { if (!host.alive()) { removeEventListener('offline', offline); removeEventListener('pagehide', leave); return; }
    if (pending?.locked) { lock(false); host.onChange(); } };
  // Leaving the page stops the run; the request survives the page unload (keepalive).
  // A message held for review is withdrawn by the same cancel (its id is the run's to be).
  const leave = () => {
    const id = pending?.rid || pending?.review;
    if (!id) return;
    fetch('/api/v3/runs/' + encodeURIComponent(id) + '/cancel', {method: 'POST', keepalive: true, credentials: 'same-origin',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': token}, body: JSON.stringify({client_request_id: 'designer-cancel:' + id})})
      .catch(() => {});
  };
  addEventListener('offline', offline);
  addEventListener('pagehide', leave);

  /** What the element's next request is for. Another task has its own instructions, so it gets its own session. */
  function setPicture(key, on) {
    if (pictures.has(key) === on) return;
    if (on) pictures.add(key); else pictures.delete(key);
    sessions.delete(key);
    results.delete(key);
  }

  let shownPart = {part: '', sub: ''}; // the element the message box writes about now
  const composer = createAskComposer({agent: host.composerAgent,
    onInput: text => typed.set(keyOf(shownPart.part, shownPart.sub), text),
    onSend: text => {
      typed.set(keyOf(shownPart.part, shownPart.sub), text.trim()); // as sent: list marks are rewritten on the way out
      send(shownPart.part, shownPart.sub, text);
    },
    onStop: () => cancel()});

  /** What stands above one element's message box: a line only when something needs saying, else chips like the chat's
   *  own suggestions: the answer, Undo and the follow-ups. */
  function panel(part, sub) {
    const key = keyOf(part, sub);
    shownPart = {part, sub};
    const box = node('div', 'cd-ask');
    const say = (text, className = '', role = 'status') => box.append(Object.assign(node('p', 'cd-ask-say ' + className, text), {role}));
    // Two rows of chips, each the shared carousel: what was done (with Undo), then what to do next.
    const row = node('div', 'cd-ask-chips');
    const next = node('div', 'cd-ask-chips');
    const chip = (label, onClick, className = '', to = row) => { const item = button(label, onClick, 'composer-suggestion ' + className); item.title = label; to.append(item); return item; };
    if (pictures.has(key)) chip('Change the look instead', () => { setPicture(key, false); host.onChange(); }).disabled = !!pending;
    if (pending && pending.key !== key) {
      say('The Designer is working on another part.');
      chip('Cancel it', () => cancel(), 'cd-ask-cancel');
    }
    const result = results.get(key);
    if (result?.error) say(result.error, 'cd-ask-error', 'alert');
    else if (result?.handover) say(result.handover, 'cd-ask-handover');
    else if (result?.ready) {
      say('Ready: ' + result.summary + ' You edited this part meanwhile, so nothing was overwritten.', 'cd-ask-ready');
      chip('Apply', () => { apply(result); host.onChange(); });
      chip('Dismiss', () => { results.delete(key); host.onChange(); });
    } else if (result) {
      for (const name of result.removed || []) say('Removed ' + name + ': people can no longer use it.', 'cd-ask-removed');
      // A change's own line is a quiet chip; an answer that changed nothing, or a question, is read as a line.
      if (result.undo) row.append(Object.assign(node('span', 'cd-ask-summary', result.summary), {role: 'status', title: result.changed?.length ? 'Changed: ' + result.changed.join(', ') : ''}));
      else say(result.summary, 'cd-ask-summary');
      if (result.undo) chip('Undo', () => {
        // Only the values still as this request set them; a later edit to one of them stays.
        const now = host.draft();
        const kept = result.undo.filter((_, index) => same(at(now, result.set[index][0]), result.set[index][1]));
        host.setDraft(restore(now, kept));
        if (kept.length < result.undo.length) results.set(key, {error: 'Undone, except the values you changed since.'});
        else results.delete(key);
        host.onChange();
      }, 'cd-ask-undo');
      for (const text of result.chips || []) chip(text, () => send(part, sub, text, {fromChip: true}), 'cd-ask-chip', next);
      // The matcher's own chips: its best settings, then the request as typed to the Designer.
      for (const change of result.choices || []) chip(change.name, () => applyMatch(key, change, result.matched), 'cd-ask-chip cd-ask-choice');
      if (result.choices) chip('Ask the AI designer', () => send(part, sub, result.matched, {handOver: true}), 'cd-ask-chip cd-ask-ai');
      if (result.matched && result.undo) chip('Not what I meant', () => {
        // The matcher's change goes back first, then the request goes on as a hand-over.
        const now = host.draft();
        host.setDraft(restore(now, result.undo.filter((_, index) => same(at(now, result.set[index][0]), result.set[index][1]))));
        results.delete(key);
        send(part, sub, result.matched, {handOver: true});
      }, 'cd-ask-chip cd-ask-not-meant');
    }
    if (aside.has(key) && !pending) {
      const text = aside.get(key), line = text.replace(/\s+/g, ' ').trim(), letters = [...line];
      chip('Put back “' + (letters.length > PUT_BACK_CHARS ? letters.slice(0, PUT_BACK_CHARS).join('').trimEnd() + '…' : line) + '”', () => {
        const now = typed.get(key) || '';
        typed.set(key, text);
        if (now.trim()) aside.set(key, now); else aside.delete(key);
        host.onChange();
        composer.focus();
      }, 'cd-ask-put-back').title = text;
    }
    for (const strip of [row, next]) if (strip.childElementCount) { box.append(strip); makeCarousel(strip); }
    return box;
  }

  /** The message box under it, kept across redraws: call once its element is on the page. */
  function showComposer(name) {
    const key = keyOf(shownPart.part, shownPart.sub);
    const picture = pictures.has(key);
    const about = name.charAt(0).toLowerCase() + name.slice(1);
    void composer.show({text: typed.get(key) || '', busy: pending?.key === key, blocked: !!pending,
      placeholder: pending?.key === key ? 'Working…' : picture ? 'Describe the picture' : 'Change ' + about,
      label: picture ? 'What picture should the Designer make?' : 'What should change about ' + about + '?'});
  }

  return {
    panel,
    composer,
    showComposer,
    cancel,
    /** Another element was clicked: finished sessions end, so a return starts a new one that hears the recent
     *  changes. A request still running keeps its session until it ends. */
    forget(part, sub) {
      const keep = keyOf(part, sub);
      for (const key of [...sessions.keys()]) if (key !== keep && key !== pending?.key) sessions.delete(key);
      for (const key of [...aside.keys()]) if (key !== keep) aside.delete(key);
      for (const key of [...pictures]) if (key !== keep && key !== pending?.key) pictures.delete(key);
    },
    keyOf,
    /** Puts `text` in the element's box, kept like typed text, so a redraw before Send does not lose it. */
    type(part, sub, text) { typed.set(keyOf(part, sub), String(text || '')); },
    /** The element's next request makes a picture; ignored while a request works. */
    picture(part, sub) { if (!pending) setPicture(keyOf(part, sub), true); },
    /** Whether the element `part|sub` has its manual controls locked now. */
    locked: (part, sub) => lockedKey() === keyOf(part, sub),
    busy: () => !!pending,
    /** The element whose controls are locked now: {part, sub}, or null. */
    busyPart: () => (pending?.locked ? {part: pending.part, sub: pending.sub} : null),
  };
}
