// What web/index.html boots must exist on disk and stay inside web/. The old app preloaded its
// start-up module graph and a test kept that list exact (ui/module-preload.test.cjs). The web shell
// declares no modulepreload block, so this test keeps the equivalent promises instead: every file
// the page names and every module the shell imports at start-up (statically, and through literal
// dynamic imports) exists, none of it reaches into the retired ui/ tree, every stamp is the
// source placeholder or that file's release content hash, and a modulepreload block, if one is ever added, lists exactly that graph.
import test from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const REPO = path.dirname(WEB);
const html = fs.readFileSync(path.join(WEB, 'index.html'), 'utf8');

const withoutComments = (source) => source.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
const pageUrls = [...withoutComments(html.replace(/<!--[\s\S]*?-->/g, '')).matchAll(/\b(?:href|src)="([^"#]+)"/g)]
  .map((match) => match[1])
  .filter((url) => url.startsWith('/'));
const toFile = (url) => path.join(REPO, url.split('?')[0].replace(/^\//, ''));

function importsOf(file) {
  const source = withoutComments(fs.readFileSync(path.join(REPO, file), 'utf8'));
  const found = [];
  const pattern = /(?:^|[;\s}])(?:import|export)\s[^;]*?from\s*['"]([^'"]+)['"]|(?:^|[;\s])import\s*['"]([^'"]+)['"]|\bimport\(\s*['"]([^'"]+)['"]\s*\)/gm;
  for (const match of source.matchAll(pattern)) {
    const specifier = (match[1] || match[2] || match[3]).split('?')[0];
    if (specifier.startsWith('/')) found.push(specifier.replace(/^\//, ''));
    else if (specifier.startsWith('.')) found.push(path.posix.normalize(path.posix.join(path.posix.dirname(file), specifier)));
  }
  return found;
}

function graph(entry) {
  const seen = new Set();
  const queue = [entry];
  const edges = [];
  while (queue.length) {
    const file = queue.shift();
    if (seen.has(file)) continue;
    seen.add(file);
    for (const target of importsOf(file)) {
      edges.push([file, target]);
      queue.push(target);
    }
  }
  return { files: [...seen].sort(), edges };
}

test('every stylesheet and script the page names exists inside web/', () => {
  assert.ok(pageUrls.length > 30, 'the page names its stylesheets and scripts');
  for (const url of pageUrls) {
    assert.ok(url.startsWith('/web/'), `${url} is served from web/, not from the retired ui/ tree`);
    assert.ok(fs.existsSync(toFile(url)), `${url} exists on disk`);
  }
});

// Source carries the placeholder `dev`; a release copy frozen by the broker carries each file's
// content hash (build-service/release.py stamp_web_assets). Either way no one edits stamps by hand.
// A script that imports modules is stamped from its served bytes, which carry the release's import
// stamps; the UI-test copy removes those (release.unstamp_web_tree), so here such a script's stamp
// can only be checked to be a release stamp, not recomputed. Files without imports must match exactly.
test('every stamp is the dev placeholder or the content hash of its file', async () => {
  const { WEB_ASSET_VERSION } = await import('./version.js');
  assert.match(WEB_ASSET_VERSION, /^(dev|[0-9a-f]{12})$/);
  for (const url of pageUrls.filter((url) => url.startsWith('/web/') && !url.includes('/vendor/'))) {
    const stamp = new URL(url, 'http://x').searchParams.get('v');
    const file = toFile(url);
    const hash = crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex').slice(0, 12);
    const imports = file.endsWith('.js') && importsOf(path.relative(REPO, file)).length > 0;
    assert.ok(stamp === 'dev' || stamp === hash || (imports && /^[0-9a-f]{12}$/.test(stamp)),
      `${url}: use ?v=dev; the broker sets the real stamp at release`);
  }
});

test('the shell start-up graph resolves to files that exist and never reaches into ui/', () => {
  const { files, edges } = graph('web/shell/shell.js');
  assert.ok(files.length > 20, 'the graph reaches the shell, chat and pages');
  for (const [from, target] of edges) {
    assert.ok(!/(^|\/)ui\//.test(target), `${from} must not import the retired ui/ tree (${target})`);
    assert.ok(fs.existsSync(path.join(REPO, target)), `${from} imports ${target}, which is missing`);
  }
});

test('a modulepreload block, when present, lists exactly the start-up graph', () => {
  const listed = [...html.matchAll(/<link rel="modulepreload" href="\/([^"?]+)[^"]*">/g)].map((match) => match[1]);
  if (!listed.length) return; // none declared today: the browser finds the graph itself.
  const expected = graph('web/shell/shell.js').files.filter((file) => file !== 'web/shell/shell.js');
  assert.deepEqual(listed.sort(), expected, 'replace the modulepreload block with:\n' + expected.map((file) => `<link rel="modulepreload" href="/${file}">`).join('\n'));
});
