// Settle all, Archive all and their opposites for one section, offered by its heading's menu in the
// session shelf and on the Sessions page. The server changes every session of the section, read by
// the page or not (POST /sessions/group), in as many turns as it needs.

const ACTIONS = {
  settle: { change: { settled: true }, title: 'Settle all', icon: 'circle-check', failed: 'settled' },
  unsettle: { change: { settled: false }, title: 'Un-settle all', icon: 'circle-x', failed: 'un-settled' },
  archive: { change: { status: 'archived' }, title: 'Archive all', icon: 'archive', failed: 'archived' },
  unarchive: { change: { status: 'active' }, title: 'Un-archive all', icon: 'archive-restore', failed: 'un-archived' },
};

/** What `action` changes on each session. */
export const sectionChange = (action) => ACTIONS[action].change;

/** The menu rows of a section's heading: `run(action)` starts one after its second press. */
export function sectionActions(key, count, run) {
  // A running session leaves Settled by itself, so Working has no Settle all.
  const names = key === 'archived' ? ['unarchive'] : key === 'settled' ? ['unsettle', 'archive'] : key === 'working' ? ['archive'] : ['settle', 'archive'];
  return names.map((name) => {
    const { title, icon } = ACTIONS[name];
    return [name, title, icon, () => run(name), title.replace('all', count) + '?'];
  });
}

/** Applies `action` to the section `key` of `scope` (one `agent`, or all but those in `without`); throws naming what failed. */
export async function changeSection(request, action, key, { agent = null, without = [] } = {}) {
  const failed = [];
  for (let more = true; more;) {
    const answer = await request('/sessions/group', 'POST', { action, group: key, ...(agent ? { agent } : { without }), skip: failed.map((entry) => entry.id) });
    failed.push(...answer.failed);
    more = answer.more && (answer.changed > 0 || answer.failed.length > 0);
  }
  if (failed.length) throw Error(`${failed.length} session${failed.length === 1 ? '' : 's'} could not be ${ACTIONS[action].failed}: ${failed[0].error}`);
}
