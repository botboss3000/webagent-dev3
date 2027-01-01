// Work attempt wording for the Issues page (docs/issue-reporting.md "Work attempts").
/** "12 min left" until `seconds` (a Unix time), or "lease ran out" once past. */
export const leaseLeft = (seconds, now = Date.now() / 1000) => {
  const minutes = Math.round((seconds - now) / 60);
  return minutes <= 0 ? 'lease ran out' : minutes < 120 ? minutes + ' min left' : Math.round(minutes / 60) + ' h left';
};
/** The table's work badge: who holds the entry's live attempt and for how long. */
export const workBadge = (row) => (row.work ? 'being worked on · ' + leaseLeft(row.work.lease_expires_at) : '');
