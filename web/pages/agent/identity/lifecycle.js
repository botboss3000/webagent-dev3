import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {lifecycleActions, deleteConfirmed} from './lifecycle-state.js';

// Archive or leave an agent, and unarchive or permanently delete an archived one.
export async function renderLifecycle(content, request, {agentId}) {
  const base = '/models/agents';
  let summary = null;
  try {
    for (const query of ['', '?archived=true']) {
      const list = await request(base + query);
      summary = (list.agents || []).find(agent => agent.id === agentId) || summary;
      if (summary) break;
    }
  } catch { return; }
  const {archived, actions} = lifecycleActions(agentId, summary);
  if (!actions.length) return;
  const {body} = createSubpage(content, {id: 'archive-delete', title: archived ? 'Archived agent' : 'Archive or leave'});
  const path = base + '/' + encodeURIComponent(agentId);
  const status = document.createElement('p');
  status.className = 'ac-hint';
  status.setAttribute('role', 'status');
  const send = async (suffix, method, done) => {
    status.textContent = 'Working…';
    try {
      await request(path + suffix, method, {expected_revision: summary.revision});
      status.textContent = done;
      // The sidebar's agent list comes from the shell, so reload it to show the new state.
      setTimeout(() => { if (method === 'DELETE' || suffix === '/remove' && !summary.is_owner) location.hash = '#/sessions'; location.reload(); }, 400);
    } catch (error) { status.textContent = error.message; }
  };
  const hint = document.createElement('p');
  hint.className = 'ac-hint';
  hint.textContent = archived
    ? 'This agent is archived: it and its sessions are hidden and it cannot chat.'
    : summary.is_owner ? 'Archiving hides the agent and its sessions. You can unarchive it later.'
      : 'Leaving removes your access to this agent. An owner can add you again.';
  body.append(hint);
  const row = document.createElement('div');
  row.style.cssText = 'display:flex;flex-wrap:wrap;gap:8px;padding:8px 0';
  body.append(row, status);
  const button = (label, action, danger) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'ac-btn ' + (danger ? 'ac-btn-danger' : 'ac-btn-ghost');
    b.textContent = label;
    b.dataset.lifecycle = action;
    row.append(b);
    return b;
  };
  // Archive and leave need a second press within three seconds.
  const twoPress = (b, label, run) => {
    let armed = null;
    b.addEventListener('click', () => {
      if (!armed) { b.textContent = label + '? Click again'; armed = setTimeout(() => { armed = null; b.textContent = label; }, 3000); return; }
      clearTimeout(armed); armed = null; b.disabled = true; run();
    });
  };
  if (actions.includes('archive')) twoPress(button('Archive agent', 'archive', true), 'Archive agent', () => send('/remove', 'POST', 'Archived'));
  if (actions.includes('leave')) twoPress(button('Leave agent', 'leave', true), 'Leave agent', () => send('/remove', 'POST', 'You left this agent'));
  if (actions.includes('unarchive')) button('Unarchive', 'unarchive').addEventListener('click', e => { e.currentTarget.disabled = true; send('/unarchive', 'POST', 'Unarchived'); });
  if (actions.includes('delete')) {
    const open = button('Delete permanently', 'delete', true);
    const confirm = document.createElement('div');
    confirm.hidden = true;
    confirm.style.cssText = 'display:flex;flex-direction:column;gap:8px;padding:8px 0';
    const warn = document.createElement('p');
    warn.className = 'ac-hint';
    warn.textContent = 'Erases the agent, all its sessions and data. This cannot be undone. Type "' + summary.name + '" to confirm.';
    const input = document.createElement('input');
    input.type = 'text';
    input.className = 'ac-input';
    input.setAttribute('aria-label', 'Type the agent name to confirm deletion');
    input.dataset.lifecycle = 'delete-name';
    const go = document.createElement('button');
    go.type = 'button';
    go.className = 'ac-btn ac-btn-danger';
    go.textContent = 'Delete forever';
    go.dataset.lifecycle = 'delete-confirm';
    go.disabled = true;
    input.addEventListener('input', () => { go.disabled = !deleteConfirmed(input.value, summary.name); });
    go.addEventListener('click', () => { if (!deleteConfirmed(input.value, summary.name)) return; go.disabled = true; send('', 'DELETE', 'Deleted'); });
    confirm.append(warn, input, go);
    body.insertBefore(confirm, status);
    open.addEventListener('click', () => { confirm.hidden = !confirm.hidden; if (!confirm.hidden) input.focus(); });
  }
}
