// A saved website sign-in in words, for the two places that list them: Manage account and an agent's
// Browser Control. Cookies and passwords never come back from the server.
const STATES = { signed_in: 'Signed in', expired: 'Needs sign-in again', failed: 'Sign-in failed' };
const when = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString() : 'never');

/** What is known about `site`, one line each. `saved_in` names the browser; older ones have none. */
export const siteLines = (site) => [
  (STATES[site.status] || 'Saved') + ' · ' + (site.steps ? site.steps + ' sign-in steps' : 'no sign-in steps'),
  'Saved ' + when(site.saved_at) + (site.saved_in ? ' from ' + site.saved_in : '') + ' · last used ' + when(site.last_used),
  site.other_owner && 'Saved through another owner\'s agent; only agents of that owner use it.',
  site.vault?.length && 'Vault entries: ' + site.vault.join(', '),
].filter(Boolean);

/** The question before `site` is removed. */
export const removeQuestion = (site) => ({ title: 'Remove the saved sign-in for ' + site.origin + '?',
  text: 'A password saved with it in the browser goes too. Vault entries you made yourself stay. You are not signed out at the website.', approveLabel: 'Remove', danger: true });
