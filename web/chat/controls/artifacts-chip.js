// What the agent produced in this chat, a section of Chat options (session/details.js). Plans
// are shown in the Tasks panel's Plan tab (tasks-chip.js), not here. Artifacts are kept with the session (its
// session_artifacts rows) and arrive with the session snapshot; they are listed as expand-list rows, and opening
// a row builds its read-only card under it. A UI element card (kind ui_element) also runs the agent's saved
// element in a sandboxed frame (artifact-element.js), only once its row opens. The user's own uploads are not
// artifacts.
import {createExpandList} from '../../components/expand-list/expand-list.js';
import {elementFrame} from './artifact-element.js';

const KINDS = {plan: 'Plan', ui_element: 'Element'};
const ICONS = {plan: 'ClipboardList', ui_element: 'AppWindow'};
const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };

/** The session's artifacts that can be shown, newest first; plans belong to the Plan tab. */
export function artifactRows(items) {
  return (Array.isArray(items) ? items : [])
    .filter(row => typeof row?.id === 'string' && row.id && row.kind !== 'plan')
    .sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0));
}

/**
 * One artifact as a card inside its list row: each section as a label over its text; a UI element
 * card then shows the element (`frame(row)` builds it).
 */
export function artifactCard(row, frame = null) {
  const box = el('div', 'artifact-card');
  box.setAttribute('aria-label', 'Artifact ' + (row.title || row.id));
  for (const section of (Array.isArray(row.sections) ? row.sections : []).slice(0, 20)) {
    if (typeof section?.value !== 'string' || !section.value) continue;
    const part = el('section', 'artifact-section');
    part.append(el('div', 'artifact-label', String(section.label || '')), el('p', 'artifact-text', section.value));
    box.append(part);
  }
  if (row.kind === 'ui_element' && frame) box.append(frame(row));
  return box;
}

/**
 * The list's session lifecycle. `session()` names the open chat and `send(text)` sends the user's
 * message, for UI element cards. `host` receives the list; `onChange` hears every change of what it would show.
 */
export function createArtifactsChip({session = () => '', send = async () => {}, host, onChange = () => {}} = {}) {
  let rows = [], shown = null;

  function close() { shown?.remove(); shown = null; }
  function openList() {
    const box = el('div', 'artifact-list'); box.setAttribute('aria-label', 'Artifacts');
    shown = box; host.replaceChildren(box);
    const list = createExpandList({label: 'Artifacts', defaultOpen: () => rows.length === 1,
      onExpand: (item, open, slot) => {
        if (!open) { delete slot.dataset.loaded; slot.replaceChildren(); return; }
        slot.replaceChildren(artifactCard(item.row, element => elementFrame(element, session(), text => { close(); return send(text); })));
      }});
    list.update(rows.map(row => ({id: row.id, title: row.title || row.id, row, lazy: true, status: 'pending', icon: ICONS[row.kind] || 'FileText',
      pill: KINDS[row.kind] || row.kind || false,
      badges: row.updated_at ? [new Date(row.updated_at * 1000).toLocaleString([], {dateStyle: 'short', timeStyle: 'short'})] : []})));
    box.append(list.element);
  }
  function render() {
    onChange();
    if (!rows.length) close();
  }
  return {
    /** Takes the session snapshot's artifact list. */
    set(items) {
      const next = artifactRows(items);
      const changed = JSON.stringify(next.map(row => [row.id, row.revision])) !== JSON.stringify(rows.map(row => [row.id, row.revision]));
      rows = next; render();
      if (changed && shown) openList();
    },
    disconnect() { rows = []; close(); render(); },
    /** Draws the list into `host`. */
    panel: openList,
    /** The count a heading shows: the number of artifacts. */
    summary: () => rows.length ? String(rows.length) : ''
  };
}
