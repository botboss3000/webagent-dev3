// How long ago a message was sent, as a short age that ticks while the page is visible.
const SELECTOR = '[data-gutter-created-at]';

/** A nonnegative short age ("12s", "5m", "1h 3m"), or an unavailable label for a bad time. */
export function formatRelativeTime(createdAtMs, now = Date.now()) {
  if (!Number.isFinite(createdAtMs)) return 'time unavailable';
  const seconds = Math.floor(Math.max(0, now - createdAtMs) / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

/** The time control for a message created at `createdAt` (seconds); null without a usable time. */
export function timeControl(createdAt) {
  const date = new Date(Number(createdAt) * 1000);
  if (!Number.isFinite(date.getTime())) return null;
  const node = document.createElement('time');
  node.className = 'turn-gutter-time';
  node.dateTime = date.toISOString();
  node.dataset.gutterCreatedAt = String(date.getTime());
  node.textContent = formatRelativeTime(date.getTime());
  return node;
}

/** Refreshes every age under `root` once a second while the page is visible; returns the stop function. */
export function startGutterClock(root) {
  const timer = setInterval(() => {
    if (!root.isConnected) { clearInterval(timer); return; }
    if (document.visibilityState !== 'visible') return;
    for (const node of root.querySelectorAll(SELECTOR)) {
      const value = formatRelativeTime(Number(node.dataset.gutterCreatedAt));
      if (node.textContent !== value) node.textContent = value;
    }
  }, 1000);
  return () => clearInterval(timer);
}
