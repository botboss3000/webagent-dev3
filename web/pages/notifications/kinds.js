// The types of notifications in words, in the order the Notifications page shows them. What can be
// switched off is the server's answer (GET /notifications/choices, `known`), not this list.
export const KINDS = {
  needs: ['Needs you', 'An approval or a question that holds the work up'],
  help: ['Someone asks for a person', 'A visitor in a chat wants to talk to you or your team'],
  failed: ['Failed or paused', 'The work stopped, or waits for a usage limit'],
  finished: ['Finished', 'Work that took longer than a minute is done'],
  resumed: ['Continued by itself', 'Work went on after a limit ended'],
  scheduled: ['Reminders and scheduled tasks', 'A reminder you asked for, or a planned task that ran'],
  message: ['Messages from the team', 'An answer to something you wrote'],
  announce: ['Announcements', 'News for everyone who uses the app'],
  model: ['Model problems', 'A model stopped working or works again, with the agents it affects'],
  security: ['Account security', 'Sign-in changes, new devices, connected agents, saved website sign-ins'],
  billing: ['Plan and billing', 'Payments, credit and plan changes'],
  storage: ['Storage', 'Nearly full, full, or cleaned up'],
};
export const FROM_AGENTS = ['needs', 'help', 'failed', 'finished', 'resumed', 'scheduled'];
// What the list of the app's own entries holds; messages and announcements have their own sections.
export const FROM_APP = ['model', 'security', 'billing', 'storage'];

export const kindName = (id) => KINDS[id]?.[0] || id;

/** The type of one of the app's own entries, by its kind (choices.rs `type_of_notice`). */
export function kindOfNotice(kind) {
  if (kind === 'account_security' || kind === 'device') return 'security';
  return FROM_APP.find((type) => kind.startsWith(type + '_')) || '';
}

export const SETTINGS = '#/notifications/settings';
/** The page with one agent's choices. */
export const agentSettings = (id) => SETTINGS + '/' + encodeURIComponent(id);
