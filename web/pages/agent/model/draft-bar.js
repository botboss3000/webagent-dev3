'use strict';
// The agent Model page's draft bar: draft and published revisions, Publish, Discard draft and
// every problem that blocks Publish. Edits on the page save to the shared draft as they are
// made; chats keep the published setup until Publish.
import { requestTouchVibration } from '../../../ui-components/shared/vibrate/vibrate.js';

/** Mounts the bar card; `onChanged` runs after Publish or Discard replaced the page's setup. */
export function mountDraftBar(host, draft, {onChanged}) {
  const el = document.createElement('section');
  el.className = 'card model-draft-bar';
  el.setAttribute('aria-label', 'Model draft');
  const row = document.createElement('div'); row.className = 'model-draft-row';
  const status = document.createElement('span'); status.className = 'model-draft-status'; status.setAttribute('role', 'status');
  const publish = document.createElement('button'); publish.type = 'button'; publish.className = 'ac-btn ac-btn-primary model-draft-btn'; publish.textContent = 'Publish';
  const discard = document.createElement('button'); discard.type = 'button'; discard.className = 'ac-btn ac-btn-ghost model-draft-btn model-draft-discard'; discard.textContent = 'Discard draft';
  row.append(status, publish, discard);
  const hint = document.createElement('p'); hint.className = 'card-hint';
  hint.textContent = 'Changes on this page form one draft shared by this agent’s managers. Chats keep the published models and settings until you publish. API keys, connections and bridge pairing save at once.';
  const problems = document.createElement('div'); problems.className = 'model-draft-problems'; problems.hidden = true;
  const result = document.createElement('p'); result.className = 'model-draft-result'; result.setAttribute('aria-live', 'polite');
  el.append(row, hint, problems, result);
  host.append(el);
  let busy = false;
  let armTimer = null;

  // Discard asks twice: the first press arms it for four seconds.
  const disarm = () => { clearTimeout(armTimer); delete discard.dataset.armed; discard.textContent = 'Discard draft'; discard.classList.remove('warning'); };

  function update() {
    const view = draft.view();
    if (!view) return;
    const stored = view.revision > 0;
    status.textContent = (stored ? 'Draft ' + view.revision : 'No draft')
      + (view.unpublished ? ' · unpublished changes' : stored ? ' · same as published' : '')
      + ' · Published ' + view.published_revision;
    status.className = 'model-draft-status' + (view.stale ? ' is-error' : view.unpublished ? ' is-unpublished' : ' is-published');
    publish.disabled = busy || !view.can_publish;
    discard.disabled = busy || !stored;
    if (!stored) disarm();
    const messages = [];
    if (view.stale) messages.push('The published models changed since this draft started. Discard it and start again.');
    for (const problem of view.problems || []) messages.push(problem.message);
    problems.replaceChildren();
    problems.hidden = !messages.length;
    if (messages.length) {
      const lead = document.createElement('p'); lead.className = 'model-draft-problems-lead';
      lead.textContent = view.unpublished || view.stale ? 'Publish is blocked until these are fixed:' : 'The published setup has these problems:';
      const list = document.createElement('ul');
      for (const message of messages) { const item = document.createElement('li'); item.textContent = message; list.append(item); }
      problems.append(lead, list);
    }
  }

  async function act(work, done) {
    if (busy) return;
    busy = true; result.textContent = ''; update();
    try { await work(); result.textContent = done; await onChanged(); }
    catch (error) { result.textContent = error.message || 'Request failed'; }
    finally { busy = false; update(); }
  }
  publish.addEventListener('click', (event) => {
    requestTouchVibration(event);
    act(() => draft.publish(), 'Published. Each chat uses it from its next model call.');
  });
  discard.addEventListener('click', (event) => {
    requestTouchVibration(event);
    if (!discard.dataset.armed) {
      discard.dataset.armed = '1'; discard.textContent = 'Confirm discard'; discard.classList.add('warning');
      armTimer = setTimeout(disarm, 4000);
      return;
    }
    disarm();
    act(() => draft.discard(), 'Draft discarded. The page shows the published setup.');
  });
  update();
  return {update, destroy: () => clearTimeout(armTimer)};
}
