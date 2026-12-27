// The Ability configuration page's drafts as plain lines for the save pill: one per changed setting
// of a JSON file ("Web access › web_fetch: timeout seconds 30 → 60"), one per other file ("Web access
// guidance: 3 lines added, 1 removed"). Pure functions, no DOM; tested in draft-lines.test.mjs.
import { diffPaths, getAt, setAt } from '../../../components/appearance-rows/appearance-model.js';

const TITLES = { default_policy: 'default access', enum: 'allowed values', required: 'required arguments', order: 'position' };
const LONGEST = 40; // a longer value is named, not shown

const words = key => TITLES[key] || key.replace(/([a-z])([A-Z])/g, '$1 $2').replace(/_/g, ' ').toLowerCase();
const parsed = text => { try { return JSON.parse(text); } catch { return undefined; } };
const isTree = value => value !== null && typeof value === 'object' && !Array.isArray(value);

/** What a file belongs to, in words. `names` maps ability and group ids to the names shown on the page. */
export function subjectOf(path, names) {
  const parts = path.split('/').slice(1), file = parts.at(-1);
  if (file === '_group.json') return (names.get(parts[0]) || parts[0]) + ' group';
  const ability = names.get(parts[1]) || parts[1], stem = file.split('.')[0];
  if (parts[2] === 'tools') return ability + ' › ' + parts[3] + (file.endsWith('.md') ? ' guidance' : '');
  if (file.endsWith('.svg')) return (parts.length > 2 ? ability : (names.get(parts[0]) || parts[0]) + ' group') + ' icon';
  if (file.endsWith('.md')) return ability + (stem === parts[1] ? '' : ' › ' + words(stem)) + ' guidance';
  return ability;
}

// `properties` and `parameters` only hold the arguments, so an argument is named by itself.
const nameOf = path => path.filter((key, at) => at === path.length - 1 || (key !== 'properties' && key !== 'parameters')).map(words).join(', ');

function shown(value, path) {
  if (value === undefined) return 'not set';
  if (typeof value === 'boolean') return value ? 'on' : 'off';
  if (Array.isArray(value) && value.every(item => typeof item !== 'object')) value = value.join(', ') || 'none';
  if (value !== null && typeof value === 'object') return null;
  let text = String(value);
  if (path[0] === 'default_policy') text = text === 'deny' ? 'off' : text.replace(/_/g, ' ');
  return text.length > LONGEST || text.includes('\n') ? null : text || 'empty';
}

/** How many lines `after` adds to and removes from `before`; null when they are too long to compare. */
export function countLines(before, after) {
  const split = text => (text ? text.replace(/\n$/, '').split('\n') : []);
  let a = split(before), b = split(after), start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  a = a.slice(start); b = b.slice(start);
  while (a.length && b.length && a.at(-1) === b.at(-1)) { a.pop(); b.pop(); }
  if (a.length * b.length > 4e6) return null;
  // The longest run of lines both keep, in order; the rest was added or removed.
  let row = new Uint32Array(b.length + 1);
  for (const line of a) {
    const next = new Uint32Array(b.length + 1);
    b.forEach((other, j) => { next[j + 1] = line === other ? row[j] + 1 : Math.max(row[j + 1], next[j]); });
    row = next;
  }
  const kept = row[b.length];
  return { added: b.length - kept, removed: a.length - kept };
}

/** The lines of one drafted file. `draft` is `{content}` or `{delete: true}`; `original` the file as it is
 *  now (`{exists, content}`), or null while it is being read. A line's `key` is the setting it is about, and its `without` is the draft with only
 *  that change taken back, null when nothing else is left of it. */
export function draftLines(path, draft, original, names) {
  const subject = subjectOf(path, names);
  if (draft.delete) return [{ label: subject + ': removed', key: '', without: null }];
  if (!original) return [{ label: subject + ': changed', key: '', without: null }];
  if (!original.exists) return [{ label: subject + ': added', key: '', without: null }];
  const before = path.endsWith('.json') ? parsed(original.content) : undefined, after = path.endsWith('.json') ? parsed(draft.content) : undefined;
  if (isTree(before) && isTree(after)) {
    const paths = diffPaths(before, after);
    if (paths.length) return paths.map(at => {
      const from = shown(getAt(before, at), at), to = shown(getAt(after, at), at);
      const rest = structuredClone(after);
      setAt(rest, at, getAt(before, at));
      return { key: at.join('/'), label: subject + ': ' + nameOf(at) + (from === null || to === null ? ' changed' : ' ' + from + ' → ' + to),
        without: diffPaths(before, rest).length ? { content: JSON.stringify(rest, null, 2) + '\n' } : null };
    });
  }
  const lines = path.endsWith('.svg') ? null : countLines(original.content, draft.content);
  const says = lines && [lines.added && lines.added + (lines.added === 1 ? ' line' : ' lines') + ' added',
    lines.removed && lines.removed + (lines.added ? '' : lines.removed === 1 ? ' line' : ' lines') + ' removed'].filter(Boolean).join(', ');
  return [{ label: subject + ': ' + (says || 'changed'), key: '', without: null }];
}
