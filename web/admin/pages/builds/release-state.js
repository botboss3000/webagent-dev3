'use strict';
// The last part of a build card: where a task stands when none of its jobs runs or waits (draft, ready, broker update
// waiting or going in, live, committed, failed), what kind of build it is, and which files it changes, in plain words.
// Pure functions; builds.js puts the answer on the card's strip, on its chip and in the box above its stages.
import {isCheck, checkName, firstLine} from './sections.js';
import {laneOf} from './lanes.js';

// The kinds of build by the broker's operation: what each is called, and whether finishing it puts something live.
const KINDS = {
  build_deploy: ['App release with Rust compile', true], deploy: ['App release of a finished build', true], build: ['App build, not released', false],
  ui_deploy: ['Page and asset release', true], plugin_deploy: ['Ability, settings and docs release', true],
  host_service_deploy: ['Broker update', true], production: ['Production release', true]};
export function kindOf(job) {
  if (isCheck(job)) return 'Check only: ' + checkName(job).replace(/^./, letter => letter.toLowerCase());
  if (job?.release_mode === 'stable' && job.operation === 'build_deploy') return 'Stable rebuild of the app';
  return KINDS[job?.operation]?.[0] || 'Unknown kind of build' + (job?.operation ? ' (' + String(job.operation).replaceAll('_', ' ') + ')' : '');
}
// Whether a finished job put something live: only a kind this page knows can say so.
export const goesLive = job => !isCheck(job) && KINDS[job?.operation]?.[1] === true;

const local = path => String(path).replace(/^path:/, '').replace(/^v3\//, '');
// The kind of build a task's files will need, before any release says so; '' while nobody can tell. The broker decides at release.
export function plannedKind(paths = []) {
  const files = paths.map(local), any = test => files.some(path => test.test(path));
  return any(/^build-service\//) ? KINDS.host_service_deploy[0] : any(/\.rs$|(^|\/)(Cargo\.(toml|lock)|build\.rs|Dockerfile)$/) ? KINDS.build_deploy[0]
    : any(/^web\//) ? KINDS.ui_deploy[0] : any(/^(abilities|config|docs)\//) ? KINDS.plugin_deploy[0] : '';
}

// Changed files in groups with readable names, the largest first: [{name, files}].
export function fileGroups(paths = []) {
  const groups = new Map();
  for (const path of new Set(paths.map(local))) {
    const part = path.split('/');
    const name = part[0] === 'tests' || /\.test\.[cm]?js$|_tests?\.rs$/.test(path) ? 'Tests'
      : part[0] === 'build-service' ? 'Build broker'
      : part[0] === 'crates' ? 'App module ' + (part[1] === 'modules' && part[3] ? part[2] : part[1] || '') : part[0] === 'src' ? 'App core'
      : part[0] === 'web' ? (part[1] === 'chat' ? 'Chat' : part.includes('pages') && part[part.indexOf('pages') + 2] ? 'Page ' + part[part.indexOf('pages') + 1] : 'Shared page files')
      : part[0] === 'abilities' && part[3] ? 'Ability ' + part[2].replaceAll('_', ' ') : part[0] === 'docs' ? 'Docs' : part[0] === 'config' ? 'Settings' : 'Other files';
    groups.set(name, [...(groups.get(name) || []), path]);
  }
  return [...groups].map(([name, files]) => ({name, files: files.sort()})).sort((a, b) => b.files.length - a.files.length);
}
const count = (number, one, many = one + 's') => number + ' ' + (number === 1 ? one : many);
export const filesLine = groups => groups.map(group => group.name + ' (' + count(group.files.length, 'file') + ')').join(', ');

// A release that went live without a pre-build verdict and its late audit (docs/build-audit/late-audit.md):
// {tone, word, text} for the broker's `late_audit`, or null for a missing or unknown word.
const LATE_AUDIT = {
  waiting: {tone: null, word: '', text: 'This release went live without an audit. A late audit is tried every hour, for one day after the release.'},
  running: {tone: null, word: '', text: 'This release went live without an audit. A late audit is reading it now.'},
  passed: {tone: null, word: '', text: 'This release went live without an audit. A late audit found no proven fault; what it could not check is in its verdict.'},
  faults: {tone: 'warning', word: 'faults found after release', text: 'This release went live without an audit. A late audit found proven faults; each one is an entry in the issue tracker.'},
  never: {tone: 'warning', word: 'never audited', text: 'This release was never audited.'},
  handed: {tone: null, word: '', text: 'Its audit was handed over to an agent outside the app, which has not given a result yet.'},
};
// The same words for an audit someone asked for with "Audit now" (`late_audit_asked`).
const ASKED_AUDIT = {
  waiting: {tone: null, word: '', text: 'An audit was asked for. It starts as soon as no other audit of a live release runs.'},
  running: {tone: null, word: '', text: 'An audit was asked for. The auditor is reading this release now.'},
  passed: {tone: null, word: '', text: 'The audit that was asked for found no proven fault; what it could not check is in its verdict.'},
  faults: {tone: 'warning', word: 'faults found after release', text: 'The audit that was asked for found proven faults; each one is an entry in the issue tracker.'},
  never: {tone: null, word: '', text: 'The audit that was asked for gave no answer. Press Audit now to try again.'},
  handed: LATE_AUDIT.handed,
};
export const lateAudit = job => {
  const words = job?.late_audit_asked ? ASKED_AUDIT : LATE_AUDIT;
  return Object.hasOwn(words, job?.late_audit ?? '') ? words[job.late_audit] : null;
};

// The symbol of each tone, so no state is told by color alone.
export const ICONS = {success: '✓', running: '●', ready: '◆', warning: '‖', danger: '!', idle: '○'};
const say = (tone, word, title, text) => ({tone, word, title, text: text.filter(Boolean).join(' ')});
// In the lane of its kind of build until its release is committed, though no job of it runs (lanes.js laneRows).
const inLane = (lane, state) => ({...state, lane});

// The newest broker update a task asked the host helper for; `installs` is null while the helper does not answer.
export const installOf = (installs, task) => (task ? (installs || []).filter(item => item.args?.task_id === task).sort((a, b) => b.created_at - a.created_at)[0] || null : null);
export const isInstalling = install => ['pending', 'approved', 'running'].includes(install?.state);

// A broker update that has not gone in yet: what it waits for and what it holds back. `jobs` is the broker's list.
export function installState(install, {jobs = [], installs = [], clock}) {
  const title = 'Broker update';
  if (install.state === 'pending') return say('warning', 'needs approval', title + ' needs approval', ['Asked for at ' + clock(install.created_at) + '.', 'Nothing of it runs until you decide.']);
  if (install.state === 'approved') {
    const first = installs.find(item => item.id === install.waiting_for), why = String(install.waiting_for || '').trim().replace(/\.$/, '');
    return say('warning', 'broker update waits', title + ' waits its turn', ['Approved at ' + clock(install.decided_at || install.created_at) + '.',
      first ? 'Another host change goes first' + (first.args?.task_id ? ': the broker update of task ' + first.args.task_id : '') + '.' : why ? 'Waits for: ' + why + '.' : '', 'It starts by itself.']);
  }
  const wait = install.install_wait;
  if (!wait) return say('running', 'broker update starting', title + ' starting', ['Since ' + clock(install.decided_at || install.created_at) + ' the new broker is tried beside the running one.', 'Nothing is held yet.']);
  // The helper's list keeps jobs that have ended since; only the ones still running count.
  const named = new Set((wait.waiting_on || []).map(name => name.replace(/\.json$/, '')));
  const busy = jobs.filter(job => job.status === 'running' && (named.has(job.job_id) || wait.phase === 'draining'));
  const checks = busy.filter(isCheck).length, builds = busy.length - checks;
  const names = [...new Set(busy.map(job => job.task_id || (isCheck(job) ? checkName(job) : job.job_id.slice(0, 8))))], more = names.length - 5;
  const ahead = [builds ? count(builds, 'running build') : '', checks ? count(checks, 'running check') : ''].filter(Boolean).join(' and ') + ' to end: ' + names.slice(0, 5).join(', ') + (more > 0 ? ' and ' + more + ' more' : '');
  const held = jobs.filter(job => job.status === 'queued' && job.task_id !== install.args?.task_id), releases = held.filter(job => !isCheck(job)).length;
  const holding = releases ? count(releases, 'release') : held.length ? count(held.length, 'check') : 'every new build';
  return busy.length ? say('warning', 'broker update waits', title + ' waits', ['Waits for ' + ahead + '.', 'Holds ' + holding + ' since ' + clock(wait.since) + '.', 'It goes in by itself.'])
    : say('running', 'broker update going in', title + ' going in', ['Holds ' + holding + ' since ' + clock(wait.since) + '.', 'The broker restarts, then the queue goes on.']);
}

// What holds a waiting job back beyond its turn: {what, task}, when that is a broker update of another task; else null.
// The broker says it on the job itself; the host's request adds since when.
export function heldBy(job, installs) {
  if (job?.status !== 'queued') return null;
  const reason = String(job.waiting_reason || '');
  const task = /broker install (?:of task |pending \(task )([\w.-]*\w)/.exec(reason)?.[1] || /release of task ([\w.-]*\w), whose broker install/.exec(reason)?.[1];
  if (!task || task === job.task_id) return null;
  const install = installOf(installs, task), going = install?.state === 'running' && install.install_wait;
  return {task, since: going ? install.install_wait.since : null, what: going || !/, whose broker install/.test(reason) ? 'the broker update of task ' + task : 'the release of task ' + task + ', whose broker update is live but not committed'};
}

const ENDED = {failed: 'failed', cancelled: 'was cancelled', stale: 'is out of date: the source changed under it', uncertain: 'ended without a clear result', interrupted: 'was interrupted'};
// Newer than a job's end by more than the broker's own bookkeeping.
const EDIT_SLACK_SECONDS = 5;

// Whether a broker update holds a place in the Broker lane: from its request until a release of its task went live.
const liveRelease = job => !isCheck(job) && job.status === 'completed' && goesLive(job);
export const updateOpen = (install, jobs = []) => isInstalling(install) || install?.state === 'done' && !install.reverted_by && !jobs.some(job => liveRelease(job) && job.created_at > install.created_at);
// The newest check of each kind, newest first.
export function newestChecks(jobs) {
  const newest = new Map();
  for (const job of jobs) if (isCheck(job) && !newest.has(checkName(job))) newest.set(checkName(job), job);
  return [...newest].map(([name, job]) => ({name, job}));
}

// What the broker recorded about closing a live release (`rebuild_closeout`): it commits the released files, then gives back the
// task's file reservations. {commit, committed, held: committed, but the reservations not given back, failed, why: in plain words}
// A broker that does not record the commit of a failed step still tells: some refusals only come after the commit was made.
// The task had no reservations left to give back.
const NOTHING_HELD = /^Explicit held scopes required/;
// [refusal, in plain words, whether the commit was made before it]
const CLOSING_FAULTS = [[/^Current synchronized completed release required/, 'the broker did not accept the release as finished and in step with the source', true],
  [/^(Latest source generation must be published|Source generation changed after submission|Published ownership generation changed)/, 'the task has a newer version than the released one', true],
  [/^Task has unresolved execution/, 'another job of the task had not ended', true], [/^Release dependency changed/, 'something the release depends on changed since', true],
  [/^Promoted source changed after release/, 'the source files changed after the release', true], [/^Stale ownership revision/, 'the record of its reservations changed at the same moment', true],
  [/^(Commit bytes differ from release|Release path absent from selected commit|Release commit verification rejected)/, 'the broker could not match the commit with the release', true],
  [NOTHING_HELD, '', true],
  [/^Deployment not healthy/, 'the app was not healthy at that moment'], [/^Checkout differs from the released files/, 'the source files changed after the release'],
  [/^Release files were pruned/, 'the files of the release were already cleaned up']];
export function closeoutOf(record) {
  const commit = record?.commit || '', failed = record?.status === 'failed', reason = firstLine(record?.reason).replace(/\.$/, '');
  const known = CLOSING_FAULTS.find(([test]) => test.test(reason)), committed = Boolean(commit) || failed && known?.[2] === true;
  return {commit, committed, held: committed && Boolean(record?.status) && record.status !== 'complete' && !NOTHING_HELD.test(reason), failed, why: known ? known[1] : reason};
}

// Where a task stands when nothing of it runs or waits: {tone, word, title, text, lane}. `task` is its open row, null for a job whose
// task is closed or not asked about; `jobs` its known jobs, newest first; `installs` the host's broker updates (null: not answered
// yet), `installsFrom` when their list begins, if it is cut, `heard` when the host helper last answered, if it does not now; `all` the broker's whole job list; `closeout` what the broker recorded
// about closing its newest release (closeoutOf); `complete` whether no job is known to be missing that could have failed.
export function restState({task = null, jobs = [], installs = [], installsFrom = null, heard = null, all = [], closeout = null, planned = '', complete = true, clock}) {
  const last = jobs[0] || null, id = task?.label || last?.task_id, install = installOf(installs, id);
  const broker = Boolean(install) || planned === KINDS.host_service_deploy[0], released = jobs.find(job => !isCheck(job)) || null;
  const at = job => clock(job.finished_at || job.created_at), whyOf = job => firstLine(job.reason).replace(/\.$/, '');
  const closing = closeoutOf(closeout), because = closing.why ? ': ' + closing.why : '';
  if (task && isInstalling(install)) return inLane(install.state === 'pending' ? 'host' : 'broker', installState(install, {jobs: all, installs, clock}));
  if (task && updateOpen(install, jobs)) {
    const since = 'The new broker runs since ' + clock(install.finished_at || install.decided_at || install.created_at) + '.', tried = released?.created_at > install.created_at && released.status !== 'completed' ? released : null;
    return inLane('broker', tried ? say(tried.status === 'cancelled' ? 'ready' : 'danger', 'live, not committed', 'Live, not committed', [since, 'Its own release, which commits it, ' + (ENDED[tried.status] || 'has the unknown status “' + tried.status + '”') + ' at ' + at(tried) + (whyOf(tried) ? ': ' + whyOf(tried) : '') + '.'])
      : say('ready', 'live, not committed', 'Live, not committed', [since, 'Its own release, which commits it, is not queued.']));
  }
  // A release that went live stays the state until its commit is there, whatever check ran since.
  if (task && released && liveRelease(released) && !closing.committed) return inLane(laneOf(released).id, closing.failed
    ? say('danger', 'live, closing failed', 'Live, but its closing step failed', ['It went live at ' + at(released) + '.', 'The step that commits it and gives back its file reservations failed' + because + '.', 'Whether it is committed is not known here.'])
    : say('ready', 'live, not committed', 'Live, not committed', ['It went live at ' + at(released) + '.', 'Its commit is not known here yet.']));
  // Nothing is left to do for a committed release, so it stands with the finished ones though its task still counts as open: also
  // when its session is gone or a check ran since, as long as its reservations are held.
  const live = () => {
    const {commit, committed, held, why, failed} = closing, shared = task?.scopes_truncated || task?.scopes?.includes('module:workspace');
    const state = say('success', committed ? 'live and committed' : 'live', committed ? 'Live and committed' : 'Live', ['It went live at ' + at(released) + '.',
      commit ? 'Commit ' + commit.slice(0, 8) + '.' : committed ? '' : 'Its commit is not known here.', !committed && failed ? 'The step that commits it failed' + because + '.' : '',
      task && held ? 'Its file reservations are still held; ' + (shared ? 'only tasks that change the shared build files may have to wait for it.' : 'other work isn’t blocked.') + (why ? ' They were not given back because ' + why + '.' : '') : '']);
    return task ? inLane('recent', state) : state;
  };
  if (task && released && liveRelease(released) && closing.held) return live();
  // Set aside on purpose (suspended): what its checks said counts again once someone continues it.
  if (task?.suspended) return say('idle', 'paused', 'Paused', [task.last_activity_at ? 'Last worked on at ' + clock(task.last_activity_at) + '.' : '', 'Its draft is deleted for good after 7 days without work.', 'Nothing is queued.']);
  if (task?.state === 'orphaned') return say('danger', 'session gone', 'Its session is gone', ['The session that owns this task stopped answering.', 'Nothing is queued.']);
  const unseen = task && broker && installs === null ? 'The host helper has not answered yet, so a broker update would not show here.'
    : task && broker && heard ? 'The host helper last answered at ' + clock(heard) + ', so a newer broker update would not show here.'
    : task && broker && !install && installsFrom && last && installsFrom > (last.finished_at || last.created_at) ? 'The host helper lists only its newest requests, so an older broker update would not show here.' : '';
  // An update that did not go in counts until something of the task has run since.
  if (task && install && !['done', 'cancelled'].includes(install.state) || task && install?.reverted_by) {
    const ended = install.finished_at || install.decided_at || install.created_at;
    if (!last || (last.finished_at || last.created_at) <= ended) {
      if (install.reverted_by) return say('danger', 'broker update undone', 'Broker update undone', ['It went in at ' + clock(ended) + ' and was taken out again.', 'The change is not live.']);
      // The helper prints the part that matters last.
      const why = firstLine(String(install.error || '').trim().split('\n').pop());
      return say('danger', 'broker update failed', 'Broker update ' + ({denied: 'refused', expired: 'not approved in time'}[install.state] || 'failed'), ['Ended at ' + clock(ended) + '.', why ? /[.!?…]$/.test(why) ? why : why + '.' : '', 'The change is not live.']);
    }
  }
  if (last && last === released) {
    const why = whyOf(released);
    if (released.status === 'completed') {
      if (!goesLive(released)) return say('idle', 'finished', 'Finished', ['Ended at ' + at(released) + '.', KINDS[released.operation] ? 'This kind of build puts nothing live.' : 'This page does not know this kind of build, so it cannot say whether anything went live.']);
      return live();
    }
    if (!ENDED[released.status]) return say('idle', 'status “' + released.status + '”', 'Status “' + String(released.status).replaceAll('_', ' ') + '”', ['This page does not know this status.']);
    return say(released.status === 'cancelled' ? 'idle' : 'danger', released.status === 'cancelled' ? 'release cancelled' : 'release ' + (released.status === 'failed' ? 'failed' : released.status.replaceAll('_', ' ')),
      'Release ' + ENDED[released.status], ['Ended at ' + at(released) + (why ? ': ' + why : '') + '.', task ? 'Nothing is queued.' : '']);
  }
  if (!last) {
    if (task?.requested?.length) return say('warning', 'waits to edit', 'Waits to edit', ['Other tasks hold ' + count(task.requested.length, 'file or area', 'files or areas') + ' it asked for.']);
    return say('idle', 'draft', 'Draft', [task?.created ? 'Being written since ' + clock(task.created) + '.' : '', complete ? 'No check has run and nothing is queued.' : 'Nothing is queued, and no check of it is listed.', unseen]);
  }
  // Its newest job is a check: the newest of each kind counts.
  const newest = newestChecks(jobs), bad = newest.find(({job}) => !['completed', 'cancelled'].includes(job.status)), passed = newest.filter(({job}) => job.status === 'completed');
  if (bad) {
    const {name, job} = bad;
    return say('danger', job.status === 'failed' ? 'check failed' : 'check ' + String(job.status).replaceAll('_', ' '), name + ' ' + (ENDED[job.status] || 'has the unknown status “' + job.status + '”'), ['Ended at ' + at(job) + (whyOf(job) ? ': ' + whyOf(job) : '') + '.', task ? 'Nothing is queued.' : '', unseen]);
  }
  if (last.status === 'cancelled') return say('idle', task ? 'draft' : 'check cancelled', task ? 'Draft' : 'Check cancelled', ['Its last check was cancelled at ' + at(last) + '.', 'Nothing is queued.', unseen]);
  if (!task) return say('ready', 'check passed', 'Check passed', ['It passed at ' + at(last) + '.', 'A check puts nothing live.']);
  // Ready only on evidence. The broker's last activity is any change of the task's record, so it can only say that the files may
  // have changed; for some tasks the broker does not send it.
  const told = Number.isFinite(task.last_activity_at), later = told && task.last_activity_at > (last.finished_at || last.created_at) + EDIT_SLACK_SECONDS;
  if (!complete || !told || later || unseen) {
    return say(complete ? 'ready' : 'idle', 'last check passed', 'Its last check passed', ['It passed at ' + at(last) + '.', later ? 'The task changed again at ' + clock(task.last_activity_at) + ', so its files may be newer than that check.' : !told ? 'This page is not told whether the task changed since.' : '',
      complete ? '' : 'Its earlier checks are not read yet.', 'It is not queued.', unseen]);
  }
  return say('ready', broker ? 'ready to install' : 'ready to release', broker ? 'Ready to install' : 'Ready to release', [(passed.length > 1 ? 'Its ' + passed.length + ' checks passed, the last' : 'Its last check passed') + ' at ' + at(last) + '.', 'It is not queued: its session has to start it.']);
}
