import assert from 'node:assert/strict';
import {readdirSync, readFileSync} from 'node:fs';
import test from 'node:test';
import {brand} from './brand.js';
import {SERVED, TEXT_FILES, manifest, read, render, renamed, word} from '../../../brand/render.mjs';

const WEB = new URL('../../', import.meta.url);
const bytes = path => readFileSync(new URL(path, WEB));
const master = name => readFileSync(new URL('../brand/' + name, WEB));

test('every file made from brand.json is up to date', () => {
  for (const [path, made] of Object.entries(render(master, bytes))) {
    assert.ok(made.equals(bytes(path)), `web/${path} is out of date: run node brand/apply.mjs`);
  }
  for (const path of TEXT_FILES) assert.match(bytes(path).toString(), word(brand.name), `web/${path} shows the name`);
  assert.match(bytes('landing/landing.html').toString(), word(brand.tagline));
});

test('a new name reaches every plain-text file, and names websites use stay', () => {
  const made = render(name => name === 'brand.json'
    ? Buffer.from(JSON.stringify({...brand, name: 'Fresh Name', short_name: 'Fresh', tagline: 'something new', theme_color: '#123456'})) : master(name), bytes);
  for (const path of [...TEXT_FILES, 'manifest.webmanifest', SERVED + 'brand.js']) {
    const text = made[path].toString();
    assert.ok(text.includes('Fresh Name') && !word(brand.name).test(text), path);
  }
  assert.ok(made['embed/loader.js'].includes('window.WebAgentWidget'));
  assert.ok(made['landing/landing.html'].includes('Fresh Name — something new'));
  const {short_name, theme_color, icons} = JSON.parse(made['manifest.webmanifest']);
  assert.deepEqual([short_name, theme_color, icons], ['Fresh', '#123456', JSON.parse(bytes('manifest.webmanifest')).icons]);
});

test('every page people open by its address has the tab icon', () => {
  const pages = [...TEXT_FILES.filter(path => path.endsWith('.html')), 'browser-extension/privacy.html', 'connect/connect.html', 'handover/handover.html'];
  for (const path of pages) assert.match(bytes(path).toString(), /<link rel="icon"[^>]*brand\/logo\.svg/, `web/${path}`);
});

test('a name is replaced only as a whole word', () => {
  const from = {name: 'A.B', tagline: 'old'}, to = {name: '$& C', tagline: 'new'};
  assert.equal(renamed('A.B, A.Bs, AxB, old', from, to), '$& C, A.Bs, AxB, new');
});

test('a value that could break a page is refused', () => {
  for (const wrong of [{name: ''}, {name: "It's"}, {short_name: '<b>'}, {tagline: 'a "quote"'}, {theme_color: 'red'},
    {site: 'http://example.com'}, {app: 'https://example.com/'}, {app: 'https://example.com"'}, {source: 'example.com/code'}]) {
    assert.throws(() => read(JSON.stringify({...brand, ...wrong})), /brand\.json/, JSON.stringify(wrong));
  }
  assert.ok(manifest('{"id":"/app"}', brand).startsWith('{\n  "id": "/app"'));
});

// The names a page may still spell out: the extension's sources use WebAgent as the placeholder
// its packing replaces, and the bridge program installs into folders of this name.
const PLACES = [/^browser-extension\//, /^vendor\//, /^shared-assets\/brand\//, /\.test\.(mjs|cjs)$/];
const FOLDERS = /Application Support\/WebAgent Bridge|%LOCALAPPDATA%\\\\WebAgent\\\\Bridge/g;

test('no page types the product name; scripts take it from brand.js', () => {
  const typed = [];
  for (const path of readdirSync(WEB, {recursive: true}).map(String).sort()) {
    if (!/\.(js|html|css|json|webmanifest)$/.test(path) || TEXT_FILES.includes(path) || path === 'manifest.webmanifest' || PLACES.some(place => place.test(path))) continue;
    // Whole-line and block comments are not shown to anyone.
    const text = bytes(path).toString().replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '').replace(FOLDERS, '');
    if (word(brand.name).test(text) || word('WebAgent').test(text)) typed.push(path);
  }
  assert.deepEqual(typed, [], 'import {brand} from web/shared-assets/brand/brand.js instead of typing the name');
});
