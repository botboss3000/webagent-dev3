import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
// Instructions: the agent's instruction texts (prompt slots) with saved versions, compare and
// restore (docs/agent-instructions.md). Owner text is untrusted: everything is drawn with
// textContent. Only the text comes back on restore; abilities, models, people and permissions
// are not part of a version.
const MAIN = 'identity';

export async function renderInstructions(content, request, {agentId, canManage}) {
  if (!canManage) return;
  const base = '/agents/' + encodeURIComponent(agentId) + '/slots';
  const {body} = createSubpage(content, {id:'instructions', title:'Instructions'});
  const intro = el('p', 'cfr-hint', 'What this agent should do and how it should behave. A save applies to the next reply in every open chat, visitors\' chats included. Each save is kept: open History to compare or bring back an earlier text (only the text; abilities, models and permissions are not part of it). Per-mode texts are under Execution modes above.');
  body.append(intro);
  const host = el('div', 'instr-list');
  body.append(host);
  async function load() {
    let slots;
    try { slots = (await request(base)).slots || []; } catch (error) { host.replaceChildren(el('p', 'cfr-hint', 'Instructions unavailable: ' + error.message)); return; }
    if (!slots.some((slot) => slot.slot_name === MAIN)) slots.unshift({slot_name: MAIN, content: '', revision: 0, lock: false});
    slots.sort((a, b) => (a.slot_name === MAIN ? -1 : b.slot_name === MAIN ? 1 : 0));
    host.replaceChildren(...slots.map((slot) => slotEditor(slot)));
  }
  function slotEditor(slot) {
    const box = el('section', 'instr-slot');
    const head = el('h3', 'instr-slot-title', slot.slot_name === MAIN ? 'Main instructions' : slot.slot_name);
    if (slot.lock) head.append(el('span', 'instr-locked', ' (locked)'));
    const area = document.createElement('textarea');
    area.className = 'instr-text';
    area.value = slot.content || '';
    area.maxLength = 16384;
    area.rows = slot.slot_name === MAIN ? 10 : 5;
    area.disabled = slot.lock;
    area.setAttribute('aria-label', slot.slot_name === MAIN ? 'Main instructions' : 'Instructions ' + slot.slot_name);
    const status = el('span', 'instr-status');
    status.setAttribute('role', 'status');
    const save = button('Save', 'ac-btn ac-btn-primary');
    save.disabled = slot.lock;
    save.addEventListener('click', async () => {
      try {
        const result = await request(base + '/' + encodeURIComponent(slot.slot_name), 'PUT', {content: area.value, expected_revision: slot.revision});
        Object.assign(slot, result.slot);
        status.textContent = 'Saved.';
        if (!history.hidden) void showHistory();
      } catch (error) { status.textContent = error.status === 409 || /revision/i.test(error.message) ? 'Changed elsewhere; reload the page before saving.' : error.message; }
    });
    const toggle = button('History', 'ac-btn');
    const history = el('div', 'instr-history');
    history.hidden = true;
    toggle.addEventListener('click', () => { history.hidden = !history.hidden; if (!history.hidden) void showHistory(); });
    async function showHistory() {
      let data;
      try { data = await request(base + '/' + encodeURIComponent(slot.slot_name) + '/versions'); } catch (error) { history.replaceChildren(el('p', 'cfr-hint', error.message)); return; }
      const rows = (data.versions || []).map((version) => {
        const when = new Date(version.saved_at * 1000).toLocaleString();
        if (version.deleted) return el('div', 'instr-version instr-version-deleted', when + ' · ' + (version.author || '') + ' · ' + (version.note || 'History deleted'));
        const row = button(when + ' · ' + (version.via === 'agent_tool' ? 'agent tool, ' : '') + (version.author || 'earlier') + ' · ' + (version.preview || '(empty)'), 'instr-version');
        row.addEventListener('click', () => void openVersion(version));
        return row;
      });
      const wipe = button('Delete old versions', 'ac-btn ac-btn-danger');
      wipe.disabled = slot.lock;
      wipe.addEventListener('click', async () => {
        if (!await confirmDialog({title: 'Delete every kept version of this text?', text: 'The current text stays. This cannot be undone.', approveLabel: 'Delete', danger: true})) return;
        try { await request(base + '/' + encodeURIComponent(slot.slot_name) + '/versions', 'DELETE'); void showHistory(); } catch (error) { status.textContent = error.message; }
      });
      history.replaceChildren(...(rows.length ? rows : [el('p', 'cfr-hint', 'No saved versions yet.')]), wipe);
    }
    async function openVersion(version) {
      let data;
      try { data = await request(base + '/' + encodeURIComponent(slot.slot_name) + '/versions/' + version.seq); } catch (error) { status.textContent = error.message; return; }
      const view = el('div', 'instr-compare');
      view.append(el('p', 'cfr-hint', 'Lines marked − are in the current text only, + in the saved version only.'));
      const diff = el('pre', 'instr-diff');
      for (const [mark, line] of lineDiff(area.value, data.content)) {
        diff.append(el('span', mark === '+' ? 'instr-add' : mark === '-' ? 'instr-del' : 'instr-same', mark + ' ' + line + '\n'));
      }
      const restore = button('Restore this version', 'ac-btn ac-btn-primary');
      restore.disabled = slot.lock;
      restore.addEventListener('click', async () => {
        try {
          const result = await request(base + '/' + encodeURIComponent(slot.slot_name) + '/versions/' + version.seq + '/restore', 'POST', {expected_revision: slot.revision});
          Object.assign(slot, result.slot);
          area.value = slot.content;
          status.textContent = 'Restored as a new version.';
          void showHistory();
        } catch (error) { status.textContent = error.message; }
      });
      view.append(diff, restore);
      history.querySelector('.instr-compare')?.remove();
      history.prepend(view);
    }
    const bar = el('div', 'instr-bar');
    bar.append(save, toggle, status);
    box.append(head, area, bar, history);
    return box;
  }
  await load();
}

/** A small line diff (longest common subsequence), enough for texts of a few hundred lines. */
export function lineDiff(current, saved) {
  const a = current.split('\n'), b = saved.split('\n');
  if (a.length * b.length > 400000) return [...a.map((line) => ['-', line]), ...b.map((line) => ['+', line])];
  const table = Array.from({length: a.length + 1}, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) table[i][j] = a[i] === b[j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
  const out = [];
  let i = 0, j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { out.push([' ', a[i]]); i++; j++; } else if (table[i + 1][j] >= table[i][j + 1]) out.push(['-', a[i++]]); else out.push(['+', b[j++]]);
  }
  while (i < a.length) out.push(['-', a[i++]]);
  while (j < b.length) out.push(['+', b[j++]]);
  return out;
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}
function button(text, className) {
  const node = el('button', className, text);
  node.type = 'button';
  return node;
}
