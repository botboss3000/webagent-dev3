import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {BUILDS} from './builds.js';

const read = name => readFileSync(new URL('./' + name, import.meta.url), 'utf8');

test('both downloads hold the side panel and declare it', () => {
  for (const [browser, key, field] of [['chrome', 'side_panel', 'default_path'], ['firefox', 'sidebar_action', 'default_panel']]) {
    const page = JSON.parse(read(`manifest.${browser}.json`))[key][field];
    assert.ok(BUILDS[browser].files[page] && BUILDS[browser].files['chat.js'], browser);
  }
});

test('the panel never hands the device secret to the page and trusts only its own frame', () => {
  const source = read('chat.js');
  assert.doesNotMatch(source, /secret:|storage\.local|Bearer/);
  assert.match(source, /event\.source !== frame\.contentWindow \|\| event\.origin !== app/);
  // link-state answers any of the extension's own pages: it must not carry the secret either.
  const reply = read('core.js').match(/type === 'link-state'\) \{[\s\S]*?\n    \}/)[0];
  assert.doesNotMatch(reply, /secret/);
});

test('nothing is awaited between the click and opening the panel', () => {
  const click = read('popup.js').match(/\$\('chat'\)\.onclick = async \(\) => \{([\s\S]*?)\n\};/)[1];
  assert.equal(click.indexOf('await'), click.indexOf('await chrome.sidePanel.open'));
});
