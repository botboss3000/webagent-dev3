// What a closed website chat goes on noticing (docs/widget-triggers.md, "The closed launcher"): while
// the agent is at work, a person is asked for or others are in the chat, the server is asked now and
// then, also on the website's next page, and what is new shows by the launcher. A closed chat with
// none of that asks nothing. The website learns only the lines below: no name, no message text.

const EVERY_MS = 10_000;
// After ten quiet minutes; anything new brings the short wait back.
const LATER_MS = 30_000;
const QUIET_TRIES = 60;
// A run whose flag comes late or never (stopped by hand), and a server that does not answer.
const FLAG_TRIES = 6;
const FAILED_TRIES = 5;

const LINES = {
  staffWrote: 'Someone from the team replied',
  staffJoined: 'Someone from the team joined',
  personWrote: 'New message from someone in the chat',
  helpEnded: 'The request for a person has ended',
  answered: 'The agent answered in the chat',
};
// The chat's flag while a run is going, and after one that answered; any other shows as the ring alone.
const GOING = ['running', 'queued'];
const ANSWERED = ['complete', 'needs_input', 'waiting', 'unverified', 'incomplete', 'unflagged'];

/** What the open chat knew (`sharing`: its GET /sharing answer), to compare with later; null when it knew nothing. */
export function knownFrom(sharing) {
  if (!sharing?.people) return null;
  const others = (sharing.participants || []).filter((person) => !person.you);
  const help = ['pending', 'taken'].includes(sharing.help?.status) ? sharing.help.id : '';
  return { open: Boolean(help) || others.length > 0,
    seen: { staff: others.filter((person) => person.role === 'staff').length, help, wrote: sharing.people.last_seq || 0 } };
}

/**
 * Compares a `view=news` answer with what was `seen`. `live`: the agent was at work when the window
 * closed. Returns what to show (`{flag, note}` or null) and what is seen now. What `seen` lacks is
 * only remembered, but for the end of a run that was `live`.
 */
export function whatsNew(seen, data, live) {
  const session = data?.session || {};
  const news = data?.news || {};
  const now = { flag: `${session.flag_set_at || 0} ${session.flag || ''}`, staff: news.staff || 0, help: news.help || '', wrote: Math.max(news.wrote?.seq || 0, seen?.wrote || 0) };
  const ended = Boolean(session.flag) && !GOING.includes(session.flag) && (seen?.flag ? now.flag !== seen.flag : live && data.working !== true);
  let line = '';
  if (seen && Number.isFinite(seen.wrote)) {
    if (now.wrote > seen.wrote) line = news.wrote.staff === true ? LINES.staffWrote : LINES.personWrote;
    // Staff who come in and write at once: their message says more.
    if (now.staff > seen.staff && line !== LINES.staffWrote) line = LINES.staffJoined;
    if (!line && seen.help && !now.help) line = LINES.helpEnded;
  }
  if (line) return { show: { flag: 'news', note: line }, seen: now, ended };
  if (!ended) return { show: null, seen: now, ended };
  const flag = String(session.flag).slice(0, 32);
  // The website is not told what the agent says of a run in a chat with others: it may be about their request.
  if (data.others !== false) return { show: { flag, note: ANSWERED.includes(flag) ? LINES.answered : '' }, seen: now, ended };
  return { show: { flag, note: typeof session.notification === 'string' ? session.notification.slice(0, 200) : '' }, seen: now, ended };
}

/**
 * Watches one chat while its window is closed. `read(id)` asks the server, `tell(id, {flag, note})`
 * shows something by the launcher. What it knows is kept for this visit (this tab) under `key`, so
 * the website's next page goes on: `resume(id)` there, with the chat on screen.
 */
export function createClosedChat({ key, read, tell, doc = document, store = () => sessionStorage }) {
  // { id, watching, live, seen, shown }: `shown` stands by the launcher until the visitor answers it.
  let record = null;
  let timer = null;
  let turn = 0;
  let quiet = 0;
  let unflagged = 0;
  let failed = 0;
  const keep = () => { try { if (record) store().setItem(key, JSON.stringify(record)); else store().removeItem(key); } catch { /* storage blocked: this page only */ } };
  const kept = () => { try { const value = JSON.parse(store().getItem(key) || 'null'); return typeof value?.id === 'string' ? value : null; } catch { return null; } };
  function stop() {
    turn += 1;
    clearTimeout(timer);
    timer = null;
  }
  const wait = () => { clearTimeout(timer); timer = setTimeout(check, quiet >= QUIET_TRIES ? LATER_MS : EVERY_MS); };
  function start() {
    stop();
    quiet = 0;
    unflagged = 0;
    failed = 0;
    void check();
  }
  async function check() {
    clearTimeout(timer);
    timer = null;
    // In a hidden tab nobody sees the launcher: showing the tab asks.
    if (!record?.watching || doc.hidden) return;
    turn += 1;
    const mine = turn;
    let data = null;
    try { data = await read(record.id); } catch (error) {
      if (mine !== turn) return;
      failed += 1;
      // No longer in this chat, or nobody answers.
      if ([403, 404].includes(error?.status)) { record = null; keep(); } else if (failed < FAILED_TRIES) wait();
      return;
    }
    if (mine !== turn) return;
    failed = 0;
    const { show, seen, ended } = whatsNew(record.seen, data, record.live);
    if (ended || data.working === true) unflagged = 0; else if (record.live) unflagged += 1;
    record.live = data.working === true || (record.live && !ended && unflagged < FLAG_TRIES);
    record.seen = seen;
    record.open = data.news?.open === true;
    record.watching = record.live || record.open;
    // A line that still stands says more than the ring alone.
    if (show && (show.note || !record.shown?.note)) { record.shown = show; tell(record.id, show); }
    quiet = show ? 0 : quiet + 1;
    keep();
    if (record.watching) wait();
  }
  doc.addEventListener('visibilitychange', () => { if (!doc.hidden && record?.watching) void check(); });
  return {
    /** The window closed, or the page goes away with it open: `live`, the agent is at work; `sharing`, who is in the chat. */
    closed(id, { live, sharing }) {
      const known = knownFrom(sharing);
      const before = record?.id === id ? record : null;
      // Closed before the chat had read who is in it: as it was the last time.
      const open = known ? known.open : before?.open === true;
      record = live || open ? { id, watching: true, open, live, seen: known ? known.seen : before?.seen || null, shown: null } : null;
      keep();
      if (record) start(); else stop();
    },
    /** The window opened: what stood by the launcher is answered. */
    opened() {
      stop();
      record ||= kept();
      if (record) { record.shown = null; record.watching = false; }
      keep();
    },
    /** Nothing of this visit is kept: somebody else may use the browser next. */
    forget() { stop(); record = null; keep(); },
    /** A run of the chat ended behind the closed window, as the chat's own updates say. */
    ran(id) {
      if (record?.id !== id) record = { id, open: false, seen: null, shown: null };
      Object.assign(record, { watching: true, live: true });
      start();
    },
    /** The website's next page, its window closed: goes on for the chat `id` it opened. */
    resume(id) {
      record = kept();
      if (record?.id !== id) { record = null; keep(); return; }
      if (record.shown) tell(id, record.shown);
      if (record.watching) start();
    },
    dismissed() {
      if (record) { record.shown = null; keep(); }
    },
    stop,
  };
}
