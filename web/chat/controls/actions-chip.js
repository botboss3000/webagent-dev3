// This chat's records in the action ledger (protected or critical tool calls such as publishing), a
// section of Chat options (session/details.js). Its heading counts uncertain ones, and the chat's owner
// marks an uncertain action done or failed after checking its real outcome. Others see the list read-only.
import {renderActions} from '../../components/actions/actions-list.js';

const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };

/** `host` receives the panel; `onChange` hears every change of what it would show. */
export function createActionsChip({session = () => '', request, canResolve = () => true, host, onChange = () => {}} = {}) {
  let actions = [], shown = null, loading = 0;
  const path = () => '/sessions/' + encodeURIComponent(session()) + '/actions';

  function close() { shown?.remove(); shown = null; }
  function open() {
    const box = el('div', 'actions-panel'); box.setAttribute('aria-label', 'Session actions');
    renderActions(box, actions, {changed: refresh,
      resolve: canResolve() ? (id, state) => request(path() + '/' + encodeURIComponent(id) + '/resolve', 'POST', {state}) : null});
    shown = box; host.replaceChildren(box);
  }
  function render() {
    onChange();
    if (!actions.length) close();
  }
  async function refresh() {
    const id = session(), ticket = ++loading;
    if (!id) return;
    try {
      const data = await request(path());
      if (ticket !== loading || id !== session()) return;
      actions = data.actions || []; render(); if (shown) open();
    } catch { /* The list stays as it was; the panel retries on the next refresh. */ }
  }
  return {
    /** Loads the open chat's actions. */
    open() { actions = []; render(); void refresh(); },
    /** Reloads after the agent replies: a finished call may have recorded or settled one. */
    refresh,
    disconnect() { loading++; actions = []; close(); render(); },
    /** Draws the list into `host`. */
    panel: open,
    /** The count a heading shows: recorded actions, or how many are uncertain. */
    summary() {
      const uncertain = actions.filter(a => a.state === 'uncertain').length;
      return uncertain ? uncertain + ' uncertain' : actions.length ? String(actions.length) : '';
    }
  };
}
