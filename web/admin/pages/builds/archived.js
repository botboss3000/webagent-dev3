// Archived tasks (#398): stale broker tasks whose edits the broker saved before closing them (dashboard `archived_tasks`,
// the last 14 days). Restore asks first, opens the archive again as a new task through the administrator route, then
// shows the sentence that hands it to a chat. A raw archive ("restore by hand") shows its folder and has no button.
import {cardButton} from './queue-order.js';

// The session name a task's summary carries ("[origin=…; session=Name; …]"), or ''.
export function sessionOf(summary) {
  return /session=([^;\]]+)/.exec(String(summary || ''))?.[1]?.trim() || '';
}

// The summary without its provenance tail.
function plainSummary(summary) {
  return String(summary || '').replace(/\s*\[origin=[^\]]*\]\s*$/, '');
}

// The sentence an owner pastes into a chat to continue a restored task.
export const handOver = task => 'Take over broker task ' + task + ' and continue it.';

export const askText = task => 'Restore ' + task + '? It opens again with its saved edits. To continue it, paste the copied text into a ' +
  'chat that can edit the app. If no chat takes it over within 7 days, it is archived again.';

// Copy that also works where the Clipboard API is missing or refused (phones over plain contexts): the sentence stays
// selectable on the page either way.
async function copyText(text, node) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const range = document.createRange();
    range.selectNodeContents(node);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    try { return document.execCommand('copy'); } catch { return false; }
  }
}

// `restore(id)` resolves to the broker's answer or throws with a message; `refresh()` reads the page again.
export function archivedSection({restore, refresh}) {
  const root = document.createElement('details');
  root.className = 'build-retained build-archived';
  root.setAttribute('aria-label', 'Archived tasks');
  const summary = document.createElement('summary');
  summary.className = 'build-retained-summary';
  const title = document.createElement('h3');
  title.textContent = 'Archived tasks';
  const count = document.createElement('span');
  count.className = 'build-retained-count';
  const chevron = document.createElement('span');
  chevron.className = 'build-retained-chevron';
  chevron.setAttribute('aria-hidden', 'true');
  chevron.textContent = '▸';
  summary.append(title, count, chevron);
  const list = document.createElement('div');
  list.className = 'build-retained-list';
  root.append(summary, list);
  root.hidden = true;
  // Per archive across redraws: {asking, busy, message, failed, restoredAs}.
  const states = new Map();
  // The Copy button's last result per restored task, kept across the page's redraws.
  const copied = new Map();
  let last = [], frozen = false, showOlder = false;

  function handRow(task, card) {
    const line = document.createElement('p');
    line.className = 'build-archived-hand';
    const sentence = document.createElement('span');
    sentence.className = 'build-archived-sentence';
    sentence.textContent = handOver(task);
    const copy = cardButton(copied.get(task) || 'Copy', 'copy', async () => {
      const ok = await copyText(handOver(task), sentence);
      copied.set(task, ok ? 'Copied' : 'Select the text to copy');
      copy.textContent = copied.get(task);
    });
    line.append(sentence, ' ', copy);
    card.append(line);
  }

  function draw(rows = last, {disabled = false} = {}) {
    last = Array.isArray(rows) ? rows : [];
    frozen = disabled;
    root.hidden = !last.length;
    count.textContent = String(last.length);
    list.replaceChildren();
    // Archives older than 14 days stay reachable behind Show older (nothing deletes them).
    const older = last.filter(row => row.older);
    for (const row of last.filter(row => showOlder || !row.older)) {
      const state = states.get(row.id) || {};
      const card = document.createElement('article');
      card.className = 'build-retained-notice build-archived-row';
      card.dataset.archive = row.id;
      const name = document.createElement('p');
      name.className = 'build-archived-name';
      name.textContent = row.task;
      const about = document.createElement('p');
      about.textContent = plainSummary(row.summary) || 'No summary';
      const meta = document.createElement('p');
      const session = sessionOf(row.summary);
      const when = Number.isFinite(row.archived_at) ? new Date(row.archived_at * 1000).toLocaleString() : '';
      meta.textContent = [session ? 'Session: ' + session : '', when ? 'Archived ' + when : '',
        Number.isFinite(row.files) ? row.files + (row.files === 1 ? ' file' : ' files') : ''].filter(Boolean).join(' · ');
      card.append(name, about, meta);
      // A restored task is handed over only while it is open; once it closed without a release, Restore is offered again.
      // A restore made on this page counts until the broker's list says that task closed.
      const restoredAs = row.restored_open === false && row.restored_as === state.restoredAs ? null
        : state.restoredAs || (row.restored_open !== false ? row.restored_as : null);
      // The broker records whether the saved edits applied (restored_ok); an empty task is not handed to a chat.
      const misfit = !state.restoredAs && row.restored_ok === false;
      if (String(row.restore || '').startsWith('by hand')) {
        const where = document.createElement('p');
        where.textContent = 'Saved as raw files; restore by hand from ' + row.restore.replace(/^by hand:\s*/, '') + '.';
        card.append(where);
      } else if (restoredAs && misfit) {
        const done = document.createElement('p');
        done.textContent = 'Restored as ' + restoredAs + ', but the saved edits did not apply to current source, so that task is empty. ' +
          'Nothing is lost: the archive is kept unchanged in build-jobs/coordination/archived-tasks/' + row.id + '. Abandon that ' +
          'task and apply the archive by hand.';
        card.append(done);
      } else if (restoredAs) {
        const done = document.createElement('p');
        done.textContent = 'Restored as ' + restoredAs + '.';
        card.append(done);
        handRow(restoredAs, card);
      } else if (state.asking) {
        const box = document.createElement('form');
        box.className = 'tp-control-ask';
        const text = document.createElement('p');
        text.textContent = askText(row.task);
        const buttons = document.createElement('div');
        buttons.className = 'tp-control-buttons';
        const yes = cardButton('Restore', 'yes', () => {});
        yes.type = 'submit';
        yes.disabled = frozen || Boolean(state.busy);
        buttons.append(yes, cardButton('Keep archived', 'no', () => { states.delete(row.id); draw(); }));
        box.append(text, buttons);
        box.addEventListener('submit', async event => {
          event.preventDefault();
          if (state.busy) return;
          states.set(row.id, {...state, busy: true, message: 'Restoring…'});
          draw();
          let next;
          try {
            const answer = await restore(row.id);
            // Edits that no longer fit open no task: the answer names the saved patch for a chat to redo the change from.
            next = answer.restored === false
              ? {failed: true, message: answer.message || 'The saved edits no longer fit the current code, so no task was opened. ' +
                'The saved patch is ' + (answer.patch_path || 'in the archive folder') + '.'}
              : {restoredAs: answer.task_id, message: 'Restored as ' + answer.task_id + '.'};
          } catch (error) {
            next = {failed: true, message: error.message};
          }
          states.set(row.id, next);
          draw();
          refresh();
        });
        card.append(box);
      } else {
        if (row.restored_as && row.restored_open === false) {
          const before = document.createElement('p');
          before.textContent = 'Restored before as ' + row.restored_as + '; that task was closed, so it can be restored again.';
          card.append(before);
        }
        const buttons = document.createElement('div');
        buttons.className = 'tp-control-buttons';
        const ask = cardButton('Restore', 'restore', () => { states.set(row.id, {asking: true}); draw(); });
        ask.disabled = frozen;
        buttons.append(ask);
        card.append(buttons);
      }
      if (state.message && (state.failed || state.busy)) {
        const note = document.createElement('p');
        note.setAttribute('role', 'status');
        note.textContent = state.message;
        card.append(note);
      }
      list.append(card);
    }
    if (older.length) {
      const more = document.createElement('div');
      more.className = 'tp-control-buttons build-archived-more';
      more.append(cardButton(showOlder ? 'Hide older' : 'Show older (' + older.length + ')', 'older', () => { showOlder = !showOlder; draw(); }));
      list.append(more);
    }
  }
  return {root, draw};
}
