import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import test from 'node:test';
import {BUILDS, packed} from './builds.js';
import {driver as chromeDriver} from './driver-cdp.js';
import {driver as firefoxDriver} from './driver-dom.js';

const read = name => readFileSync(new URL(name, import.meta.url), 'utf8');

test('each build holds every file its manifest names, and only its own driver', () => {
  for (const [browser, build] of Object.entries(BUILDS)) {
    for (const source of Object.values(build.files)) assert.ok(existsSync(new URL(source, import.meta.url)), source);
    const manifest = JSON.parse(read(build.files['manifest.json']));
    const named = [...(manifest.background.scripts || [manifest.background.service_worker]),
      ...manifest.content_scripts.flatMap(script => script.js), manifest.action.default_popup];
    for (const name of named) assert.ok(name in build.files, `${browser}: ${name}`);
    // Files the shipped pages and background load at run time are packed too.
    for (const [page, script] of [['popup.html', 'popup.js'], ['confirm.html', 'confirm.js']]) {
      assert.ok(page in build.files && script in build.files, `${browser}: ${page}`);
    }
    const background = read(build.files[manifest.background.scripts?.[0] || manifest.background.service_worker]);
    for (const [, imported] of background.matchAll(/from '\.\/([^']+)'/g)) assert.ok(imported in build.files, imported);
  }
  assert.ok('driver-cdp.js' in BUILDS.chrome.files && !('driver-dom.js' in BUILDS.chrome.files));
  assert.ok('driver-dom.js' in BUILDS.firefox.files && 'page.js' in BUILDS.firefox.files && !('driver-cdp.js' in BUILDS.firefox.files));
  // The Firefox driver injects these into the agent's tab.
  for (const file of read('driver-dom.js').match(/FILES = \[([^\]]+)\]/)[1].match(/[\w.-]+\.js/g)) {
    assert.ok(file in BUILDS.firefox.files, file);
  }
});

test('the two manifests differ only where the browsers do', () => {
  const chrome = JSON.parse(read('manifest.chrome.json')), firefox = JSON.parse(read('manifest.firefox.json'));
  assert.equal(chrome.version, firefox.version);
  assert.deepEqual(chrome.content_scripts, firefox.content_scripts);
  assert.deepEqual(chrome.action, firefox.action);
  assert.ok(chrome.permissions.includes('debugger') && !firefox.permissions.includes('debugger'));
  // Firefox reads pages with content scripts, so it needs web access the debugger build does not.
  assert.ok(firefox.permissions.includes('scripting') && firefox.host_permissions.includes('<all_urls>'));
  assert.ok(!chrome.host_permissions.includes('<all_urls>'));
  assert.ok(firefox.browser_specific_settings.gecko.id && firefox.browser_specific_settings.gecko_android);
});

test('both drivers offer the same operations to the shared core', () => {
  const keys = driver => Object.keys(driver).sort();
  assert.deepEqual(keys(chromeDriver), keys(firefoxDriver));
  // Pinch and the page settings (0.18.0) only in Chrome: Firefox's driver says it has none, and core.js
  // refuses them there first.
  const chromeOnly = ['pinch', 'emulate'];
  for (const method of chromeOnly) assert.equal(firefoxDriver[method], null, method);
  for (const method of new Set([...read('core.js').matchAll(/driver\.(\w+)\(/g)].map(m => m[1]))) {
    if (chromeOnly.includes(method)) continue;
    assert.equal(typeof firefoxDriver[method], 'function', method);
  }
  // The shared core never calls the debugger itself.
  assert.doesNotMatch(read('core.js'), /chrome\.debugger/);
  assert.doesNotMatch(read('driver-dom.js') + read('page.js'), /chrome\.debugger/);
});

test('the content-script driver changes the page only through calls it never repeats', () => {
  const source = read('driver-dom.js');
  const repeatable = source.match(/REPEATABLE = new Set\(\[([^\]]+)\]\)/)[1];
  for (const method of ['click', 'insertText', 'key', 'scroll', 'prepareType', 'focus']) {
    assert.ok(!repeatable.includes(`'${method}'`), method);
  }
  // The overlay ignores untrusted events, so the driver's synthetic input never reads as the user's take-over.
  assert.match(read('overlay.js'), /if \(!event\.isTrusted \|\| userControl/);
});

test('a ref is acted on only when the latest read of that tab listed it', () => {
  const core = read('core.js');
  assert.match(core, /if \(args\.ref != null && !labels\.get\(tab\.id\)\?\.has\(args\.ref\)\)/);
  // Checked before any driver call that uses the ref.
  assert.ok(core.indexOf('labels.get(tab.id)?.has(args.ref)') < core.indexOf('pointAt(tab.id, args.ref'));
  // Typing into a drop-down picks an option in both drivers, never typing into another control.
  assert.match(read('driver-cdp.js'), /choosing\.set\(tabId/);
  assert.match(read('page.js'), /el\.tagName === 'SELECT'/);
});

test('one line renames the packed files, and the message names the app relies on stay', () => {
  const encode = text => new TextEncoder().encode(text), decode = bytes => new TextDecoder().decode(bytes);
  for (const {files} of Object.values(BUILDS)) {
    for (const source of Object.values(files).filter(name => !name.endsWith('.png'))) {
      const text = decode(packed(source, encode(read(source)), 'Newname'));
      assert.ok(!text.includes('WebAgent'), source);
      if (source.endsWith('.json')) JSON.parse(text);
    }
  }
  assert.match(decode(packed('link.js', encode(read('link.js')), 'Newname')), /'webagent-chat', EXTENSION = 'webagent-browser-extension'/);
  const icon = new Uint8Array([137, 80, 78, 71]);
  assert.equal(packed('icon-16.png', icon, 'Newname'), icon);
});

test('the packed manifests hold the brand\'s addresses', () => {
  for (const file of ['manifest.chrome.json', 'manifest.firefox.json']) {
    const text = new TextDecoder().decode(packed(file, new TextEncoder().encode(read(file)), 'Newname', {app: 'https://app.example.com', site: 'https://example.com'}));
    const manifest = JSON.parse(text);
    assert.equal(manifest.homepage_url, 'https://app.example.com');
    assert.deepEqual(manifest.content_scripts[0].matches, ['https://app.example.com/*', 'https://example.com/*']);
    assert.ok(!text.includes('webagent.live'), file);
    if (file.includes('chrome')) assert.deepEqual(manifest.host_permissions.slice(2), ['wss://app.example.com/*', 'wss://example.com/*']);
  }
});

test('every app site is linkable, off limits to the agent, and linked one at a time', () => {
  for (const file of ['manifest.chrome.json', 'manifest.firefox.json']) {
    const manifest = JSON.parse(read(file));
    assert.deepEqual(manifest.content_scripts[0].matches, ['https://dev.webagent.live/*', 'https://webagent.live/*']);
    for (const [size, icon] of Object.entries(manifest.icons)) {
      const png = readFileSync(new URL(BUILDS.chrome.files[icon], import.meta.url));
      assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [Number(size), Number(size)]);
    }
  }
  assert.equal(read('core.js').match(/\.\.\.APP_HOSTS, hostOf\(link/g).length, 2);
  assert.match(read('link.js'), /state\?\.origin === location\.origin && state\.user_id/);
  // The permanent Firefox ID names no brand, and the update list is for that ID.
  const {id} = JSON.parse(read('manifest.firefox.json')).browser_specific_settings.gecko;
  assert.match(id, /^\{[0-9a-f-]{36}\}$/);
  assert.deepEqual(Object.keys(JSON.parse(read('updates.json')).addons), [id]);
});

test('the build stops when the brand values are missing, instead of writing "undefined" addresses', () => {
  const bytes = new TextEncoder().encode('{"matches": ["https://dev.webagent.live/*"]}');
  assert.throws(() => packed('manifest.json', bytes, 'Name', {app: undefined, site: 'https://site.test'}), /brand values app are missing/);
  assert.throws(() => packed('core.js', bytes, '', {app: 'https://app.test', site: 'https://site.test'}), /brand values name are missing/);
  const made = new TextDecoder().decode(packed('manifest.json', bytes, 'Name', {app: 'https://app.test', site: 'https://site.test'}));
  assert.equal(made, '{"matches": ["https://app.test/*"]}');
  // Pictures are passed through untouched either way.
  const png = new Uint8Array([137, 80, 78, 71]);
  assert.equal(packed('icon-16.png', png, undefined, {}), png);
});
