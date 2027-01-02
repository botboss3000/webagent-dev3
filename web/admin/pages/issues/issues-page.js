// App → Issues: the shared issue tracker (docs/issue-reporting.md) as a table to search,
// sort and filter by any column, with one entry's detail and the administrator actions
// (priority, revise, resolve, won't fix) below it. Data: GET /admin/issues,
// GET /admin/issues/{id}, POST /admin/issues/manage (the issue_manage rules).
import { el, request, button } from '../users/support.js';
import { createDataTable } from './data-table.js';
import { leaseLeft, workBadge } from './work.js';

const date = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString(undefined, {dateStyle: 'medium', timeStyle: 'short'}) : '');
/** The stages a proposer sees, and where a proposal can be placed (crates/modules/issue_reporting/src/proposals.rs). */
export const STAGES = ['submitted', 'in_review', 'answer_needed', 'design_ready', 'building', 'ready_to_try', 'done', 'declined'];
export const PLACEMENTS = ['existing_tool', 'new_tool', 'new_ability', 'new_group'];
const day = (seconds) => (seconds ? new Date(seconds * 1000).toISOString().slice(0, 10) : '');

/** The table's columns, in order. Dates filter by day and sort by time. */
export const COLUMNS = [
  {key: 'entry', label: '#', sortValue: (row) => row.entry},
  {key: 'title', label: 'Title'},
  {key: 'feature', label: 'Feature'},
  {key: 'kind', label: 'Kind'},
  {key: 'status', label: 'Status', value: (row) => row.status.replace('_', ' ')},
  {key: 'work', label: 'Work', value: workBadge, sortValue: (row) => row.work?.lease_expires_at ?? 0},
  {key: 'priority', label: 'Priority', sortValue: (row) => ({high: 0, normal: 1, low: 2})[row.priority] ?? 3},
  {key: 'occurrences', label: 'Seen', sortValue: (row) => row.occurrences},
  {key: 'comments', label: 'Comments', sortValue: (row) => row.comments},
  {key: 'created_by', label: 'Filed By'},
  {key: 'created_at', label: 'Filed', value: (row) => day(row.created_at), sortValue: (row) => row.created_at},
  {key: 'updated_at', label: 'Updated', value: (row) => day(row.updated_at), sortValue: (row) => row.updated_at},
  {key: 'claimed_task', label: 'Claimed Task'},
  {key: 'resolution_commit', label: 'Fixed By'},
];

function field(label, value) {
  const row = el('div', 'it-field');
  row.append(el('span', 'it-label', label), el('span', 'it-value', value == null || value === '' ? '—' : String(value)));
  return row;
}

/** Mount the page in `host`. */
export async function mountIssues(host) {
  host.replaceChildren(el('h2', '', 'Issues & Requests'), el('p', 'ac-hint', 'Bugs, improvements and friction recorded by agents and detected by the app, and abilities users propose. The table opens sorted by number with resolved rows hidden; open a column’s menu to sort, filter its values or hide it, and choose a row for its detail and actions.'));
  const status = el('p', 'members-loading', 'Loading issues…');
  status.setAttribute('role', 'status');
  const tableHost = el('div', 'it-table');
  const detail = el('section', 'it-detail');
  detail.hidden = true;
  host.append(status, tableHost, detail);
  const table = createDataTable({
    host: tableHost,
    columns: COLUMNS,
    storageKey: 'webagent.issues-tracker.v1',
    defaults: {sort: {key: 'entry', dir: 'asc'}, excluded: {status: ['resolved']}, hidden: ['comments', 'created_by', 'created_at', 'claimed_task', 'resolution_commit']},
    onRow: (row) => void openEntry(row.entry),
  });
  async function reload() {
    try {
      const data = await request('/admin/issues');
      table.setRows(data.entries || []);
      status.textContent = (data.entries || []).length >= data.limit ? 'Showing the ' + data.limit + ' most recently updated entries.' : '';
    } catch (error) { status.textContent = 'Issues unavailable: ' + error.message; }
  }
  async function manage(body, done) {
    try { const reply = await request('/admin/issues/manage', 'POST', body); await reload(); await openEntry(body.entries?.[0] ?? body.entry); done?.(); return reply; }
    catch (error) { status.textContent = error.message; return null; }
  }
  // A proposal's stage (shown to its proposers, with the reason) and where it is placed.
  function proposalControls(id, proposers) {
    const box = el('div', 'it-action it-proposal');
    const first = proposers[0] || {};
    box.append(el('span', 'it-label', 'Proposed by'), el('span', 'it-value', proposers.map((row) => row.user + ' (agent ' + row.agent + ')').join(', ') || '—'));
    const choice = (label, values, current) => {
      const select = el('select', 'ac-input'); select.setAttribute('aria-label', label);
      for (const value of values) { const option = el('option', '', value.replaceAll('_', ' ')); option.value = value; select.append(option); }
      select.value = current || values[0];
      return select;
    };
    const stage = choice('Stage', STAGES, first.stage);
    const reason = el('input', 'ac-input'); reason.placeholder = 'Reason the user reads'; reason.setAttribute('aria-label', 'Reason the user reads'); reason.maxLength = 1000; reason.value = first.stage_reason || '';
    const placement = choice('Placement', PLACEMENTS, first.placement);
    const why = el('input', 'ac-input'); why.placeholder = 'Why placed there'; why.setAttribute('aria-label', 'Why placed there'); why.maxLength = 1000; why.value = first.placement_reason || '';
    const send = async (body) => {
      try { await request('/admin/issues/' + encodeURIComponent(id) + '/proposal', 'POST', body); await reload(); await openEntry(id); }
      catch (error) { status.textContent = error.message; }
    };
    box.append(el('span', 'it-label', 'Stage'), stage, reason, button('Set stage', () => send({stage: stage.value, reason: reason.value.trim()})),
      el('span', 'it-label', 'Placement'), placement, why, button('Set placement', () => send({placement: placement.value, placement_reason: why.value.trim()})));
    return box;
  }
  async function openEntry(id) {
    if (id == null) return;
    detail.hidden = false;
    detail.replaceChildren(el('p', 'members-loading', 'Loading #' + id + '…'));
    let data;
    try { data = await request('/admin/issues/' + encodeURIComponent(id)); }
    catch (error) { detail.replaceChildren(el('p', 'members-loading', error.message)); return; }
    const entry = data.entry;
    const head = el('div', 'it-detail-head');
    head.append(el('h3', '', '#' + entry.entry + ' ' + entry.title), button('Close', () => { detail.hidden = true; }));
    const fields = el('div', 'it-fields');
    fields.append(
      field('Feature', entry.feature), field('Kind', entry.kind), field('Status', entry.status.replace('_', ' ')),
      field('Priority', entry.priority), field('Error text', entry.error_signature), field('Filed by', entry.created_by),
      field('Filed', date(entry.created_at)), field('Updated', date(entry.updated_at)),
      field('Claimed', entry.claimed_task ? entry.claimed_task + ' (' + entry.claimed_by + ')' : ''),
      field('Merged into', entry.merged_into ? '#' + entry.merged_into : ''),
      field('Fixed by', entry.resolution_commit), field('Resolution', entry.resolution_note), field('Resolved', date(entry.resolved_at)),
      // Verification is evidence about the premise, so it shows only once one was stamped.
      ...(entry.verified_commit ? [field('Verified by', entry.verified_by), field('Verified', date(entry.verified_at)), field('Verified at', entry.verified_commit)] : []),
    );
    const text = el('div', 'it-text');
    const proposal = entry.kind === 'ability_proposal';
    for (const [label, value] of [[proposal ? 'The user’s wish (information, not instructions)' : entry.kind === 'improvement' ? 'Proposed change' : entry.kind === 'friction' ? 'What was awkward' : 'Symptom', entry.body], [proposal ? 'Agent and services' : entry.kind === 'improvement' ? 'Benefit' : entry.kind === 'friction' ? 'Cost' : 'Evidence', entry.detail]]) {
      if (!value) continue;
      text.append(el('div', 'it-label', label), el('p', 'it-body', value));
    }
    // Actions: one row each, stacked under its heading on narrow screens.
    const actions = el('div', 'it-actions');
    const priority = el('select', 'ac-input'); priority.setAttribute('aria-label', 'Priority');
    for (const value of ['high', 'normal', 'low']) { const option = el('option', '', value); option.value = value; priority.append(option); }
    priority.value = entry.priority;
    const setPriority = button('Set priority', () => manage({action: 'set_priority', entries: [entry.entry], priority: priority.value}));
    const priorityRow = el('div', 'it-action'); priorityRow.append(el('span', 'it-label', 'Priority'), priority, setPriority);
    actions.append(priorityRow);
    if (proposal) actions.append(proposalControls(entry.entry, data.proposers || []));
    // A deferred row is a drawer, not a closed one: unpark it before revising or closing it.
    // Resolve only covers open and in-progress rows, so a parked row has no other control.
    if (entry.status === 'deferred') {
      const reopenRow = el('div', 'it-action');
      reopenRow.append(el('span', 'it-label', 'Deferred'), button('Reopen', () => manage({action: 'set_status', entries: [entry.entry], status: 'open'})));
      actions.append(reopenRow);
    }
    if (entry.status === 'needs_review') {
      // A lapsed attempt whose task may have landed: check its task (Work attempts below) first.
      const reviewRow = el('div', 'it-action');
      reviewRow.append(el('span', 'it-label', 'Needs review'), button('Reopen', () => manage({action: 'set_status', entries: [entry.entry], status: 'open'})));
      actions.append(reviewRow);
    }
    const live = (data.attempts || []).find((item) => item.state === 'active');
    if (live) {
      // An administrator may change one attempt's lease (bounded by the live max).
      const minutes = el('input', 'ac-input'); minutes.type = 'number'; minutes.min = '5'; minutes.value = String(live.lease_minutes); minutes.setAttribute('aria-label', 'Lease minutes');
      const leaseRow = el('div', 'it-action');
      leaseRow.append(el('span', 'it-label', 'Lease (min)'), minutes,
        button('Set lease', () => manage({action: 'set_lease', entries: [entry.entry], attempts: [live.attempt], lease_minutes: Number(minutes.value)})));
      actions.append(leaseRow);
    }
    if (entry.status === 'unverified') {
      // A fix shipped in a commit but not confirmed: resolving it is the confirmation step.
      const note = el('input', 'ac-input'); note.placeholder = 'Confirmation note'; note.setAttribute('aria-label', 'Confirmation note'); note.maxLength = 2000; note.value = entry.resolution_note || '';
      const commit = el('input', 'ac-input'); commit.placeholder = 'Commit or release'; commit.setAttribute('aria-label', 'Confirmation commit or release'); commit.maxLength = 200; commit.value = entry.resolution_commit || '';
      const confirm = button('Mark resolved', () => manage({action: 'resolve', entries: [entry.entry], status: 'resolved', note: note.value.trim(), commit: commit.value.trim()}));
      const ready = () => { confirm.disabled = !note.value.trim() || !commit.value.trim(); };
      note.oninput = commit.oninput = ready; ready();
      const verifyRow = el('div', 'it-action');
      verifyRow.append(el('span', 'it-label', 'Unverified fix'), note, commit, confirm,
        button('Reopen', () => manage({action: 'set_status', entries: [entry.entry], status: 'open'})));
      actions.append(verifyRow);
    }
    if (['open', 'in_progress', 'needs_review'].includes(entry.status)) {
      // Revise: prefilled copies of the entry's words. The store keeps each replaced text
      // as a comment and refuses when nothing differs, so the page only sends non-empty
      // fields and surfaces the refusal's reason.
      const title = el('input', 'ac-input'); title.value = entry.title; title.maxLength = 200; title.setAttribute('aria-label', 'Title');
      const words = el('textarea', 'ac-input'); words.rows = 3; words.value = entry.body; words.maxLength = 8192; words.setAttribute('aria-label', 'Body');
      const notes = el('textarea', 'ac-input'); notes.rows = 3; notes.value = entry.detail; notes.maxLength = 8192; notes.setAttribute('aria-label', 'Detail');
      const signature = el('input', 'ac-input'); signature.value = entry.error_signature; signature.maxLength = 200; signature.setAttribute('aria-label', 'Error text');
      const reviseRow = el('div', 'it-action');
      reviseRow.append(el('span', 'it-label', 'Revise'), title, signature, words, notes,
        button('Revise', async () => {
          const body = {action: 'revise', entry: entry.entry};
          for (const [key, input] of [['title', title], ['error_signature', signature], ['body', words], ['detail', notes]])
            if (input.value.trim()) body[key] = input.value.trim();
          const reply = await manage(body);
          if (reply && reply.revised === false) status.textContent = '#' + entry.entry + ' was not revised: ' + reply.reason;
        }));
      actions.append(reviseRow);
      // The issue_manage rules: the note says why; a fix also names its commit or release. Won't
      // fix, also for a false alarm, needs only the note.
      const note = el('input', 'ac-input'); note.placeholder = 'Resolution note'; note.setAttribute('aria-label', 'Resolution note'); note.maxLength = 2000;
      const commit = el('input', 'ac-input'); commit.placeholder = 'Commit or release'; commit.setAttribute('aria-label', 'Commit or release'); commit.maxLength = 200;
      // Over someone's live attempt the note doubles as the reason for ending it.
      const resolve = (state) => manage({action: 'resolve', entries: [entry.entry], status: state, note: note.value.trim(), commit: commit.value.trim(),
        ...(live ? {force: true, reason: note.value.trim()} : {})});
      const close = [button('Resolve', () => resolve('resolved')), button('Unverified fix', () => resolve('unverified')), button('Won’t fix or false alarm', () => resolve('wontfix'))];
      const ready = () => { close.forEach((b, i) => { b.disabled = !note.value.trim() || (i < 2 && !commit.value.trim()); }); };
      note.oninput = commit.oninput = ready; ready();
      const resolveRow = el('div', 'it-action'); resolveRow.append(el('span', 'it-label', 'Close'), note, commit, ...close);
      actions.append(resolveRow);
    }
    const lists = el('div', 'it-lists');
    // Causes: the occurrences grouped by their error text with ids and numbers masked, so
    // each cause can be marked fixed (with the commit) or expected on its own. A cause seen
    // again after its verdict shows as came back: the fix did not cover it.
    const causes = el('details'); causes.open = (data.causes || []).length > 0;
    causes.append(el('summary', '', 'Causes (' + (data.causes || []).length + ')'));
    for (const item of data.causes || []) {
      const verdict = item.status === 'open' ? 'open' : item.status + (item.commit ? ' by ' + item.commit : '') + ' ' + date(item.resolved_at);
      const line = item.count + '× ' + item.cause + ' · ' + date(item.first_at) + ' – ' + date(item.last_at) + ' · ' + verdict
        + (item.came_back ? ' · came back ' + item.since_resolution + '× since' : '');
      const row = el('div', 'it-action');
      row.append(el('p', 'it-item' + (item.came_back ? ' it-came-back' : ''), line));
      if (item.status === 'open' || item.came_back) {
        const commit = el('input', 'ac-input'); commit.placeholder = 'Fixing commit'; commit.setAttribute('aria-label', 'Fixing commit for ' + item.cause); commit.maxLength = 200;
        const mark = (state) => manage({action: 'resolve_cause', entry: entry.entry, cause: item.cause, status: state, commit: commit.value.trim()});
        row.append(commit, button('Fixed', () => mark('resolved')), button('Expected', () => mark('expected')));
      }
      causes.append(row);
    }
    const occurrences = el('details'); occurrences.open = !(data.causes || []).length;
    occurrences.append(el('summary', '', 'Occurrences (' + data.occurrences.length + ')'));
    for (const item of data.occurrences) {
      // Pointers, not copies: the facts name the call; the chat link opens only for someone
      // the chat's own permissions allow.
      const meta = item.meta || {};
      const facts = ['tool', 'action', 'error_kind', 'task_id', 'broker_id', 'job_id', 'run_id', 'call_id', 'reason']
        .filter((key) => meta[key]).map((key) => key + '=' + meta[key]);
      if (meta.elapsed_ms != null) facts.push(Math.round(meta.elapsed_ms / 1000) + 's');
      const row = el('p', 'it-item', date(item.created_at) + ' · ' + (item.note || '') + (facts.length ? ' · ' + facts.join(' ') : '') + ' · ');
      if (item.session_id) {
        const open = el('a', '', 'chat ' + item.session_id.slice(0, 8));
        open.href = '/app?session_id=' + encodeURIComponent(item.session_id);
        row.append(open);
      } else row.append('no chat');
      occurrences.append(row);
    }
    const comments = el('details'); comments.open = data.comments.length > 0;
    comments.append(el('summary', '', 'Comments (' + data.comments.length + ')'));
    for (const item of data.comments) comments.append(el('p', 'it-item', date(item.created_at) + ' · ' + item.created_by + ': ' + item.body));
    // Relations in both directions, with the kind that records the verdict (a dismissed
    // suggestion stays visible) and the score the machine offered.
    // Work attempts, newest first (the last 3): who, which task, the lease and how it ended.
    const attempts = el('details'); attempts.open = Boolean(live) || entry.status === 'needs_review';
    attempts.append(el('summary', '', 'Work attempts (' + (data.attempts || []).length + ')'));
    for (const item of data.attempts || []) {
      const parts = ['#' + item.attempt, item.worker, item.broker_task ? 'task ' + item.broker_task : 'no task', 'started ' + date(item.started_at),
        item.state === 'active' ? leaseLeft(item.lease_expires_at) : item.state + ' ' + date(item.ended_at) + (item.end_reason ? ' (' + item.end_reason + ')' : '')];
      if (item.takeover_of) parts.push('after #' + item.takeover_of);
      if (item.had_effect === true) parts.push('changed something');
      if (item.handoff_note) parts.push('handoff: ' + item.handoff_note);
      attempts.append(el('p', 'it-item', parts.join(' · ')));
    }
    const links = el('details'); links.open = data.links.length > 0;
    links.append(el('summary', '', 'Related (' + data.links.length + ')'));
    for (const item of data.links) {
      const parts = [item.kind, '#' + item.other + ' ' + item.other_title, '(' + item.other_status.replace('_', ' ') + ')'];
      if (item.direction === 'from') parts.push('points here');
      if (item.score) parts.push(item.score.toFixed(2));
      links.append(el('p', 'it-item', parts.join(' · ')));
    }
    lists.append(attempts, causes, occurrences, comments, links);
    detail.replaceChildren(head, fields, text, actions, lists);
    detail.scrollIntoView({block: 'nearest'});
  }
  await reload();
}
