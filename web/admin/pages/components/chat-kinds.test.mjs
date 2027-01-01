// The Components page shows every kind of message, question and approval card the chat can draw. The kinds
// are read from the chat's own code, so a new one without an example fails here.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { KINDS, kindOf } from '../../../chat/messages/row-kinds.js';
import { sampleMessages } from './chat-sample-data.js';

const CHAT = new URL('../../../chat/', import.meta.url);
const read = (path, base = CHAT) => readFile(new URL(path, base), 'utf8');
const panels = await read('chat-panels.js', import.meta.url);
const missing = (wanted, shown) => [...new Set(wanted)].filter((name) => !shown(name));

test('every kind of message has an example', () => {
  const drawn = new Set(sampleMessages().map(kindOf));
  assert.deepEqual(missing(Object.keys(KINDS), (kind) => drawn.has(kind)), [], 'add a look for this kind to chat-sample-data.js');
});

test('every panel above the message box has an example', async () => {
  const source = await read('core/chat-action-panel.js');
  const offered = [...source.matchAll(/return \{([^}]*)\}/g)].map(([, names]) => names).find((names) => names.includes('showTool'));
  const shows = offered.match(/\bshow\w+|\bconfirm\w+/g);
  assert.ok(shows.length > 5, 'the panel names what it can show');
  assert.deepEqual(missing(shows, (name) => panels.includes(`ui.${name}(`)), [], 'add an example to PANEL_VARIANTS in chat-panels.js');
});

test('every form of the approval card has an example', async () => {
  const source = await read('core/approval-card.js');
  const card = source.slice(source.indexOf('export function buildApprovalCard'));
  const fields = [...card.matchAll(/\bapproval\.(\w+)/g)].map(([, name]) => name);
  const tools = [...card.matchAll(/\bapproval\.name===?'(\w+)'/g)].map(([, name]) => name);
  assert.ok(fields.length > 10 && tools.length > 1, 'the card reads the approval it draws');
  assert.deepEqual(missing(fields, (name) => new RegExp(`\\b${name}\\b`).test(panels)), [], 'add an approval with this field to PANEL_VARIANTS');
  assert.deepEqual(missing(tools, (name) => panels.includes(`'${name}'`)), [], 'add an approval of this tool to PANEL_VARIANTS');
});

test('every type of question and panel an agent can present has an example', async () => {
  const source = await read('panels/panels.js');
  const render = source.slice(source.indexOf('function render('), source.indexOf('function renderAudit('));
  const [, listed] = render.match(/!\[([^\]]*)\]\.includes\(spec\.type\)/);
  const types = [...listed.matchAll(/'(\w+)'/g), ...render.matchAll(/spec\.type === '(\w+)'/g)].map(([, type]) => type);
  assert.ok(types.length > 5 && types.includes('audit_card'), 'the panel names the types it draws');
  assert.deepEqual(missing(types, (type) => panels.includes(`presented('${type}'`)), [], 'add an example of this type to presentedPanels in chat-panels.js');
});

test('every file of the chat that makes a card of its own has an example', async () => {
  // The card's own code, the experiments, and the presented panels, which the test above covers.
  const apart = /^(core\/(approval-card|chat-action-panel)\.js|lab\/|panels\/panels\.js)/;
  const samples = panels + await read('chat-parts.js', import.meta.url);
  const files = (await readdir(CHAT, { recursive: true })).filter((path) => /\.js$/.test(path) && !apart.test(path));
  const makers = [];
  for (const path of files) if (/\b(createChatAction|buildApprovalCard)\(/.test(await read(path))) makers.push(path);
  assert.ok(makers.length > 2, 'the files that make cards are found');
  assert.deepEqual(missing(makers, (path) => samples.includes(`'${path}'`)), [], 'draw this card in chat-panels.js');
});
