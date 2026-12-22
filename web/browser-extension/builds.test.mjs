import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import test from 'node:test';
import {BUILDS} from './builds.js';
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
  for (const method of new Set([...read('core.js').matchAll(/driver\.(\w+)\(/g)].map(m => m[1]))) {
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
