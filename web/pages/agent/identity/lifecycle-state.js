// Which archive, leave, unarchive and delete actions the profile page offers for one agent.
// `summary` is the agent's row from /models/agents (active) or ?archived=true (archived), or null.
export function lifecycleActions(agentId, summary) {
  if (agentId === 'shared_default' || !summary) return {archived: false, actions: []};
  const archived = String(summary.status || '').startsWith('archived');
  if (archived) return {archived, actions: summary.is_owner ? ['unarchive', 'delete'] : []};
  return {archived, actions: [summary.is_owner ? 'archive' : 'leave']};
}

// Delete stays disabled until the typed text matches the agent's name exactly (spaces trimmed).
export function deleteConfirmed(typed, name) {
  return !!name && String(typed || '').trim() === name;
}
