'use strict';

import { confirmDialog, promptDialog } from '../../../components/confirm-dialog/confirm-dialog.js';

const mib = bytes => Number.isFinite(bytes) ? (bytes / 1024 ** 2).toFixed(1) + ' MiB' : '—';
const label = value => String(value || 'waiting').replaceAll('_', ' ');
// Collapsed by default; render() replaces only the list so the open state survives polling.
function collapsible(className, heading) {
  const details = document.createElement('details');
  details.className = className + ' build-retained';
  const summary = document.createElement('summary');
  summary.className = 'build-retained-summary';
  const title = document.createElement('h3'); title.textContent = heading;
  const count = document.createElement('span'); count.className = 'build-retained-count';
  const chevron = document.createElement('span'); chevron.className = 'build-retained-chevron';
  chevron.setAttribute('aria-hidden', 'true'); chevron.textContent = '▸';
  summary.append(title, count, chevron);
  const list = document.createElement('div'); list.className = 'build-retained-list';
  details.append(summary, list);
  return {details, count, list};
}

/** Keep logical tasks visible independently of dismissible build receipt cards. */
// Builds task/resource controls; indirect Config: build-service/scheduler-defaults.json -> mode and resource thresholds via protected broker snapshot.
export function schedulerPanel() {
  const root = document.createElement('section');
  root.className = 'build-scheduler';
  root.setAttribute('aria-label', 'Source ownership and build resources');
  const summary = document.createElement('p');
  const message = document.createElement('p');
  message.setAttribute('role', 'status');
  const {details: tasks, count: taskCount, list: taskList} = collapsible('build-scheduler-tasks', 'Unfinished source tasks');
  const {details: phaseSection, count: phaseCount, list: phases} = collapsible('build-scheduler-phases', 'Measured build phases');
  root.append(summary, message, tasks, phaseSection);
  let snapshot = {}, stopped = false, busy = false, offset = 0, updateRevision = 0;
  // The page's list answer may leave the per-phase rows out (only phase_count); they are read once the
  // "Measured build phases" disclosure is opened, and again on each refresh while it stays open.
  let phaseRows = null;
  async function readPhases() {
    try { phaseRows = (await send({action: 'resources'})).phases || {}; }
    catch (error) { if (!stopped) message.textContent = error.message; }
    if (!stopped) render();
  }
  phaseSection.addEventListener('toggle', () => { if (phaseSection.open && !snapshot.resources?.phases) void readPhases(); });
  const requests = new Map();

  // Page-owned feedback uses config/ui/vibrate.json -> enabled, duration_ms.

  /** Authenticate each closed scheduler action and retain its exact retry ID on uncertain failure. */
  async function send(args) {
    const meResponse = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!meResponse.ok) throw Error('Sign in required');
    const me = await meResponse.json();
    if (!me.is_admin || stopped) throw Error('Administrator access required');
    const key = JSON.stringify(args);
    const mutable = !['reservations', 'resources', 'takeover_preview', 'create'].includes(args.action);
    const body = {...args};
    if (mutable) {
      if (!requests.has(key)) requests.set(key, crypto.randomUUID());
      body.request_id = requests.get(key);
    }
    const response = await fetch('/api/v3/admin/builds/scheduler', {
      method: 'POST', credentials: 'same-origin',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
      body: JSON.stringify(body)
    });
    const result = await response.json();
    if (!response.ok) throw Error(result.error || 'Scheduler request failed; refresh before retrying.');
    requests.delete(key);
    return result;
  }
  /** Suspend, abandon or release alone (stack_alone) one whole task by its exact key, keeping one retry ID per decision. */
  async function control(task, action, reason) {
    const meResponse = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!meResponse.ok) throw Error('Sign in required');
    const me = await meResponse.json();
    if (!me.is_admin || stopped) throw Error('Administrator access required');
    const key = JSON.stringify([task.id, action]);
    if (!requests.has(key)) requests.set(key, crypto.randomUUID());
    const response = await fetch('/api/v3/admin/builds/tasks/' + encodeURIComponent(task.label) + '/control', {
      method: 'POST', credentials: 'same-origin',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
      body: JSON.stringify({action, task_key: task.id, reason, request_id: requests.get(key)})
    });
    const result = await response.json();
    if (!response.ok) throw Error(result.error || 'Task control failed; refresh before retrying.');
    requests.delete(key);
    return result;
  }
  /** Read a task for takeover; refused while one of its jobs can still run or has unsettled effects. */
  async function takeoverPreview(task) {
    const preview = await send({action: 'takeover_preview', task_id: task.label, task_key: task.id});
    if (preview.jobs.some(j => ['queued', 'running', 'uncertain', 'needs_decision'].includes(j.status)))
      throw Error('Stop safe jobs and reconcile uncertain publication effects before takeover.');
    return preview;
  }
  /** Move a task to a new followup task of this administrator; returns the new task's ID. */
  async function takeOver(task, preview, reason) {
    const target = 'followup-' + crypto.randomUUID();
    await send({action: 'create', task_id: target, summary: 'Administrator followup for ' + task.label});
    await send(taskArgs({...task, revision: preview.task.revision, epoch: preview.task.epoch}, 'takeover',
      {target_task_id: target, reason}));
    return target;
  }
  /** Keep controls disabled during a mutation, then refresh ownership and resource revisions. */
  async function perform(action) {
    if (busy || stopped) return;
    busy = true; message.textContent = 'Applying scheduler action…'; render();
    try { await action(); if (!stopped) message.textContent = 'Saved. Updating current status…'; }
    catch (error) { if (!stopped) message.textContent = error.message; }
    finally {
      busy = false;
      if (!stopped) {
        try {
          const response = await fetch('/api/v3/admin/builds', {credentials: 'same-origin', cache: 'no-store'});
          if (response.ok) snapshot = await response.json();
          if (offset) snapshot.scheduler = await send({action: 'reservations', offset, limit: 20});
        } catch {}
        render();
      }
    }
  }
  /** Register one enabled action without granting authority from its UI state. */
  function button(parent, text, action, disabled = false) {
    const control = document.createElement('button');
    control.type = 'button'; control.className = 'btn btn-sm'; control.textContent = text; control.disabled = busy || disabled;
    control.addEventListener('click', () => { void perform(action); });
    parent.append(control); return control;
  }
  /** Render untrusted coordination metadata as text, never executable markup. */
  function paragraph(parent, text) {
    const p = document.createElement('p'); p.textContent = text; parent.append(p);
  }
  /** Bind owner actions to the visible task's exact identity, revision and epoch. */
  function taskArgs(task, action, extra = {}) {
    return {action, task_id: task.label, task_key: task.id, expected_revision: task.revision, expected_epoch: task.epoch, ...extra};
  }
  /** Show unfinished code separately from execution history and gate phase controls by state. */
  function render() {
    const ownership = snapshot.scheduler || {};
    const resources = snapshot.resources || {};
    const host = resources.host || {};
    summary.textContent = 'Scheduler: ' + (ownership.mode || 'unavailable') +
      ' · Available RAM: ' + mib(host.available) + ' · Host reserve: ' + mib(resources.reserve) +
      ' · Memory pressure: ' + (host.pressure?.memory ?? '—') + '%' +
      ' · CPU pressure: ' + (host.pressure?.cpu ?? '—') + '%';
    taskCount.textContent = String(ownership.total || 0);
    taskList.replaceChildren();
    paragraph(taskList, 'A successful build keeps its reservation until the owning agent verifies acceptance and explicitly completes the task.');
    for (const task of ownership.tasks || []) {
      const card = document.createElement('article'); card.className = 'build-card';
      const title = document.createElement('h4'); title.textContent = task.label + ' · ' + label(task.state); card.append(title);
      const owner = task.session || task.origin || 'unknown owner';
      const quiet = task.heartbeat ? Math.round((Date.now() / 1000 - task.heartbeat) / 60) : null;
      paragraph(card, 'Owner: ' + owner + (quiet == null ? '' : ' · last heartbeat ' + quiet + ' min ago'));
      paragraph(card, 'Generation ' + task.generation + ' · Revision ' + task.revision + ' · Epoch ' + task.epoch);
      const scopes = task.scopes || [];
      const files = scopes.filter(scope => scope.startsWith('path:')).map(scope => scope.slice(5));
      const areas = scopes.filter(scope => !scope.startsWith('path:'));
      paragraph(card, 'Reserved areas: ' + (areas.join(', ') || 'No source claimed'));
      if (files.length) {
        const list = document.createElement('details');
        const head = document.createElement('summary'); head.textContent = files.length + ' claimed file' + (files.length === 1 ? '' : 's');
        const body = document.createElement('ul');
        for (const file of files) { const item = document.createElement('li'); item.textContent = file; body.append(item); }
        list.append(head, body); card.append(list);
      }
      if (task.requested?.length) paragraph(card, 'Waiting for: ' + task.requested.join(', '));
      const controls = document.createElement('div'); controls.className = 'build-scheduler-controls';
      if (task.owned_by_caller) {
        button(controls, task.state === 'orphaned' ? 'Recover ownership' : 'Heartbeat',
          () => send(taskArgs(task, task.state === 'orphaned' ? 'recover' : 'heartbeat')));
        button(controls, 'Continue corrections', () => send(taskArgs(task, 'continue')), !['owned', 'validating'].includes(task.state));
        button(controls, 'Hand off', async () => {
          const target = await promptDialog({title: 'Hand off ' + task.label, label: 'Existing empty followup task ID', approveLabel: 'Hand off'});
          if (target) await send(taskArgs(task, 'handoff', {target_task_id: target}));
        }, !['owned', 'validating', 'orphaned'].includes(task.state));
        button(controls, 'Verify and complete', async () => {
          if (task.state === 'validating') { await send(taskArgs(task, 'complete')); return; }
          const jobId = await promptDialog({title: 'Verify and complete ' + task.label, text: 'Step 1 of 3', label: 'Latest synchronized release job ID', approveLabel: 'Next'});
          if (!jobId) return;
          const commit = await promptDialog({title: 'Verify and complete ' + task.label, text: 'Step 2 of 3', label: 'Exact verified release commit (40 hexadecimal characters)', approveLabel: 'Next'});
          if (!commit) return;
          const check = await promptDialog({title: 'Verify and complete ' + task.label, text: 'Step 3 of 3', label: 'Acceptance check you performed successfully', approveLabel: 'Complete'});
          if (!check) return;
          const accepted = await send(taskArgs(task, 'acceptance', {job_id: jobId, commit, acceptance: [{check, passed: true}]}));
          await send(taskArgs({...task, revision: accepted.revision, epoch: accepted.epoch}, 'complete'));
        }, !['owned', 'validating'].includes(task.state));
      } else paragraph(card, 'The owning agent completes acceptance. Administrator takeover is available after execution and effects are reconciled.');
      button(controls, 'Administrator takeover', async () => {
        const preview = await takeoverPreview(task);
        const reason = await promptDialog({title: 'Transfer ' + task.label + ' to a new followup task?', text: 'Previous writers will be fenced.', label: 'Reason for the takeover', approveLabel: 'Take over', danger: true});
        if (!reason) return;
        await takeOver(task, preview, reason);
      }, !['owned', 'validating', 'orphaned'].includes(task.state));
      // Administrator release of a whole task: suspend frees its claims and keeps its edits;
      // abandon drops the task. The broker refuses both while a job is queued or running.
      const held = scopes.length || task.requested?.length;
      for (const [text, action, question] of [
        ['Suspend (free claims)', 'suspend', {title: 'Free every claim of ' + task.label + '?', text: 'Its owner reapplies to continue. After 7 days without work its edits are deleted for good.', approveLabel: 'Suspend'}],
        ['Abandon task', 'abandon', {title: 'Abandon ' + task.label + '?', text: 'Its claims, queued requests and unfinished edits are dropped.', approveLabel: 'Abandon', danger: true}]
      ]) button(controls, text, async () => {
        const reason = await promptDialog({...question, label: 'Reason, sent to the owning chat'});
        if (!reason) return;
        await control(task, action, reason);
      }, action === 'suspend' && !held);
      card.append(controls); taskList.append(card);
    }
    const pages = document.createElement('div'); pages.className = 'build-scheduler-controls';
    button(pages, 'Previous source tasks', async () => { offset = Math.max(0, offset - 20); }, !offset);
    button(pages, 'Next source tasks', async () => { offset = ownership.next_offset; }, ownership.next_offset == null);
    paragraph(pages, 'Showing ' + (ownership.offset || 0) + '–' + ((ownership.offset || 0) + (ownership.tasks || []).length) + ' of ' + (ownership.total || 0) + ' unfinished tasks');
    taskList.append(pages);
    for (const legacy of ownership.legacy || []) paragraph(taskList, legacy.task_id + ' · Existing task needs ownership classification');
    phases.replaceChildren();
    const rows = resources.phases || phaseRows || {};
    phaseCount.textContent = String(resources.phase_count ?? Object.keys(rows).length);
    if (!resources.phases && !phaseRows && phaseSection.open) paragraph(phases, 'Reading the measured phases…');
    for (const phase of Object.values(rows)) {
      const card = document.createElement('article'); card.className = 'build-card';
      const title = document.createElement('h4'); title.textContent = label(phase.phase) + ' · ' + label(phase.state); card.append(title);
      const link = document.createElement('a'); link.href = '/app?tab=builds&job_id=' + encodeURIComponent(phase.job_id);
      link.textContent = phase.job_id; card.append(link);
      paragraph(card, 'RAM ' + mib(phase.metrics?.memory) + ' · Peak ' + mib(phase.metrics?.peak_memory) +
        ' · Swap ' + mib(phase.metrics?.swap) + ' · CPU ' + (phase.metrics?.cpu_percent ?? '—') + '%');
      paragraph(card, 'Admission estimate ' + mib(phase.estimate) + ' · Parked ' + Number(phase.paused_seconds || 0).toFixed(1) + ' s · Priority ' + (phase.priority || 0));
      if (phase.reason) paragraph(card, phase.reason);
      const controls = document.createElement('div'); controls.className = 'build-scheduler-controls';
      const args = action => ({action, job_id: phase.job_id, phase_id: phase.phase_id, expected_revision: phase.revision || 0});
      const parkable = ['compile_test', 'compile_release', 'plugin_compile'].includes(phase.phase);
      if (phase.state === 'running' && parkable) button(controls, 'Pause compiler', () => send(args('pause')));
      if (['parked', 'waiting_intervention'].includes(phase.state)) button(controls, 'Resume when safe', () => send(args('resume')));
      if (['running', 'parked', 'waiting_intervention'].includes(phase.state)) {
        button(controls, 'Lower priority', () => send({...args('priority'), priority: phase.priority - 1}), phase.priority <= -2);
        button(controls, 'Raise priority', () => send({...args('priority'), priority: phase.priority + 1}), phase.priority >= 2);
      }
      if (phase.state === 'recovery_required') button(controls, 'Reconcile stopped phase', async () => {
        if (await confirmDialog({title: 'Remove this interrupted compiler container?', text: 'Source ownership remains held.', approveLabel: 'Remove', danger: true})) await send(args('reconcile'));
      });
      card.append(controls); phases.append(card);
    }
    if (host.controller_error) paragraph(phases, host.controller_error);
  }
  return {
    root,
    // The same requests for a build card's Controls (card-controls.js).
    send, control, takeoverPreview, takeOver,
    async update(value) {
      const revision = ++updateRevision;
      if (stopped) return;
      if (offset) {
        try { value.scheduler = await send({action: 'reservations', offset, limit: 20}); }
        catch (error) { if (!stopped) message.textContent = error.message; }
      }
      if (!stopped && revision === updateRevision) {
        snapshot = value;
        render();
        if (phaseSection.open && !value.resources?.phases) void readPhases();
      }
    },
    destroy() { stopped = true; }
  };
}
