// The component inventory against the app's own files: every entry says what it is, and none is
// kept that nothing uses.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { components } from '../../components/components.js';
import { classesWrittenIn, filesNamedIn, placesOf, readComponentUsage } from './component-usage.js';

const WEB = fileURLToPath(new URL('../..', import.meta.url));
const read = async (path) => {
  try {
    return await readFile(WEB + path.slice('/web/'.length), 'utf8');
  } catch {
    return null;
  }
};

test('a file is followed by its imports, page links and folder names, not by its comments', () => {
  const source = `import { a } from './a.js?v=1';
    // import './comment.js'
    const page = '#/admin/users', part = 'chat/chat.html', lib = '../vendor/x.js';`;
  assert.deepEqual(filesNamedIn(source, '/web/shell/shell.js').sort(), ['/web/admin/pages/users/page.js', '/web/chat/chat.html', '/web/shell/a.js']);
});

test('class names count where they are written, not as words or variables', () => {
  const written = classesWrittenIn("const list = el('div', 'card wide'); el('p', '', 'No stat yet', list); row.className = `tile ${kind}`; x.classList.add('badge');");
  for (const name of ['card', 'wide', 'tile', 'badge']) assert.ok(written.has(name), name);
  for (const name of ['list', 'stat', 'kind']) assert.ok(!written.has(name), name);
});

test('places are named as people know them, chat first', () => {
  const places = placesOf(['/web/pages/agent/model/page.js', '/web/components/models/model-table.js', '/web/chat/chat.js', '/web/admin/pages/user-policies/page.js']);
  assert.deepEqual(places.map(({ name, href }) => [name, href]), [
    ['Chat', '#/chat'], ['Agent settings: Model', ''], ['User policies', '#/admin/user-policies'], ['Other components', '']]);
});

test('every component has its group, and every one that stays is used', async () => {
  for (const component of components) {
    assert.ok(['block', 'feature', 'behaviour'].includes(component.group), `${component.id}: set group in components.js`);
    assert.ok(component.js || component.classes?.length, `${component.id}: a styles-only component names its classes in components.js`);
  }
  const { users, files } = await readComponentUsage(components, read);
  assert.ok(files.length > 300, `the app's files are reached (${files.length})`);
  assert.ok(users.get('popover').includes('/web/chat/controls/mode/mode.js'), 'a known user is found');
  // Grid and List wait for their standard version (docs/ui-components.md); then they leave this list.
  const waiting = ['grid', 'list'];
  const unused = components.filter(({ id, mergesInto }) => !mergesInto && !waiting.includes(id) && !users.get(id).length).map(({ id }) => id);
  assert.deepEqual(unused, [], 'delete a component nothing uses, with its entry in components.js and its specimen in gallery.js');
});

test('a merge names a block that exists and stays', () => {
  const staying = new Set(components.filter(({ mergesInto }) => !mergesInto).map(({ title }) => title));
  for (const { id, mergesInto } of components) if (mergesInto) assert.ok(staying.has(mergesInto), `${id}: no block called ${mergesInto} stays`);
});
