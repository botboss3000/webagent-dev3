'use strict';
// The Waiting releases panel: built releases parked until their build audit decides. The broker's
// dashboard reply carries them as parked (with its clock as now); each row counts down to expiry and
// offers +5 min through the admin extend-park route.

// Minutes and seconds left, as m:ss, never below zero.
export function countdown(seconds) {
  const left = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  return Math.floor(left / 60) + ':' + String(left % 60).padStart(2, '0');
}

// One row's text for a parked release at broker time `now`.
export function parkedView(release, now) {
  const left = (release.park_expires_at ?? now) - now;
  return {
    job_id: release.job_id,
    title: (release.summary || release.task_id || 'Release') + ' (job ' + release.job_id.slice(0, 8) + ')',
    reason: release.reason || 'Waiting for the build audit',
    left: left > 0 ? 'Expires in ' + countdown(left) : 'Expiring now',
    extendable: release.extendable === true && left > 0,
  };
}

// The panel element and its update(snapshot); rows are patched by job, and a timer ticks the countdown.
export function parkedPanel(reload = () => {}) {
  const root = document.createElement('section');
  root.className = 'build-parked';
  root.hidden = true;
  const heading = document.createElement('h3');
  heading.textContent = 'Waiting releases';
  const list = document.createElement('ul');
  const result = document.createElement('p');
  result.setAttribute('role', 'status');
  root.append(heading, list, result);
  const rows = new Map();
  let releases = [];
  let skew = 0;
  let timer = null;

  async function extend(jobId, button) {
    button.disabled = true; result.textContent = 'Adding 5 minutes…';
    try {
      const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
      if (!identity.ok) throw Error('Sign in required');
      const me = await identity.json();
      const response = await fetch('/api/v3/admin/builds/' + encodeURIComponent(jobId) + '/extend-park', {
        method: 'POST', credentials: 'same-origin', headers: {'x-csrf-token': me.csrf_token}});
      const text = await response.text();
      if (!response.ok) throw Error(text || '+5 min refused (' + response.status + ')');
      result.textContent = 'Added 5 minutes.';
    } catch (error) {
      result.textContent = error.message;
    } finally {
      button.disabled = false; reload();
    }
  }

  function row(jobId) {
    const item = document.createElement('li');
    const title = document.createElement('strong');
    const reason = document.createElement('span');
    const left = document.createElement('span');
    left.className = 'build-parked-left';
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = '+5 min';
    button.addEventListener('click', () => extend(jobId, button));
    item.append(title, reason, left, button);
    return {item, title, reason, left, button};
  }

  function tick() {
    const now = Date.now() / 1000 + skew;
    for (const release of releases) {
      const view = parkedView(release, now);
      const parts = rows.get(view.job_id);
      parts.title.textContent = view.title;
      parts.reason.textContent = view.reason;
      parts.left.textContent = view.left;
      parts.button.hidden = !view.extendable;
    }
  }

  function update(snapshot) {
    releases = Array.isArray(snapshot?.parked) ? snapshot.parked.filter(r => typeof r?.job_id === 'string') : [];
    if (Number.isFinite(snapshot?.now)) skew = snapshot.now - Date.now() / 1000;
    const keep = new Set(releases.map(r => r.job_id));
    for (const [id, parts] of rows) if (!keep.has(id)) { parts.item.remove(); rows.delete(id); }
    for (const release of releases) {
      if (!rows.has(release.job_id)) { const parts = row(release.job_id); rows.set(release.job_id, parts); list.append(parts.item); }
    }
    root.hidden = releases.length === 0;
    if (releases.length && !timer) timer = setInterval(tick, 1000);
    if (!releases.length && timer) { clearInterval(timer); timer = null; }
    tick();
  }
  return {root, update};
}
