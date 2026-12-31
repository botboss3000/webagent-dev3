// The agent's lifecycle on its Dashboard profile card: archive or leave it, unarchive an archived
// one, and delete it for good (an active agent is archived first). Archive and Leave need a second
// press within three seconds; Delete asks for the agent's name.
import {isBuiltIn} from '../../../shell/built-in-agents.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

// Which actions the profile card offers for one agent. `summary` is the agent's row from
// /models/agents (active) or ?archived=true (archived), or null.
export function lifecycleActions(agentId, summary) {
  if (isBuiltIn(agentId) || !summary) return {archived: false, actions: []};
  const archived = String(summary.status || '').startsWith('archived');
  if (archived) return {archived, actions: summary.is_owner ? ['unarchive', 'delete'] : []};
  return {archived, actions: summary.is_owner ? ['archive', 'delete'] : ['leave']};
}

// Delete stays refused until the typed text matches the agent's name exactly (spaces trimmed).
export function deleteConfirmed(typed, name) {
  return !!name && String(typed || '').trim() === name;
}

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const TIPS = {
  archive: 'Archiving an agent stops all processes and archives all their sessions',
  delete: 'Deleting an agent stops all processes and PERMANENTLY deletes all associated data',
  unarchive: 'Unarchiving an agent brings it and its sessions back',
  leave: 'Leaving an agent removes your access. An owner can add you again',
};

/** The agent's entry in the caller's agent list, or in its archived list; null when neither has it. */
export async function findAgent(request, agentId) {
  for (const query of ['', '?archived=true']) {
    const one = ((await request('/models/agents' + query)).agents || []).find(agent => agent.id === agentId);
    if (one) return one;
  }
  return null;
}

/** The buttons go in `host` (the card's action column), their notes and the delete form in `below`. */
export async function renderLifecycle(host, below, request, {agentId, trouble = ''}) {
  const base = '/models/agents';
  const find = () => findAgent(request, agentId);
  let summary;
  try { summary = await find(); } catch { return; }
  const {actions} = lifecycleActions(agentId, summary);
  if (!actions.length) return;
  const path = base + '/' + encodeURIComponent(agentId);
  const has = action => actions.includes(action);
  const problem = node('p', 'profile-problem', trouble);
  problem.setAttribute('role', 'alert');
  if (has('unarchive')) below.append(node('p', 'profile-hint', 'This agent is archived: it and its sessions are hidden, and it cannot chat.'));
  below.append(problem);
  // The revision moves with every change, so each action reads the agent again first.
  const refresh = async () => { summary = (await find()) || summary; };
  const archiveFirst = async () => {
    const {revision} = await request(path + '/remove', 'POST', {expected_revision: summary.revision});
    summary = {...summary, status: 'archived', revision: revision ?? summary.revision + 1};
  };
  const send = async (button, suffix, method, done) => {
    const label = button.textContent;
    button.textContent = 'Working…';
    try { await request(path + suffix, method, {expected_revision: summary.revision}); }
    catch (error) { button.textContent = label; throw error; }
    button.textContent = done;
    // The sidebar's agent list comes from the shell, so reload it to show the new state.
    setTimeout(() => {
      if (method === 'DELETE' || (suffix === '/remove' && !summary.is_owner)) location.hash = '#/sessions';
      location.reload();
    }, 400);
    await new Promise(() => {});
  };
  const add = (action, label, danger, run, place = host) => {
    const button = Object.assign(node('button', 'btn btn-sm' + (danger ? ' btn-danger' : ''), label), {type: 'button', title: TIPS[action] || ''});
    button.dataset.lifecycle = action;
    button.addEventListener('click', async event => {
      requestTouchVibration(event);
      problem.textContent = '';
      button.disabled = true;
      try { await run(button); }
      catch (error) { problem.textContent = error.message || 'Action failed'; }
      finally { button.disabled = false; }
    });
    place.append(button);
    return button;
  };
  const twoPress = (action, label, done) => {
    let armed = null;
    add(action, label, true, async button => {
      if (!armed) {
        button.textContent = 'Press again';
        armed = setTimeout(() => { armed = null; button.textContent = label; }, 3000);
        return;
      }
      clearTimeout(armed);
      armed = null;
      button.textContent = label;
      await refresh();
      await send(button, '/remove', 'POST', done);
    });
  };
  if (has('archive')) twoPress('archive', 'Archive', 'Archived');
  if (has('leave')) twoPress('leave', 'Leave', 'You left');
  if (has('unarchive')) add('unarchive', 'Unarchive', false, async button => { await refresh(); await send(button, '/unarchive', 'POST', 'Unarchived'); });
  if (!has('delete')) return;
  let ask = null;
  const close = () => { ask?.remove(); ask = null; };
  const first = add('delete', 'Delete', true, async () => {
    if (ask) { close(); return; }
    await refresh();
    const typed = Object.assign(node('input', 'ac-input'), {type: 'text', autocomplete: 'off'});
    typed.dataset.lifecycle = 'delete-name';
    const box = node('span', 'profile-box');
    box.append(typed);
    const label = node('label', 'profile-part');
    label.append(node('span', 'profile-hint', 'This erases the agent, all its sessions and data for good. Type “' + summary.name + '” to delete it.'), box);
    ask = node('div', 'profile-delete');
    ask.append(label);
    add('delete-confirm', 'Delete forever', true, async button => {
      await refresh();
      if (!deleteConfirmed(typed.value, summary.name)) throw Error('Type “' + summary.name + '” above first.');
      if (!has('archive')) { await send(button, '', 'DELETE', 'Deleted'); return; }
      // An active agent is archived first; the server deletes only archived agents.
      button.textContent = 'Working…';
      try { await archiveFirst(); }
      catch (error) { button.textContent = 'Delete forever'; throw error; }
      try { await send(button, '', 'DELETE', 'Deleted'); }
      catch (error) {
        host.replaceChildren();
        below.replaceChildren();
        await renderLifecycle(host, below, request, {agentId, trouble: 'The agent is archived but not deleted: ' + (error.message || 'action failed')});
      }
    }, ask);
    add('delete-cancel', 'Cancel', false, async () => { close(); first.focus(); }, ask);
    problem.before(ask);
    typed.focus();
  });
}
