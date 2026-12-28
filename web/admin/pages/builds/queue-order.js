'use strict';
// The queue controls of a build card: move a waiting job, or send a running build back to the queue so another
// goes first. The broker decides what may move (build-service/README.md "Manual queue order"): it numbers the
// waiting jobs (`queue_place`) and says whether a running build can still go back (`bump`). A broker that sends
// neither gets no controls. The request is POST /api/v3/admin/builds/{job}/queue.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {laneOf} from './lanes.js';

export const MOVES = [
  {id: 'first', label: 'First', about: 'Move to the front of the queue', done: 'Moved to the front'},
  {id: 'up', label: 'Up', about: 'Move up one place', done: 'Moved up'},
  {id: 'down', label: 'Down', about: 'Move down one place', done: 'Moved down'},
  {id: 'last', label: 'Last', about: 'Move to the end of the queue', done: 'Moved to the end'},
];

// The waiting jobs that have a place in the queue, in the order the broker starts them.
export const queueLine = jobs => jobs.filter(job => job.status === 'queued' && Number.isInteger(job.queue_place))
  .sort((a, b) => a.queue_place - b.queue_place);

// Where one move puts a job, as the broker takes it, or null when the job is already there.
export function movePlace(move, jobId, line) {
  const at = line.findIndex(job => job.job_id === jobId), end = line.length - 1;
  if (at < 0) return null;
  if (move === 'first') return at > 0 ? {place: 'front'} : null;
  if (move === 'last') return at < end ? {place: 'back'} : null;
  if (move === 'up') return at > 0 ? {place: 'before', target_job_id: line[at - 1].job_id} : null;
  return at < end ? {place: 'after', target_job_id: line[at + 1].job_id} : null;
}

// Where a running build can go back to: right after the next build that needs its slot, or the end of the queue.
// Empty while the broker does not allow it or no such build waits, since going back would then free nothing.
export function returnPlaces(job, line) {
  if (job.status !== 'running' || !job.bump?.available) return [];
  const waiting = line.filter(other => ['full', 'broker'].includes(laneOf(other).id));
  if (!waiting.length) return [];
  return [{id: 'next', place: 'after', target_job_id: waiting[0].job_id},
    ...(line[line.length - 1] !== waiting[0] ? [{id: 'last', place: 'back'}] : [])];
}

// Sends one change to the broker as the signed-in administrator; its refusal is the error's text.
export async function sendQueue(jobId, action, place) {
  const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
  if (!identity.ok) throw Error('Sign in required');
  const me = await identity.json();
  if (!me.is_admin) throw Error('Administrator access required');
  const response = await fetch('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/queue', {
    method: 'POST', credentials: 'same-origin',
    headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
    // The broker shows the reason to every session whose job is passed or moved.
    body: JSON.stringify({action, ...place, reason: 'Changed by hand on the Builds page'})
  });
  const text = await response.text();
  let data = {};
  try { data = JSON.parse(text); } catch { /* a plain-text refusal */ }
  if (!response.ok) throw Error(data.error || data.message || text || 'The queue did not change (' + response.status + ')');
  return data;
}

// A button of the card's queue and Controls area; `key` finds it again after a redraw.
export function cardButton(text, key, onPress) {
  const node = document.createElement('button');
  node.type = 'button';
  node.className = 'btn btn-sm';
  node.textContent = text;
  node.dataset.queue = key;
  node.addEventListener('click', event => { requestTouchVibration(event); onPress(); });
  return node;
}

// The queue buttons of one card and its Controls button (`more`: {open, area, onToggle}, or null), or null when nothing can change. `state` is what the page keeps for this job across
// redraws: {busy, asking, message, failed}. `nameOf` names a job; `minutes` is the time a return would lose;
// `lead` is the one thing this card asks for, first in the row: {label, key, tone, onPress}.
export function queueControls({job, line, state = {}, disabled = false, more = null, nameOf, minutes, onMove, onReturn, lead = null, onAsk}) {
  const root = document.createElement('div');
  root.className = 'tp-queue';
  root.setAttribute('role', 'group');
  root.setAttribute('aria-label', 'Queue and controls');
  const bar = document.createElement('div');
  bar.className = 'tp-queue-bar';
  let question = [];
  const off = disabled || Boolean(state.busy);
  if (lead) {
    const node = cardButton(lead.label, lead.key, lead.onPress);
    if (lead.tone) node.className += ' btn-danger';
    node.disabled = off;
    bar.append(node);
  }
  if (job.status === 'queued' && line.length > 1 && line.some(other => other.job_id === job.job_id)) {
    for (const move of MOVES) {
      const place = movePlace(move.id, job.job_id, line);
      const node = cardButton(move.label, move.id, () => onMove(move, place));
      node.setAttribute('aria-label', move.about);
      node.title = move.about;
      node.disabled = off || !place;
      bar.append(node);
    }
    bar.classList.add('tp-moves');
  } else if (job.bump?.requested) {
    const note = document.createElement('p');
    note.textContent = 'Going back to the queue at its next step.';
    root.append(note);
  } else {
    const places = returnPlaces(job, line);
    if (places.length) {
      const ask = cardButton('Send back to the queue', 'ask', () => onAsk(!state.asking));
      ask.setAttribute('aria-expanded', String(Boolean(state.asking)));
      ask.disabled = off;
      bar.append(ask);
      if (state.asking) {
        const note = document.createElement('p');
        note.textContent = 'This build stops and loses its ' + minutes + ' min of work. It starts again when its turn comes.';
        const row = document.createElement('div');
        row.className = 'tp-returns';
        for (const place of places) {
          const next = line.find(other => other.job_id === place.target_job_id);
          const node = cardButton(next ? 'Stop and let “' + nameOf(next) + '” go first' : 'Stop and go to the end of the queue', place.id,
            () => onReturn({place: place.place, ...(next ? {target_job_id: next.job_id} : {})}));
          node.disabled = off;
          row.append(node);
        }
        row.append(cardButton('Keep building', 'keep', () => onAsk(false)));
        question = [note, row];
      }
    }
  }
  if (more) {
    const node = cardButton('Controls', 'controls', more.onToggle);
    node.setAttribute('aria-expanded', String(more.open));
    bar.append(node);
  }
  if (bar.childNodes.length) root.append(bar);
  root.append(...question);
  if (more?.area) root.append(more.area);
  if (state.message) {
    const note = document.createElement('p');
    note.className = 'tp-queue-note';
    note.setAttribute('role', 'status');
    if (state.failed) note.dataset.tone = 'danger';
    note.textContent = state.message;
    root.append(note);
  }
  return root.childNodes.length ? root : null;
}
