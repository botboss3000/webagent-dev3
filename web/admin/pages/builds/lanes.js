'use strict';
// The release lanes of the Builds page. The broker picks one lane for each release from the files it
// changes (build-service/host.py _release_plan) and records it as the job's operation; checks run in a
// lane of their own. Production releases (production.js) run beside the queue; their chips stand in the Host lane with the host actions that wait (host-access.js). Pure functions; builds.js draws one carousel per lane.
import {isCheck} from './sections.js';

export const LANES = [
  {id: 'production', name: 'Production', about: 'The stable app, published to the public repository once approved', operations: ['production']},
  {id: 'full', name: 'Full build', about: 'Compiles the app and replaces its containers', operations: ['build_deploy', 'build', 'deploy']},
  {id: 'ui', name: 'UI', about: 'Page and style changes, published without a compile', operations: ['ui_deploy']},
  {id: 'plugins', name: 'Plugins', about: 'Abilities, settings and docs, published without a restart', operations: ['plugin_deploy']},
  {id: 'broker', name: 'Broker', about: "The build broker's own code", operations: ['host_service_deploy']},
  {id: 'checks', name: 'Checks', about: 'Tests and compile checks; nothing is released', operations: ['check']},
];

// The lane a job runs in. A release with an operation this page does not know is shown with the full builds.
export function laneOf(job) {
  if (isCheck(job)) return LANES.find(lane => lane.id === 'checks');
  return LANES.find(lane => lane.operations.includes(job?.operation)) || LANES.find(lane => lane.id === 'full');
}

// A release that neither runs nor waits in line but still needs something: 'settle' (cut off while going live, it holds the
// queue; queue-hold.js), 'audit' (built, it waits for its build audit; parked.js), or null.
export const asideOf = job => (job?.hold ? 'settle' : job?.status === 'parked' ? 'audit' : null);

// The broker's list answer with those releases marked on their jobs (`hold`, `parking`), so each stands in its own lane. One
// whose job is not in the list gets a row from what the answer says of it: only a compiled release can wait for its audit.
export function withAside(data) {
  const row = (item, fields) => {
    let job = data.jobs.find(other => other.job_id === item.job_id);
    if (!job) data.jobs.push(job = {job_id: item.job_id, task_id: item.task_id, summary: item.summary || item.task_id || '', session_name: item.session,
      operation: item.operation || 'build_deploy', created_at: item.parked_at ?? item.finished_at, finished_at: item.finished_at});
    Object.assign(job, fields);
  };
  if (typeof data.queue_hold?.job_id === 'string') row(data.queue_hold, {status: 'uncertain', hold: data.queue_hold});
  for (const item of Array.isArray(data.parked) ? data.parked : []) if (typeof item?.job_id === 'string') row(item, {status: 'parked', parking: item});
  return data;
}

// The merged build a release is built in, from the listed `jobs`; null for any other job, and again once the build failed and
// split. `named` is that build's ID from the step detail. Without it, a finished release has its build's start time; a running
// one has none yet, so it is known only while a single merged build runs.
export function mergeLead(job, jobs, named = null) {
  if (!job?.task_id || job.phase !== 'batched_waiting' && !/^Merged with \d+ others/.test(job.summary || '')) return null;
  const builds = jobs.filter(other => !other.task_id && /^Merged build of /.test(other.summary || ''));
  const running = job.status === 'running' ? builds.filter(other => ['queued', 'running'].includes(other.status)) : [];
  return builds.find(other => other.job_id === named) || builds.find(other => Number.isFinite(job.started_at) && other.started_at === job.started_at)
    || (!named && running.length === 1 ? running[0] : null);
}

// `items` with each merged build directly followed by its releases, at the place of the first of them. The rest keep their order.
export function mergedFirst(items, jobOf, leadOf) {
  const sets = new Map();
  for (const item of items) {
    const job = jobOf(item), lead = leadOf(job), key = (lead || job).job_id;
    if (!sets.has(key)) sets.set(key, []);
    if (lead) sets.get(key).push(item);
    else sets.get(key).unshift(item);
  }
  return [...sets.values()].flat();
}

// The lanes that have running or waiting jobs, in a fixed order, each with those jobs in queue order; an inactive
// lane is left out. `resting` are open tasks without a live job whose state keeps them in a lane ({row, lane}, release-state.js):
// they come first. `laneFor(group, job)` may name another lane for a job. A task with a check and a
// release both live has a chip in each lane; `index` is the task's place in the whole line, null for one that stands aside.
export function laneRows(groups, isActive, resting = [], laneFor = (group, job) => laneOf(job).id) {
  const rows = LANES.map(lane => ({lane, items: resting.filter(item => item.lane === lane.id)}));
  let next = 0;
  for (const group of groups) {
    const index = asideOf(group.main) ? null : next++;
    for (const job of group.jobs) {
      if (isActive(job)) rows.find(row => row.lane.id === laneFor(group, job)).items.push({group, job, index: asideOf(job) ? null : index});
    }
  }
  return rows.filter(row => row.items.length);
}

// The card under the lanes: the open chip's own job, also once it has finished, or the task a page address links to. Null
// while nothing is open there. `live` says whether the job still holds a place in line.
export function laneCard(groups, open, isActive) {
  if (!open) return null;
  const group = groups.find(item => item.jobs.some(job => job.job_id === open.jobId));
  if (!group) return null;
  const opened = group.jobs.find(job => job.job_id === open.jobId);
  // A linked check that already finished shows its task's current job, as the link always did.
  const main = open.from === 'lane' || isActive(opened) ? opened : group.main;
  return {group: {...group, main, others: group.jobs.filter(job => job !== main)}, live: isActive(main)};
}

// The marker of a live job: 'building' (a release at work, flashing), 'checking' (a check at work,
// flashing) or 'waiting' (queued, waiting for its audit, or started but held until it gets a resource, solid yellow). Null for every other
// status, which keeps its own mark. `snapshot` is the job's step read; without one a started job counts as at work.
export function markerOf(job, snapshot) {
  if (job?.status === 'queued' || job?.status === 'parked') return 'waiting';
  if (job?.status !== 'running') return null;
  const detail = snapshot?.detail || {}, steps = Array.isArray(detail.steps) ? detail.steps : [];
  const held = detail.waiting || (steps.some(step => step.state === 'waiting') && !steps.some(step => step.state === 'running'))
    || (!steps.length && String(snapshot?.verdict || '').startsWith('waiting for'));
  return held ? 'waiting' : isCheck(job) ? 'checking' : 'building';
}
