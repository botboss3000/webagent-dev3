'use strict';
// The Controls area of a build card: every action an administrator can take on this build and its task, beside the
// queue buttons. The broker checks each one again; what is shown here only says what it would accept now.
import {cardButton} from './queue-order.js';
import {plainPhase} from './card-detail.js';
import {holdView} from './queue-hold.js';
import {goesLive} from './release-state.js';
import {isCheck} from './sections.js';

const SETTLED = new Set(['completed', 'failed', 'cancelled', 'stale']);
const PAUSABLE = ['compile_test', 'compile_release', 'plugin_compile'];
const HELD = ['parked', 'waiting_intervention'];
const count = (n, word) => n + ' ' + word + (n === 1 ? '' : 's');

// The compile and test steps of a job that can be paused, resumed or ranked now.
export const jobPhases = (phases, jobId) => Object.values(phases || {}).filter(phase => phase.job_id === jobId
  && ['running', 'recovery_required', ...HELD].includes(phase.state));

// The actions for one card, in the order shown. `release` is the card's newest release, `task` is the task's row in the broker's open-task list, `jobs` the
// task's jobs, `phases` this job's measured steps, `audits` its audit switches and handover (build-audits.js). Each: {id, label, about, why (set when it is off), ask (the
// question before it runs, or null), confirm, reason (the text offered when the broker needs one), danger, phase, on (a switch's state)}.
export function cardActions({job, release, task, jobs = [], phases = [], audits = []}) {
  const list = [];
  const hold = holdView(job.hold);
  if (hold?.action) list.push({id: 'settle', label: hold.label, about: 'Settles this release and starts the queue again.', why: '', ask: hold.ask, confirm: hold.label, reason: hold.reason});
  // A stacked task's release that reached its turn before the task it builds on released (README "Stacked tasks").
  if (job.waiting_on_base) list.push({id: 'alone', label: 'Release alone', about: 'Stops waiting for task ' + job.waiting_on_base + '.',
    why: job.task_key ? '' : 'Refresh the page first.',
    ask: 'It no longer waits for task ' + job.waiting_on_base + '. Its release applies only its own changes on current source, and its full tests run on them. Its session is told.',
    confirm: 'Release alone', reason: 'Released alone from the Builds page'});
  if (job.parking) list.push({id: 'extend', label: '+5 min', about: 'Gives its audit five more minutes.', why: job.parking.extendable ? '' : 'It has waited as long as allowed.', ask: null});
  // The card's newest release, once it is live and nothing of the card runs. The broker says when it cannot be read.
  if (release?.status === 'completed' && !isCheck(release) && (goesLive(release) || release.rebuild_closeout?.commit)
    && ![job, ...jobs].some(other => !SETTLED.has(other.status))) {
    // An automatic late audit that only waits makes room for one asked for here.
    const under = release.late_audit === 'running' || release.late_audit === 'waiting' && release.late_audit_asked;
    list.push({id: 'audit', label: 'Audit now', about: 'A build auditor reads this release for faults, also while auditors are off. The release stays as it is.',
      why: under ? 'An audit of this release is ' + (release.late_audit === 'running' ? 'running.' : 'waiting to start.') : '', ask: null, jobId: release.job_id});
  }
  list.push(...audits);
  const cancel = job.cancellation || {};
  const over = job.status === 'completed' || SETTLED.has(job.status) || ['uncertain', 'interrupted'].includes(job.status);
  if (cancel.available || (cancel.requested && !over)) {
    const queued = cancel.mode === 'queued', deploying = cancel.mode === 'deployment_stop';
    const shared = (cancel.affected_job_ids || []).length;
    list.push({id: 'stop', danger: true, label: queued ? 'Cancel' : deploying ? 'Stop deployment' : 'Stop',
      about: queued ? 'Takes this out of the queue.' : 'Ends this run now.', why: cancel.requested ? 'Stop requested.' : '',
      ask: (shared > 1 ? 'This stops all ' + shared + ' jobs in the shared build. ' : '')
        + (deploying ? 'Its deployment has started, so stopping can leave a release that someone has to sort out.'
          : queued ? 'It leaves the queue and does not run.' : 'Its work so far is lost and nothing is released.'),
      confirm: queued ? 'Cancel it' : 'Stop it'});
  }
  for (const phase of phases) {
    const step = plainPhase(phase.phase), rank = Number(phase.priority) || 0, key = phase.phase_id;
    const add = action => list.push({why: '', ask: null, phase, ...action, id: action.id + ':' + key});
    if (phase.state === 'running' && PAUSABLE.includes(phase.phase)) add({id: 'pause', label: 'Pause compile', about: 'Holds its ' + step + ' and frees memory for others.'});
    if (HELD.includes(phase.state)) add({id: 'resume', label: 'Resume compile', about: 'Its ' + step + ' can go on when memory allows.'});
    if (phase.state === 'recovery_required') add({id: 'clear', label: 'Clear stopped step', about: 'Removes what is left of its ' + step + '.', ask: 'This removes the interrupted compile container. The task keeps its claims.', confirm: 'Clear it'});
    else {
      add({id: 'raise', label: 'Raise priority', about: 'Memory goes to its ' + step + ' sooner. Now ' + rank + '.', why: rank >= 2 ? 'Already the highest, 2.' : ''});
      add({id: 'lower', label: 'Lower priority', about: 'Memory goes to others before its ' + step + '. Now ' + rank + '.', why: rank <= -2 ? 'Already the lowest, -2.' : ''});
    }
  }
  if (!task) return list;
  const live = jobs.some(other => !SETTLED.has(other.status));
  const first = live ? (job.status === 'uncertain' ? 'Settle this release first.' : 'Stop this task’s builds and checks first.') : '';
  const claims = (task.scopes || []).length, asked = (task.requested || []).length;
  list.push({id: 'release', label: 'Release claims', about: claims || asked ? 'Frees ' + count(claims, 'claim') + '. The task and its edits stay.' : '',
    why: first || (claims || asked ? '' : 'This task holds no claims.'),
    ask: 'Other tasks can use its files and areas. The task keeps its edits, and its session asks for the claims again to go on. After 7 days without work the edits are deleted for good.',
    confirm: 'Release claims', reason: 'Claims released from the Builds page'});
  list.push({id: 'take', label: 'Take over', about: 'Moves the task to a new one of yours.',
    why: first || (['owned', 'validating', 'orphaned'].includes(task.state) ? '' : 'Not possible while the task is ' + String(task.state || 'unknown').replaceAll('_', ' ') + '.'),
    ask: 'Its work moves to a new follow-up task in your name. Its session can no longer change it.',
    confirm: 'Take over', reason: 'Taken over from the Builds page'});
  list.push({id: 'abandon', danger: true, label: 'Abandon', about: 'Ends the task for good.', why: first,
    ask: 'The task ends. Its claims, waiting requests and unfinished edits are dropped.',
    confirm: 'Abandon task', reason: 'Abandoned from the Builds page'});
  return list;
}

// An action that is a setting of this build: its name beside a drawn switch (components/config-controls).
function switchButton(action, press) {
  const node = cardButton('', 'do-' + action.id, press), track = document.createElement('span');
  node.className = 'conn-toggle-wrap tp-switch';
  node.setAttribute('role', 'switch');
  node.setAttribute('aria-checked', String(action.on));
  track.className = 'conn-toggle-track';
  track.setAttribute('aria-hidden', 'true');
  node.append(track, action.label);
  return node;
}

// The open Controls area. `state` is what the page keeps across redraws: {asking, reason, busy, message, failed}.
export function controlsArea({actions, state, disabled = false, loading = false, onAsk, onRun}) {
  const area = document.createElement('div');
  area.className = 'tp-controls';
  area.setAttribute('role', 'group');
  area.setAttribute('aria-label', 'Controls');
  for (const action of actions) {
    const row = document.createElement('div');
    row.className = 'tp-control';
    const asking = state.asking === action.id;
    const press = () => (action.ask ? onAsk(asking ? null : action) : onRun(action, ''));
    const node = 'on' in action ? switchButton(action, press) : cardButton(action.label, 'do-' + action.id, press);
    node.disabled = disabled || Boolean(state.busy) || Boolean(action.why);
    if (action.danger) node.className += ' btn-danger';
    if (action.ask) node.setAttribute('aria-expanded', String(asking));
    const about = document.createElement('p');
    about.textContent = action.why || action.about;
    row.append(node, about);
    area.append(row);
    if (!asking || action.why) continue;
    const box = document.createElement('form');
    box.className = 'tp-control-ask';
    const text = document.createElement('p');
    text.textContent = action.ask;
    box.append(text);
    let reason = null;
    if (action.reason) {
      const label = document.createElement('label');
      label.textContent = 'Reason, sent to its session';
      reason = document.createElement('input');
      reason.className = 'ac-input ac-input-lg';
      reason.type = 'text'; reason.required = true; reason.minLength = 3; reason.maxLength = 500;
      reason.value = state.reason ?? action.reason;
      reason.addEventListener('input', () => { state.reason = reason.value; });
      label.append(reason);
      box.append(label);
    }
    const buttons = document.createElement('div');
    buttons.className = 'tp-control-buttons';
    const yes = cardButton(action.confirm, 'yes', () => {});
    yes.type = 'submit';
    yes.disabled = disabled || Boolean(state.busy);
    if (action.danger) yes.className += ' btn-danger';
    buttons.append(yes, cardButton('Keep as it is', 'no', () => onAsk(null)));
    box.append(buttons);
    box.addEventListener('submit', event => { event.preventDefault(); onRun(action, reason ? reason.value.trim() : ''); });
    area.append(box);
  }
  if (loading || !actions.length) {
    const note = document.createElement('p');
    note.textContent = loading ? 'Reading what else is possible…' : 'Nothing to control right now.';
    area.append(note);
  }
  return area;
}
