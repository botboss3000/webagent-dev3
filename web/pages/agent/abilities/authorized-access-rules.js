// Grant words for the Authorized access section: pure helpers, so the status, expiry and
// permission chips are testable without a DOM.
const DAY = 86_400_000;

// "in 3 days", "expired", "never" for a Unix-seconds expiry.
export function expiryWords(seconds, now = Date.now()) {
  if (!Number.isFinite(seconds) || seconds <= 0) return 'never';
  const at = seconds * 1000;
  if (at <= now) return 'expired';
  const days = Math.ceil((at - now) / DAY);
  if (days <= 1) return 'expires within a day';
  return 'expires in ' + days + ' days';
}

// ok, expiring (within seven days), expired or unknown for one credential's metadata.
export function credentialState(metadata, now = Date.now()) {
  if (!metadata || typeof metadata !== 'object') return 'unknown';
  const at = Number(metadata.expires_at_unix);
  if (!Number.isFinite(at) || at <= 0) return 'ok';
  if (at * 1000 <= now) return 'expired';
  if (at * 1000 - now <= 7 * DAY) return 'expiring';
  return 'ok';
}

// The account line under the provider name, from the metadata a connect or check stored.
export function credentialWords(metadata) {
  if (!metadata || typeof metadata !== 'object') return 'Token saved, not checked yet';
  const login = metadata.login ? String(metadata.login) : 'unknown account';
  const kind = metadata.token_kind === 'classic' ? 'classic token' : 'fine-grained token';
  const scopes = Array.isArray(metadata.scopes) && metadata.scopes.length
    ? ' · ' + metadata.scopes.join(', ') : '';
  return login + ' · ' + kind + scopes;
}

// Status and permission chips for one grant row, in reading order.
export function grantChips(grant, now = Date.now()) {
  if (!grant || typeof grant !== 'object') return [];
  const chips = [grant.access === 'read_write' ? 'Read and write' : 'Read only'];
  const allow = grant.allow || {};
  if (allow.merge) chips.push('merge');
  if (allow.force_push) chips.push('force push');
  if (allow.delete_branch) chips.push('delete branches');
  if (allow.create_repo) chips.push('create repositories');
  const agents = Array.isArray(grant.agents) ? grant.agents : [];
  chips.push(agents.includes('*') ? 'all agents' : agents.length === 1 ? 'one agent' : agents.length + ' agents');
  if (grant.status === 'expired' || (Number.isFinite(grant.expires_at) && grant.expires_at * 1000 <= now)) {
    chips.push('expired');
  } else {
    chips.push(expiryWords(grant.expires_at, now));
  }
  return chips;
}

// "2 repositories: a/b, c/d" style text for a grant's reach.
export function reachWords(grant) {
  if (!grant) return '';
  if (typeof grant.reach === 'string' && grant.reach) return grant.reach;
  const scope = grant.scope || {};
  if (scope.kind === 'account') return 'All repositories this token can reach';
  if (scope.kind === 'repos') {
    const names = (scope.repos || []).map((repo) => repo && repo.name).filter(Boolean);
    return names.length === 1 ? names[0] : names.length + ' repositories: ' + names.join(', ');
  }
  if (scope.kind === 'branch') {
    const name = scope.repo && scope.repo.name ? scope.repo.name : 'one repository';
    return name + ' → branches ' + (scope.branches || []).join(', ');
  }
  return 'Unknown reach';
}

// A comma- or newline-separated list, trimmed, without empty entries.
export function parseList(value) {
  return String(value || '')
    .split(/[\s,]+/)
    .map((item) => item.trim())
    .filter(Boolean)
    .slice(0, 32);
}

// The client-side problem with a grant form, or '' when it can be sent.
export function formProblem({ reach, repos, repo, branches }) {
  if (reach === 'repos' && !repos.length) return 'Enter at least one repository as owner/name.';
  if (reach === 'branch' && !repo) return 'Enter the repository this branch access covers.';
  if (reach === 'branch' && !branches.length) return 'Enter at least one branch or pattern.';
  return '';
}

// Seconds-left rounded to one of the grant expiry choices, for the Keep current default.
export function expiryChoice(expiresAt, now = Date.now()) {
  if (!Number.isFinite(expiresAt) || expiresAt <= 0) return '0';
  const days = Math.ceil((expiresAt * 1000 - now) / DAY);
  if (days <= 1) return '1';
  if (days <= 7) return '7';
  return '30';
}
