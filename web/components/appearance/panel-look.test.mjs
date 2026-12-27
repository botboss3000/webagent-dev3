// A panel put on <body> by the chat or a shared component must say whose look it takes
// (panel-look.js), or be listed here with the reason it has no look.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readdir, readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const NO_LOOK = {
  'chat/screen-awake/screen-awake.js': 'a black cover over the whole screen',
  'chat/controls/attach/attach.js': 'a hidden file field',
  'chat/core/approval-card.js': 'a hidden field for copying text',
  'chat/core/chat-action-panel.js': 'the notification area, which takes the look when it is applied',
  'chat/preview/widget-preview.js': 'the website widget, a chat of its own',
  'components/session-menu/session-menu.js': 'a script element',
  'components/models/clipboard.js': 'a hidden field for copying text',
  'components/models/model-table.js': 'only on the app\'s Models pages',
};

async function scripts(dir) {
  const found = [];
  for (const entry of await readdir(path.join(WEB, dir), {withFileTypes: true})) {
    const name = `${dir}/${entry.name}`;
    if (entry.isDirectory()) found.push(...await scripts(name));
    else if (entry.name.endsWith('.js')) found.push(name);
  }
  return found;
}

test('every panel the chat or a shared component puts on the page says whose look it takes', async () => {
  const onBody = /document(?:Object)?\.body\.(?:append|appendChild|prepend|insertBefore|insertAdjacentElement)\(/;
  const silent = [], opens = [];
  for (const file of [...await scripts('chat'), ...await scripts('components')]) {
    const text = await readFile(path.join(WEB, file), 'utf8');
    if (!onBody.test(text)) continue;
    opens.push(file);
    if (!text.includes('wearLook(') && !NO_LOOK[file]) silent.push(file);
  }
  assert.deepEqual(silent, [], 'call wearLook(panel, opener, kind) where the panel opens');
  assert.deepEqual(Object.keys(NO_LOOK).filter((file) => !opens.includes(file)), [], 'the list names only files that still do it');
});

test('a dialog the chat opens names what asked for it', async () => {
  for (const file of await scripts('chat')) {
    const text = await readFile(path.join(WEB, file), 'utf8');
    // Each call up to its closing brace; none of them nests another object.
    for (const [call] of text.matchAll(/\b(?:confirm|prompt|choice)Dialog\(\{[^]*?\}\)/g)) {
      assert.match(call, /\bfrom\b/, `${file}: pass \`from\` so the dialog takes the chat's look`);
    }
  }
});
