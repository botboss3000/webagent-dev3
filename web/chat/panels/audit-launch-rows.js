// The state word of a build auditor's chat, shown beside it in the Chat options Sub-agents list.

const VERDICTS = { pass: 'passed', revise: 'changes requested', ask: 'asked you', stop: 'stopped' };

// The words a row shows: running while the auditor works, then its verdict, or timed out.
export function launchState(row) {
  if (row?.verdict) return VERDICTS[row.verdict] || String(row.verdict);
  if (row?.status === 'timed_out' || row?.status === 'expired') return 'timed out';
  return row?.status === 'launched' ? 'running' : String(row?.status || 'waiting');
}
