// A prompt's saved versions, under its text on the Prompts page (docs/agent-instructions.md): each
// opens to a line diff against the present text and can be brought back into the field, where it
// waits for Save like any other change. Owner text is untrusted: everything is drawn with textContent.
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { listRow, makeRowExpandable } from './rows.js';

const CLOCK = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>';
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const button = (text, className = 'btn btn-sm') => {
  const made = node('button', className, text);
  made.type = 'button';
  return made;
};

/**
 * The versions of the prompt at `path` (…/slots/<name>). `text()` is the field's present text,
 * `restore(content)` puts a version back into it; `locked` (an administrator's lock) keeps both buttons off.
 */
export function buildPromptVersions({ path, request, title, text, restore, locked }) {
  const wrap = node('div', 'ab-prompt-versions');
  const said = node('p', 'ac-hint');
  said.setAttribute('role', 'status');
  const compare = async version => {
    const { content } = await request(path + '/versions/' + version.seq);
    const diff = node('pre', 'ab-raw-definition ab-prompt-diff');
    for (const [mark, line] of lineDiff(text(), content))
      diff.append(node('span', mark === '+' ? 'is-added' : mark === '-' ? 'is-removed' : '', mark + ' ' + line + '\n'));
    const back = button('Restore this version');
    back.disabled = locked;
    back.addEventListener('click', () => {
      restore(content);
      said.textContent = 'The earlier text is back in the field above. It applies once you save.';
    });
    return [node('p', 'ac-hint', 'Lines with − are only in the present text, lines with + only in this version.'), diff, back];
  };
  async function load() {
    let versions;
    try { versions = (await request(path + '/versions')).versions || []; }
    catch (error) { said.textContent = 'The history could not be loaded: ' + error.message; return; }
    const list = node('div', 'list ab-rows');
    list.setAttribute('aria-label', 'Earlier versions of ' + title);
    for (const version of versions) {
      const by = (version.via === 'agent_tool' ? 'an agent tool, ' : '') + (version.author || 'before history was kept');
      const row = listRow({ icon: CLOCK,
        name: new Date(version.saved_at * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }) + ' · ' + by,
        desc: version.deleted ? version.note || 'History deleted' : version.preview || '(empty)' });
      if (!version.deleted) makeRowExpandable(row, { load: () => compare(version) });
      list.append(row);
    }
    const wipe = button('Delete old versions', 'btn btn-sm btn-danger');
    wipe.disabled = locked;
    wipe.addEventListener('click', async () => {
      if (!await confirmDialog({ title: 'Delete every kept version of this text?', text: 'The current text stays. This cannot be undone.', approveLabel: 'Delete', danger: true })) return;
      try { await request(path + '/versions', 'DELETE'); said.textContent = ''; await load(); }
      catch (error) { said.textContent = error.message; }
    });
    wrap.replaceChildren(...(versions.length ? [list, wipe] : [node('p', 'ac-hint', 'No saved versions yet.')]), said);
  }
  wrap.append(said);
  void load();
  return wrap;
}

/** A small line diff (longest common subsequence), enough for texts of a few hundred lines. */
export function lineDiff(current, saved) {
  const a = current.split('\n'), b = saved.split('\n');
  if (a.length * b.length > 400000) return [...a.map(line => ['-', line]), ...b.map(line => ['+', line])];
  const table = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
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
