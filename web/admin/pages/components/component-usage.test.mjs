// The component inventory against the app's own files: every folder is listed, every entry says what
// it is, and none is kept that nothing uses.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { components, chatComponents } from '../../../components/components.js';
import { classesWrittenIn, filesNamedIn, placesOf, readComponentUsage } from './component-usage.js';

const WEB = fileURLToPath(new URL('../../..', import.meta.url));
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
    const page = '#/admin/users', part = 'chat/chat.html', lib = '../vendor/x.js', tail = FOLDER + 'tail.js';`;
  assert.deepEqual(filesNamedIn(source, '/web/shell/shell.js').sort(), ['/web/admin/pages/users/page.js', '/web/chat/chat.html', '/web/shell/a.js']);
});

test('class names count where they are written, not as words or variables', () => {
  const written = classesWrittenIn("const list = el('div', 'card wide'); el('p', '', 'No stat yet', list); row.className = `tile ${kind}`; x.classList.add('badge');");
  for (const name of ['card', 'wide', 'tile', 'badge']) assert.ok(written.has(name), name);
  for (const name of ['list', 'stat', 'kind']) assert.ok(!written.has(name), name);
});

test('places are named as people know them, chat first', () => {
  const places = placesOf(['/web/pages/agent/agent-models/page.js', '/web/components/models/model-table.js', '/web/chat/chat.js', '/web/admin/pages/user-policies/page.js']);
  assert.deepEqual(places.map(({ name, href }) => [name, href]), [
    ['Chat', '#/chat'], ['Agent settings: Agent models', ''], ['User policies', '#/admin/user-policies'], ['Other components', '']]);
});

test('the gallery lists exactly the component folders on disk', async () => {
  const folders = (await readdir(WEB + 'components', { withFileTypes: true })).filter((entry) => entry.isDirectory()).map((entry) => entry.name);
  assert.deepEqual(components.map(({ id }) => id).sort(), folders.sort(), 'every folder in web/components/ has an entry in components.js and nothing extra');
  assert.equal(new Set(chatComponents.map(({ id }) => id)).size, chatComponents.length, 'no chat part is listed twice');
});

test('every component has its group, and every one that stays is used', async () => {
  for (const component of components) {
    assert.ok(['block', 'feature', 'behaviour'].includes(component.group), `${component.id}: set group in components.js`);
    assert.ok(component.js || component.classes?.length, `${component.id}: a styles-only component names its classes in components.js`);
  }
  const { users, files } = await readComponentUsage(components, read);
  assert.ok(files.length > 300, `the app's files are reached (${files.length})`);
  assert.ok(users.get('popover').includes('/web/chat/controls/mode/mode.js'), 'a known user is found');
  const unused = components.filter(({ id, mergesInto }) => !mergesInto && !users.get(id).length).map(({ id }) => id);
  assert.deepEqual(unused, [], 'delete a component nothing uses, with its entry in components.js and its specimen in samples.js');
});

test('a merge names a block that exists and stays', () => {
  const staying = new Set(components.filter(({ mergesInto }) => !mergesInto).map(({ title }) => title));
  for (const { id, mergesInto } of components) if (mergesInto) assert.ok(staying.has(mergesInto), `${id}: no block called ${mergesInto} stays`);
});

test('no file still names the row styles List replaced', async () => {
  const old = /(?<![\w-])(ac-list|ac-row|ac-row-static|ac-row-chevron|ac-config-control|ac-ability-(row|label|name|desc|body|icon|toggle-wrap))(?![\w-])|option-list\.css/;
  const found = [];
  for (const name of await readdir(WEB, { recursive: true })) {
    if (!/\.(js|css|html)$/.test(name) || name.startsWith('vendor/')) continue;
    if (old.test(await readFile(WEB + name, 'utf8'))) found.push(name);
  }
  assert.deepEqual(found, [], 'use the names in web/components/list/list.css');
});

// The shared field, menu rows and search box, and the places that keep a field of their own (docs/ui-components.md, "Fields").
const OWN_FIELDS = ['landing/', 'setup/', 'shell/sign-in/', 'browser-extension/', 'chat/lab/', 'chat/controls/', 'admin/pages/file-manager/',
  'components/config-controls/', 'components/search-field/', 'components/expanding-composer/', 'components/control-popover-panel/',
  'pages/agent/agent-models/compaction-slider.css', 'components/models/model-table.css'];

test('no page draws a text field or a menu of its own', async () => {
  const found = [];
  for (const name of await readdir(WEB, { recursive: true })) {
    if (!name.endsWith('.css') || OWN_FIELDS.some((own) => name.startsWith(own))) continue;
    const text = (await readFile(WEB + name, 'utf8')).replace(/\/\*[^]*?\*\//g, '');
    for (const [, selector, body] of text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const field = /(^|[\s>(,])(input|textarea|select)\b|-(input|field)\b|textarea/.test(selector) && !/checkbox|radio|range/.test(selector);
      if (field && /(^|;)\s*border\s*:\s*(?!0|none)/.test(body) && /padding/.test(body)) found.push(`${name}: ${selector.trim()}`);
    }
  }
  assert.deepEqual(found, [], 'use ac-input and set --field-* on the surface (web/components/config-controls/config-controls.css)');
  const old = /\b(files-tab-menu|ac-menu-item|cd-move-item|nav-agent-menu-item|session-menu-item|family-menu-item|ac-pm-action)\b/;
  const menus = [];
  for (const name of await readdir(WEB, { recursive: true })) {
    if (/\.(js|css|html)$/.test(name) && !name.includes('vendor/') && old.test(await readFile(WEB + name, 'utf8'))) menus.push(name);
  }
  assert.deepEqual(menus, [], 'use the popover-menu rows in web/components/popover/popover.css');
});

// Names written outside web/: the code colours of the chat and the file viewer, and the pages and links the
// server draws. `sr-only` stays for text only a screen reader hears. The landing page's scenes are left out
// below: their names come from its data.
const WRITTEN_ELSEWHERE = /^(hljs-.*|token|variable|atrule|attr-name|attr-value|cdata|class-name|constant|entity|prolog|regex|xterm-message|new-token|wiki-link-missing|sr-only)$/;

test('every style names something the app draws', async () => {
  const names = (await readdir(WEB, { recursive: true })).filter((name) => !/(^|\/)vendor\/|^landing\//.test(name));
  const said = new Set();
  const openings = new Set();   // 'is-' of `is-${state}`: the rest is decided as it runs
  for (const name of names) {
    if (!/\.(js|html|json)$/.test(name)) continue;
    const text = await readFile(WEB + name, 'utf8');
    for (const [word] of text.matchAll(/[A-Za-z_][\w-]*/g)) said.add(word);
    for (const [, word] of text.matchAll(/([A-Za-z_][\w-]*-)(?:\$\{|['"`]\s*[+,])/g)) openings.add(word);
  }
  const unused = [];
  for (const name of names) {
    if (!name.endsWith('.css')) continue;
    const text = (await readFile(WEB + name, 'utf8')).replace(/\/\*[^]*?\*\//g, '');
    for (const [, selector] of text.matchAll(/([^{};]+)\{/g)) {
      if (selector.trim().startsWith('@')) continue;
      for (const [, word] of selector.replace(/"[^"]*"|'[^']*'|\[[^\]]*\]/g, '').matchAll(/[.#](-?[A-Za-z_][\w-]*)/g)) {
        if (!said.has(word) && !WRITTEN_ELSEWHERE.test(word) && ![...openings].some((start) => word.startsWith(start))) unused.push(`${name}: ${word}`);
      }
    }
  }
  assert.deepEqual([...new Set(unused)], [], 'delete a rule with the thing it styled');
});
