// Who has control of a tab (control.js), with a clock of its own.
import test from 'node:test';
import assert from 'node:assert/strict';
import { POINTED, SCROLL_MS, createControl } from './control.js';

function made(...chats) {
  let time = 1_000_000;
  const tabs = chats.map((chat, at) => ({ id: at + 1, chat, control: null, pointing: false, refs: new Map([[1, 'a'], [POINTED + 5, 'b']]) }));
  const control = createControl({ tabs: () => tabs, now: () => time });
  return { tabs, control, pass: (ms) => { time += ms; } };
}

test('nothing is taken over while no run of the chat is going on', () => {
  const { tabs: [tab, own], control, pass } = made('s', '');
  control.stepIn(tab, 'act');
  control.stepIn(own, 'act');
  assert.equal(control.shown(tab), null);
  control.runs([{ id: 's', live: true }]);
  assert.equal(control.shown(tab).who, 'agent');
  control.runs([{ id: 's', live: false }]);
  assert.equal(control.shown(tab), null);
  // A call comes before the page hears of its run; a chat that is not on the page is known by its calls alone.
  pass(10);
  control.called('s');
  assert.equal(control.shown(tab).who, 'agent');
  pass(61_000);
  assert.equal(control.shown(tab), null);
});

test('scrolling passes by itself, a press or a key does not', () => {
  const { tabs: [tab, other], control, pass } = made('s', 's');
  control.runs([{ id: 's', live: true }]);
  control.stepIn(tab, 'scroll');
  pass(SCROLL_MS - 1);
  assert.equal(control.holder(tab), 'scroll');
  control.stepIn(tab, 'scroll');
  pass(SCROLL_MS - 1);
  assert.ok(control.holds(tab), 'counted from the last scroll');
  assert.ok(!control.holds(other), 'only that tab');
  pass(1);
  assert.ok(!control.holds(tab));
  assert.equal(tab.refs.size, 2);
  control.stepIn(tab, 'scroll');
  control.stepIn(tab, 'act');
  control.stepIn(tab, 'scroll');
  pass(3_600_000);
  assert.equal(control.holder(tab), 'person');
  control.runs([{ id: 's', live: false }]);
  assert.equal(control.holder(tab), 'person', 'also after the run');
  control.back(tab);
  assert.deepEqual([...tab.refs.keys()], [POINTED + 5]);
  assert.equal(tab.unread, true);
});

test('pointing holds the tab until it ends; a take-over stays', () => {
  const { tabs: [tab], control } = made('s');
  control.runs([{ id: 's', live: true }]);
  tab.pointing = true;
  control.stepIn(tab, 'scroll');
  assert.equal(control.holder(tab), 'point');
  tab.pointing = false;
  assert.equal(control.holder(tab), '', 'scrolling there leaves nothing behind');
  control.stepIn(tab, 'act');
  tab.pointing = true;
  assert.equal(control.holder(tab), 'person');
  tab.pointing = false;
  assert.equal(control.holder(tab), 'person');
});

test('a message in the chat gives its tabs back, from here or from another window', () => {
  const { tabs: [one, two, other], control, pass } = made('s', 's', 't');
  control.runs([{ id: 's', live: true }, { id: 't', live: true }]);
  const all = () => [one, two, other].map((tab) => control.holder(tab) || '-').join(' ');
  const take = () => { for (const tab of [one, two, other]) control.stepIn(tab, 'act'); };
  take();
  control.sent('s');
  assert.equal(all(), '- - person');
  // The message that started the run is older than the take-over, however late it is told.
  control.back(other);
  pass(5000);
  take();
  control.heard('s', { seq: 7, age: 6 });
  assert.equal(all(), 'person person person');
  pass(10_000);
  control.heard('s', { seq: 7, age: 16 });
  control.heard('s', null);
  assert.equal(all(), 'person person person');
  control.heard('s', { seq: 9, age: 3 });
  assert.equal(all(), '- - person');
  // Seconds are whole: one right after the take-over may look a little older.
  take();
  pass(300);
  control.heard('s', { seq: 9, age: 4 });
  assert.equal(control.holder(one), 'person');
  control.heard('s', { seq: 10, age: 1 });
  assert.equal(control.holder(one), '');
});

test('the line of the agent is shown until the tab is given back, and stays when the person acts', () => {
  const { tabs: [tab], control } = made('s');
  control.called('s');
  control.yourTurn(tab, '  Type the\n code ');
  control.stepIn(tab, 'act');
  assert.deepEqual(control.shown(tab), { who: 'person', line: 'Type the code', look: null });
  control.back(tab);
  assert.equal(control.shown(tab).line, '');
});

test('a message sent from here before the person stepped in gives nothing back', () => {
  const { tabs: [tab], control, pass } = made('s');
  control.called('s');
  control.heard('s', { seq: 3, age: 20 });
  control.sent('s');
  pass(1500);
  control.stepIn(tab, 'act');
  pass(200);
  control.heard('s', { seq: 4, age: 1 });
  assert.equal(control.holder(tab), 'person');
  pass(4000);
  control.heard('s', { seq: 5, age: 0 });
  assert.equal(control.holder(tab), '', 'a later one from another window does');
});

test('the age of a message counts from when it was told', () => {
  const { tabs: [tab], control, pass } = made('s');
  control.called('s');
  const message = { seq: 4, age: 0, got: 1_000_000 };
  pass(3000);
  control.stepIn(tab, 'act');
  pass(9000);
  control.heard('s', message);
  assert.equal(control.holder(tab), 'person');
});
