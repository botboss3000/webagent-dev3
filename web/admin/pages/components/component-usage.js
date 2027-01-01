// Where each component is used, read from the app's own files instead of a kept list, so it cannot
// go out of date: starting at the pages people open, it follows every file a file names and records
// the ones that load a component's module or write its class names. The Components page reads the
// files over the network; component-usage.test.mjs reads them from disk.

/** The pages the browser opens first; every other file is reached from one of them. */
export const ENTRY_FILES = [
  '/web/index.html', '/web/embed/embed.html', '/web/embed/loader.js', '/web/panel/panel.html',
  '/web/setup/setup.html', '/web/connect/connect.html', '/web/handover/handover.html',
  '/web/landing/landing.html', '/web/pages/webhook-setup/setup.js',
];

/** The address the server gives a file at: the app's own page is served only as /app. */
export const servedAt = (path) => (path === '/web/index.html' ? '/app' : path);

// Never read: libraries, tests, and the inventory with the pages that draw it, which name every
// component without using one.
const SKIPPED = /^\/web\/(vendor|admin\/pages\/components|chat\/lab)\/|\/components\/components\.js$|\.test\./;
// A name joined to what stands before it (FOLDER + 'x.js') is only the end of an address this cannot know.
const FILE_NAME = /(?<!\+\s*)["'`]([\w@./-]+\.(?:m?js|html))(?:\?[^"'`]*)?["'`]/g;
// Where a class name is written: a class attribute, className, classList, or an element helper
// called with a tag and a class, such as el('div', 'card') or node('p', text, 'card').
const CLASS_VALUE = /\bclass(?:Name)?\s*[:=]\s*(["'`])([^]*?)\1/g;
const CLASS_CALL = /\b(?:classList\.\w+|(?:el|node|h|make|elt)\(\s*["'`]\w+["'`]\s*,)([^\n]*)/g;
// In a call the class sits among texts and variables: only a quoted run of lower-case names counts.
const QUOTED_NAMES = /(["'`])([a-z][\w-]*(?: [a-z][\w-]*)*)\1/g;

const withoutComments = (text) => text.replace(/\/\*[^]*?\*\/|<!--[^]*?-->|(^|[^:"'`])\/\/[^\n]*/g, '$1');

// These draw their own cards and buttons under the same class names, without the shared styles.
const OWN_STYLES = /^\/web\/landing\//;

/** The web files a file names, resolved against its own address. */
export function filesNamedIn(text, path) {
  const found = new Set();
  const source = withoutComments(text);
  for (const [, name] of source.matchAll(FILE_NAME)) {
    // A name with folders and no leading dot counts from web/, as handover and landing write them.
    const file = new URL(name, /^\w[^:]*\//.test(name) ? 'http://x/web/' : `http://x${path}`).pathname;
    if (file.startsWith('/web/') && !SKIPPED.test(file)) found.add(file);
  }
  // The shell loads an administrator page by its address, so a link to one names its module.
  for (const [, id] of source.matchAll(/["'`]#\/admin\/([a-z-]+)["'`]/g)) found.add(`/web/admin/pages/${id}/page.js`);
  return [...found];
}

/** The class names a file writes on elements. */
export function classesWrittenIn(text) {
  const found = new Set();
  const source = withoutComments(text);
  const add = (names) => { for (const name of names.match(/[A-Za-z][\w-]*/g) || []) found.add(name); };
  for (const [, , names] of source.matchAll(CLASS_VALUE)) add(names.replace(/\$\{[^}]*\}/g, ' '));
  for (const [, call] of source.matchAll(CLASS_CALL)) for (const [, , names] of call.matchAll(QUOTED_NAMES)) add(names);
  return found;
}

/**
 * Reads the app's files and returns { users, files }: `users` maps a component id to the files that
 * use it, sorted; `files` is every file read. `read(path)` gives a file's text, or null when there
 * is no such file. A component counts as used where its module is loaded or, for one that is only
 * styles, where one of its `classes` is written. Its own files never count.
 */
export async function readComponentUsage(components, read, { entries = ENTRY_FILES, atOnce = 12 } = {}) {
  const users = new Map(components.map(({ id }) => [id, new Set()]));
  const seen = new Set(entries);
  const queue = [...entries];
  const files = [];
  const visit = async (path) => {
    const text = await read(path);
    if (text === null) return;
    files.push(path);
    const named = filesNamedIn(text, path);
    const written = OWN_STYLES.test(path) ? new Set() : classesWrittenIn(text);
    for (const { id, classes = [] } of components) {
      const own = `/web/components/${id}/`;
      if (path.startsWith(own)) continue;
      if (named.some((file) => file.startsWith(own)) || classes.some((name) => written.has(name))) users.get(id).add(path);
    }
    for (const file of named) {
      if (seen.has(file)) continue;
      seen.add(file);
      queue.push(file);
    }
  };
  const running = new Set();
  while (queue.length || running.size) {
    while (queue.length && running.size < atOnce) {
      const job = visit(queue.shift()).finally(() => running.delete(job));
      running.add(job);
    }
    await Promise.race(running);
  }
  return { users: new Map([...users].map(([id, paths]) => [id, [...paths].sort()])), files: files.sort() };
}

const PLACES = [
  [/^\/web\/(chat|embed|panel)\//, () => ['Chat', '#/chat']],
  [/^\/web\/components\/([^/]+)\//, () => ['Other components', '']],
  [/^\/web\/(shell|content|index\.html|push)/, () => ['Sidebar and page frame', '']],
  [/^\/web\/admin\/pages\/([^/]+)\//, (name) => [words(name), `#/admin/${name}`]],
  [/^\/web\/pages\/agent\/(?:([^/]+)\/)?/, (name) => [name ? `Agent settings: ${words(name)}` : 'Agent settings', '']],
  [/^\/web\/pages\/new-agent\//, () => ['New agent', '#/agents/new']],
  [/^\/web\/pages\/(join|webhook-setup)\//, (name) => [words(name), '']],
  [/^\/web\/pages\/([^/]+)\//, (name) => [words(name), `#/${name}`]],
  [/^\/web\/([^/]+)/, (name) => [words(name), '']],
];
const words = (name) => name.charAt(0).toUpperCase() + name.slice(1).replaceAll('-', ' ');

/** Groups files by the part of the app a person knows: [{ name, href, files }], chat first. */
export function placesOf(files) {
  const places = new Map();
  for (const file of files) {
    const [pattern, place] = PLACES.find(([test]) => test.test(file)) || [/$/, () => ['Elsewhere', '']];
    const [name, href] = place(file.match(pattern)[1]);
    if (!places.has(name)) places.set(name, { name, href, files: [] });
    places.get(name).files.push(file);
  }
  const rank = ({ name }) => (name === 'Chat' ? 0 : name === 'Other components' ? 2 : 1);
  return [...places.values()].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
}
