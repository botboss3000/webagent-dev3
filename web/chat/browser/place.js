// Which tab the chat's browser card shows and where the card stands in the transcript
// (docs/browser-page.md, "In the chat"). No page needed, so both can be tested alone.
import { isLiveRunStatus } from '../core/run-status.js';

/** The tabs of `chat`, the one used last first. */
export const tabsOfChat = (tabs, chat) => tabs.filter((tab) => tab.chat === chat).sort((a, b) => b.used - a.used);

/** The tab the agent used last; without one that says so, the one used last. */
export const cardTab = (tabs, chat) => tabsOfChat(tabs, chat).sort((a, b) => (b.run?.at ?? 0) - (a.run?.at ?? 0))[0] ?? null;

/** The run a tab belongs to. The page may not have known it at the call: then the newest that had begun by then. '' for none. */
export function runOfTab(tab, runs) {
  if (tab.run?.id) return tab.run.id;
  const at = tab.run?.at ?? tab.used;
  return runs.filter((run) => Number(run.created_at) * 1000 <= at).sort((a, b) => b.created_at - a.created_at)[0]?.id ?? '';
}

/** The run at work: a chat has one at a time, others wait in line. '' for none. */
export const liveRun = (runs) => runs.find((run) => isLiveRunStatus(run.status) && run.status !== 'queued')?.id || '';

const isMessage = (node) => Boolean(node.dataset.publicId);

/**
 * The node the card stands before: null for the end of the list, undefined when its run is not drawn.
 * While the run goes on that is the end; afterwards it is the first message of what came after the run.
 */
export function cardPlace(nodes, runId, runs) {
  const others = nodes.filter((node) => !node.classList.contains('chat-browser-card'));
  const tail = others.at(-1)?.classList.contains('chat-typing-ellipsis') ? others.at(-1) : null;
  if (runs.some((run) => run.id === runId && isLiveRunStatus(run.status))) return tail;
  const last = others.findLastIndex((node) => isMessage(node) && node.dataset.runId === runId);
  if (last < 0) return undefined;
  return others.slice(last + 1).find(isMessage) ?? tail;
}

/** The website of an address, as people write it. */
export function siteOf(url) {
  try { return new URL(url).hostname.replace(/^www\./, ''); } catch { return ''; }
}
