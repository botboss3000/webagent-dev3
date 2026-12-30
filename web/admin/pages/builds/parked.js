'use strict';
// A built release that waits for its build audit before it goes live. The broker lists these as parked in the list answer,
// with its clock as now; lanes.js withAside gives each its place in its lane, and its card (builds.js) counts down to the
// deadline and offers +5 min through the admin extend-park route.
import {postAdmin} from './host-access.js';

// Minutes and seconds left, as m:ss, never below zero.
export function countdown(seconds) {
  const left = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  return Math.floor(left / 60) + ':' + String(left % 60).padStart(2, '0');
}

// What the card of a waiting release says at broker time `now`; `clock` formats a time.
export function parkedView(release, now, clock = String) {
  const until = release.park_expires_at ?? now, left = Math.max(0, until - now), from = Math.min(release.parked_at ?? now, until - 1);
  const why = String(release.reason || '').trim().replace(/\.$/, '');
  return {
    left, percent: Math.min(100, Math.max(0, (now - from) / (until - from) * 100)),
    title: left ? countdown(left) + ' left' : 'Out of time',
    text: 'It is built, and goes live by itself once its audit approves it.' + (why && !/^waiting for the (build|pre-build) audit$/i.test(why) ? ' The audit says: ' + why + '.' : '')
      + (left ? ' Without a decision by ' + clock(until) + ' it does not go live; the build is kept.' : ' It does not go live; the build is kept.'),
    extendable: release.extendable === true && left > 0,
  };
}

// "Audit now" on a finished release: the broker starts an audit of it, also while the auditors are off.
export const auditNow = jobId => postAdmin('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/audit-now', {});
export const extendPark = jobId => postAdmin('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/extend-park', {});
