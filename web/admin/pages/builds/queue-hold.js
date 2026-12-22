'use strict';
// A release that was cut off after it began to go live holds every queued release until an administrator settles it.
// The broker names it in the list answer (queue_hold); lanes.js withAside gives it back its place in its lane, and its
// card (builds.js) says what this file works out and settles it through the admin reconcile route.
import {postAdmin} from './host-access.js';

// What the card of a held release says and which way of settling it offers, or null when it holds nothing.
export function holdView(hold) {
  if (!hold || typeof hold.job_id !== 'string') return null;
  const waiting = Number.isSafeInteger(hold.waiting) ? hold.waiting : 0, serving = hold.serving === true;
  const action = serving ? 'adopt' : hold.hot ? 'mark_not_installed' : null;
  const cause = String(hold.reason || '').trim().replace(/\.$/, '');
  return {
    job_id: hold.job_id, action,
    title: serving ? 'It is the release running now' : 'It is not the release running now',
    text: 'It was cut off while going live' + (cause ? ': ' + cause : '') + '. '
      + (waiting ? waiting + (waiting === 1 ? ' build waits' : ' builds wait') + ' until this is settled.' : 'New builds wait until this is settled.')
      + (action ? '' : ' Someone with access to the server has to recover it.'),
    label: action === 'adopt' ? 'Adopt' : 'Mark not installed',
    ask: action === 'adopt' ? 'This keeps it as the live release and starts the queue again. Nothing is rebuilt or rolled back.'
      : 'This closes the release, whose files never went live, and starts the queue again. Nothing is rolled back.',
    reason: action === 'adopt' ? 'Adopted from the Builds page: its release is serving.' : 'Marked not installed from the Builds page: its assets never went live.',
  };
}

export function settleHold(view, reason) {
  return postAdmin('/api/v3/admin/builds/' + encodeURIComponent(view.job_id) + '/reconcile',
    {reconcile: view.action, reason, request_id: 'page-' + view.job_id.slice(0, 8) + '-' + Date.now().toString(36)});
}
