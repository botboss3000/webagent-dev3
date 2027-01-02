// Who has control of a tab (docs/browser-page.md, "Who has control"): the agent, or the person who stepped in. It is
// kept with the tab in the worker, so it holds wherever the browser is shown and over a reload. Needs no page or engine.

/** Somebody who only scrolled gives the tab back this long after the last scroll. */
export const SCROLL_MS = 5000;
/** A chat no page tells about counts as at work this long after its last call. */
const WORKING_MS = 60_000;
/** The server counts a message's age in whole seconds. */
const CLOCK_MS = 1000;
/** From here on the numbers of what the person points at begin (agent.js `numberOf`). */
export const POINTED = 100_000;
const MAX_LINE = 200;

const lineOf = (text) => String(text ?? '').replace(/\s+/g, ' ').trim().slice(0, MAX_LINE);

/**
 * `tabs()` are worker.js's. An entry's `control` is null, { kind: 'scroll', until } or { kind: 'person', since, said, line }:
 * `line` is what the agent asks the person to do ("Your turn"), `said` the newest message of theirs known at that time.
 * `pointing`: the person chooses or writes about something in the tab (point.js). `unread`: the numbers the agent read
 * are from before the person had the tab.
 */
export function createControl({ tabs, now = Date.now }) {
  /** Chat → { on, at }: whether the page says a run of it is going on, and since when it says so. */
  const told = new Map();
  /** Chat → when its last call came. */
  const called = new Map();
  /** Chat → the number of the newest message of the person's. */
  const said = new Map();
  /** Chat → when the person last sent a message from this window. */
  const sentAt = new Map();

  function works(chat) {
    if (!chat) return false;
    const { on = false, at = -Infinity } = told.get(chat) ?? {};
    const last = called.get(chat) ?? -Infinity;
    // A call can come before the page hears of its run.
    return on || (last > at && now() - last < WORKING_MS);
  }

  /** What keeps the agent out of a tab: 'person', 'point', 'scroll', or '' for nothing. */
  function holder(entry) {
    if (entry.control?.kind === 'scroll' && now() >= entry.control.until) entry.control = null;
    if (entry.control?.kind === 'person') return 'person';
    return entry.pointing ? 'point' : entry.control?.kind ?? '';
  }

  function give(entry, line = '') {
    const before = entry.control?.kind === 'person' ? entry.control : null;
    entry.control = { kind: 'person', since: before?.since ?? now(), said: before?.said ?? said.get(entry.chat) ?? 0, line: line || before?.line || '' };
  }

  function back(entry) {
    if (entry.control?.kind === 'person') {
      entry.unread = true;
      // What the person pointed at is newer than what the agent read.
      entry.refs = new Map([...entry.refs].filter(([ref]) => ref >= POINTED));
    }
    entry.control = null;
  }

  const theirs = (chat) => tabs().filter((entry) => entry.chat === chat && entry.control);

  return {
    works, holder, back,
    /** Whether this page was told if a run of the chat is at work. */
    knows: (chat) => told.has(chat),
    holds: (entry) => Boolean(holder(entry)),

    /** The person did something in the tab: `how` is 'scroll' or 'act'. Nothing is taken from an agent that is not at work. */
    stepIn(entry, how) {
      if (!works(entry.chat) || entry.control?.kind === 'person') return;
      if (how === 'act') give(entry);
      else if (!entry.pointing) entry.control = { kind: 'scroll', until: now() + SCROLL_MS };
    },

    /** The agent asks the person to do something themselves. */
    yourTurn(entry, line) { give(entry, lineOf(line)); },

    /** A call of the agent for `chat` came or goes on. */
    called(chat) { called.set(chat, now()); },

    /** The chats on the page: [{ id, live }]. */
    runs(chats) {
      const ids = new Set(chats.map(({ id }) => id));
      for (const id of told.keys()) if (!ids.has(id)) told.delete(id);
      for (const { id, live } of chats) if (told.get(id)?.on !== live) told.set(id, { on: live, at: now() });
    },

    /** The person sent a message into `chat` from this window: that hands its tabs back. */
    sent(chat) { sentAt.set(chat, now()); for (const entry of theirs(chat)) back(entry); },

    /** The server's word on the person's newest message in `chat`, { seq, age in seconds }, `got` when it was told. It may
     *  come from another window; one sent from here was heard of then (`sent`), before the person stepped in. */
    heard(chat, message) {
      if (!Number.isFinite(message?.seq) || !Number.isFinite(message.age)) return;
      const at = (message.got ?? now()) - message.age * 1000;
      const known = at <= (sentAt.get(chat) ?? -Infinity) + CLOCK_MS;
      for (const entry of theirs(chat)) {
        if (entry.control.kind !== 'person') continue;
        if (known) entry.control.said = Math.max(entry.control.said, message.seq);
        else if (message.seq > entry.control.said && at + (entry.control.said ? CLOCK_MS : 0) >= entry.control.since) back(entry);
      }
      said.set(chat, message.seq);
    },

    /** What the page shows of a tab: { who, line, look }; `who` is also 'agent', or '' when nobody is at work. */
    shown(entry) {
      const who = holder(entry) || (works(entry.chat) ? 'agent' : '');
      return who ? { who, line: entry.control?.line || '', look: entry.look ?? null } : null;
    },
  };
}
