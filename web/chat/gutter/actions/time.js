// How long ago a message was sent, as a short age that ticks while the page is visible.
const SELECTOR = '[data-gutter-created-at]';
const MINUTE = 60, HOUR = 60 * MINUTE, DAY = 24 * HOUR;

// Moves a UTC time forward by whole calendar months, clamping its day to the target month.
function addMonths(date, months) {
  const day = date.getUTCDate();
  const moved = new Date(Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + months, 1,
    date.getUTCHours(), date.getUTCMinutes(), date.getUTCSeconds(), date.getUTCMilliseconds()));
  const lastDay = new Date(Date.UTC(moved.getUTCFullYear(), moved.getUTCMonth() + 1, 0)).getUTCDate();
  moved.setUTCDate(Math.min(day, lastDay));
  return moved;
}

/** A nonnegative short age ("12s", "5m", "1h 3m", "3d", "2w", "1mo 5d", "1y 2mo 3d"), or an unavailable label for a bad time. */
export function formatRelativeTime(createdAtMs, now = Date.now()) {
  if (!Number.isFinite(createdAtMs) || !Number.isFinite(now)) return 'time unavailable';
  const elapsed = Math.max(0, now - createdAtMs);
  const seconds = Math.floor(elapsed / 1000);
  if (seconds < MINUTE) return `${seconds}s`;
  if (seconds < HOUR) return `${Math.floor(seconds / MINUTE)}m`;
  if (seconds < DAY) return `${Math.floor(seconds / HOUR)}h ${Math.floor(seconds % HOUR / MINUTE)}m`;
  const days = Math.floor(seconds / DAY);
  if (days < 7) return `${days}d`;
  const start = new Date(createdAtMs), end = new Date(createdAtMs + elapsed);
  let totalMonths = (end.getUTCFullYear() - start.getUTCFullYear()) * 12 + end.getUTCMonth() - start.getUTCMonth();
  if (addMonths(start, totalMonths).getTime() > end.getTime()) totalMonths -= 1;
  if (totalMonths <= 0) return `${Math.floor(days / 7)}w`;
  const afterMonths = addMonths(start, totalMonths);
  const restDays = Math.floor((end.getTime() - afterMonths.getTime()) / (DAY * 1000));
  const years = Math.floor(totalMonths / 12), months = totalMonths % 12;
  return years > 0 ? `${years}y ${months}mo ${restDays}d` : `${months}mo ${restDays}d`;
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
