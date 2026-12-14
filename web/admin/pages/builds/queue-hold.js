'use strict';
// The release-queue hold banner: an uncertain release that started effects stops every queued job
// until an administrator adopts it or marks it not installed. The broker's dashboard reply carries
// the hold as queue_hold; this banner names it and reconciles it through the admin reconcile route.

const when = value => Number.isFinite(value) ? new Date(value * 1000).toLocaleString() : 'an unknown time';

// What the banner says and which reconcile it offers for one hold (null when nothing holds the queue).
export function holdView(hold) {
  if (!hold || typeof hold.job_id !== 'string') return null;
  const waiting = Number.isSafeInteger(hold.waiting) ? hold.waiting : 0;
  const headline = 'Release queue held: ' + waiting + (waiting === 1 ? ' job is' : ' jobs are') + ' waiting.';
  const detail = 'Job ' + hold.job_id.slice(0, 8) + ' (' + (hold.operation || 'release') + ', task ' + (hold.task_id || '—')
    + (hold.session ? ', session “' + hold.session + '”' : '') + ') ended uncertain at ' + when(hold.finished_at)
    + (hold.reason ? ': ' + hold.reason : '.');
  const serving = hold.serving === true;
  const action = serving ? 'adopt' : hold.hot ? 'mark_not_installed' : null;
  const check = serving ? '✔ Its release is the one running now.'
    : '✘ Its release is not the one running now.';
  const advice = action === 'adopt'
    ? 'Adopt accepts it and promotes its checked source. Nothing is rebuilt or rolled back.'
    : action === 'mark_not_installed'
      ? 'Mark not installed closes this UI release, whose assets never went live. Nothing is rolled back.'
      : 'A backend release that is not serving needs the local operator to recover it.';
  const label = action === 'adopt' ? 'Adopt' : 'Mark not installed';
  const reason = action === 'adopt' ? 'Adopted from the Builds page: its release is serving.'
    : 'Marked not installed from the Builds page: its assets never went live.';
  return {job_id: hold.job_id, headline, detail, check, serving, action, advice, label, reason};
}

// The banner element and its update(snapshot); its form survives the page's polling redraws.
export function queueHoldBanner(reload = () => {}) {
  const root = document.createElement('section');
  root.className = 'build-hold';
  root.setAttribute('role', 'alert');
  root.hidden = true;
  const headline = document.createElement('h3');
  const detail = document.createElement('p');
  const check = document.createElement('p');
  const advice = document.createElement('p');
  advice.className = 'build-hold-advice';
  const start = document.createElement('button');
  start.type = 'button';
  const form = document.createElement('form');
  form.className = 'build-hold-confirm';
  form.hidden = true;
  const label = document.createElement('label');
  label.textContent = 'Reason (kept on the release and shown to its session)';
  const reason = document.createElement('input');
  reason.type = 'text';
  reason.minLength = 3;
  reason.maxLength = 500;
  reason.required = true;
  label.append(reason);
  const confirm = document.createElement('button');
  confirm.type = 'submit';
  const cancel = document.createElement('button');
  cancel.type = 'button';
  cancel.textContent = 'Cancel';
  const buttons = document.createElement('div');
  buttons.className = 'build-hold-buttons';
  buttons.append(confirm, cancel);
  form.append(label, buttons);
  const result = document.createElement('p');
  result.setAttribute('role', 'status');
  result.className = 'build-hold-result';
  root.append(headline, detail, check, advice, start, form, result);
  let view = null;
  let busy = false;

  start.addEventListener('click', () => {
    if (!view?.action) return;
    form.hidden = false; start.hidden = true; result.textContent = '';
    reason.value = view.reason; reason.focus();
  });
  cancel.addEventListener('click', () => { form.hidden = true; start.hidden = !view?.action; });
  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (busy || !view?.action) return;
    busy = true; confirm.disabled = true; result.textContent = 'Reconciling…';
    try {
      const identity = await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
      if (!identity.ok) throw Error('Sign in required');
      const me = await identity.json();
      if (!me.is_admin) throw Error('Administrator access required');
      const response = await fetch('/api/v3/admin/builds/' + encodeURIComponent(view.job_id) + '/reconcile', {
        method: 'POST', credentials: 'same-origin',
        headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
        body: JSON.stringify({reconcile: view.action, reason: reason.value.trim(),
          request_id: 'page-' + view.job_id.slice(0, 8) + '-' + Date.now().toString(36)})
      });
      const text = await response.text();
      if (!response.ok) throw Error(text || 'Reconcile refused (' + response.status + ')');
      form.hidden = true;
      result.textContent = 'Reconciled. The queue starts again.';
    } catch (error) {
      result.textContent = error.message;
    } finally {
      busy = false; confirm.disabled = false; reload();
    }
  });

  function update(snapshot) {
    const next = holdView(snapshot?.queue_hold);
    const changed = next?.job_id !== view?.job_id;
    view = next;
    root.hidden = !view;
    if (!view) { form.hidden = true; return; }
    headline.textContent = view.headline;
    detail.textContent = view.detail;
    check.textContent = view.check;
    advice.textContent = view.advice;
    start.textContent = view.label + '…';
    confirm.textContent = view.label;
    if (changed) { form.hidden = true; result.textContent = ''; }
    start.hidden = !view.action || !form.hidden;
  }
  return {root, update};
}
