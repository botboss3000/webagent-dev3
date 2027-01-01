// Which tab is which in the worker (docs/browser-page.md, "Tabs"): the one a link means, the one that
// closes to make room, and what the device keeps of them. A tab here has { id, tab, chat, mine, used,
// run, seen, kept, asleep, loaded, opening, navigating }; worker.js `addTab` says what they mean.

export const blank = (url) => !url || /^about:/.test(url);
export const addressOf = (entry) => entry.kept?.url ?? entry.tab.url();

/** The tab used last, of one chat or ('') of none, or of all. */
export const lastUsed = (tabs, chat) => tabs.filter((entry) => chat === undefined || entry.chat === chat).sort((a, b) => b.used - a.used)[0];

/** The agent's tab that closes when there are too many: the one unused for longest, never one that
 *  shows, that the person opened or acted in last, or that `busy` says is needed. */
export const toClose = (tabs, active, busy) => tabs
  .filter((entry) => entry.chat && !entry.mine && entry !== active && !entry.navigating && !busy(entry))
  .sort((a, b) => a.used - b.used)[0];

/** The tab that goes to sleep to make room in the engine: unused for longest, the agent's before the
 *  person's, who may have typed something there. Never one that shows, loads or `busy` says is needed. */
export const toSleep = (tabs, active, busy) => tabs
  .filter((entry) => !entry.asleep && entry !== active && !entry.navigating && !busy(entry))
  .sort((a, b) => a.mine - b.mine || a.used - b.used)[0];

/** The tab a link means: the one it was given for, else one with its address. Tab numbers start
 *  afresh elsewhere, so a number counts only where a link was given for that address. */
export const linked = (tabs, { url, chat = '', tab = 0 }) => tabs.find((entry) => entry.id === tab && entry.chat === chat && entry.seen.includes(url))
  || tabs.find((entry) => entry.chat === chat && addressOf(entry) === url)
  || tabs.find((entry) => addressOf(entry) === url);

/** Runs `visit` in a tab. When a tab that was not open yet (`kept`) is still empty afterwards, because its
 *  page failed or was stopped, it keeps its address, so Reload tries it again. */
export async function visiting(entry, visit) {
  const was = entry.before = entry.kept ?? entry.before ?? null;
  entry.kept = null;
  try { return await visit(); } finally {
    if (!entry.navigating) { // otherwise another visit has taken over, and does this
      entry.before = null;
      if (was && !blank(was.url) && !entry.tab.isDisposed() && blank(entry.tab.url())) entry.kept = { ...was, ok: false };
    }
  }
}

/** `gone` closes: what the chat's card shows (web/chat/browser/place.js) goes on with its chat's tab used last. */
export function handDown(tabs, gone) {
  const heir = gone.chat && lastUsed(tabs.filter((entry) => entry !== gone), gone.chat);
  if (heir && (gone.run?.at ?? 0) > (heir.run?.at ?? 0)) heir.run = gone.run;
}

/** What the device keeps (client.js). `ok` only once a page has loaded: one that ends the whole app
 *  tab is not opened by itself again. */
export const toKeep = (tabs, active, inChat = '') => tabs.filter((entry) => !entry.tab.isDisposed()).map((entry) => {
  const at = addressOf(entry);
  const url = blank(at) ? entry.opening || '' : at;
  const { id, chat, mine, used, run, seen, kept, control, look } = entry;
  return { id, chat, mine, used, run, seen, url, title: (kept?.title || entry.tab.title()).slice(0, 300), ok: kept ? kept.ok : entry.loaded === url, ...(control?.kind === 'person' ? { control, look } : {}), ...(entry === active ? { active: true, inChat } : {}) };
}).filter(({ url }) => url);
