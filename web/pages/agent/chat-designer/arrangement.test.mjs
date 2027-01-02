import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {accepts, dropArrangement, joinDetails, keepArrangement, keepDetails, levelHas, lookOnly, move, pickStyle, places, removable, setDetails, setLevel, step, warehouse, withArrange, withoutDetails, withWidgetLayout} from './arrangement.js';
import {draftEffective, draftPatch, getAt} from '../../../components/appearance/appearance-model.js';
import {layOver} from '../../../components/appearance/appearance-model.js';

// The app's chat files and catalogue as they stood when this was written: the page tests run without
// config/. The server's tests hold the live ones to the same rule (chat/src/controls.rs).
const {files, catalogue} = JSON.parse(await readFile(new URL('./arrangement.fixture.json', import.meta.url), 'utf8'));
const inherited = {components: {}};
for (const file of files) for (const [name, keys] of Object.entries(file.components)) {
  const pick = layer => Object.fromEntries(keys.filter(key => layer[key] !== undefined).map(key => [key, layer[key]]));
  inherited.components[name] = Object.fromEntries(['common', 'desktop', 'mobile', 'widget'].map(layer => [layer, layer === 'common' ? pick(file.common) : layOver(pick(file.common), pick(file[layer] || {}))]));
}
const state = draft => ({inherited, effective: draftEffective(inherited, draft)});
const at = {view: 'desktop', stage: 'idle'};
const where = (draft, group, id, view = 'desktop', stage = 'idle') => places(state(draft).effective, view, stage).filter(place => place.group === group && place.ids.includes(id)).map(place => place.key);

test('every placed control is in the catalogue and has one place in its group', () => {
  for (const view of ['desktop', 'mobile', 'widget']) for (const stage of ['idle', 'compact', 'primary']) {
    const seen = new Set();
    for (const place of places(state({}).effective, view, stage)) for (const id of place.ids) {
      assert.ok(catalogue.controls[place.group][id], place.group + '.' + id);
      assert.ok(!seen.has(place.group + id), 'twice: ' + id);
      seen.add(place.group + id);
    }
  }
});

test('a control moves between places and leaves the old one, in every stage', () => {
  const draft = {};
  assert.equal(move(draft, state(draft), at, 'mode', 'chat', 'header/bar:1:left'), true);
  assert.deepEqual(where(draft, 'chat', 'mode'), ['header/bar:1:left']);
  assert.deepEqual(where(draft, 'chat', 'session-title'), ['header/bar:1:right'], 'the rest of the header stays');
  assert.equal(move(draft, state(draft), at, 'mode', 'chat', 'composer/bar:2:left', 0), true);
  for (const stage of ['idle', 'compact', 'primary']) assert.deepEqual(where(draft, 'chat', 'mode', 'desktop', stage), ['composer/bar:2:left'], stage);
  assert.equal(move(draft, state(draft), at, 'mode', 'chat', null), true);
  assert.ok(warehouse(places(state(draft).effective, 'desktop', 'idle'), catalogue, 'chat').includes('mode'));
  assert.deepEqual(where(draft, 'chat', 'mode', 'desktop', 'primary'), []);
  // The phone and the website keep the controls the app gives them there.
  assert.deepEqual(where(draft, 'chat', 'sidebar', 'mobile'), ['header/bar:1:left']);
});

test('a move for one layout leaves the others as they are', () => {
  const draft = {};
  const before = where(draft, 'chat', 'mode', 'widget');
  assert.equal(move(draft, state(draft), {...at, only: true}, 'mode', 'chat', 'header/bar:1:left'), true);
  assert.deepEqual(where(draft, 'chat', 'mode'), ['header/bar:1:left']);
  assert.deepEqual(where(draft, 'chat', 'mode', 'widget'), before);
  assert.deepEqual([draft.header.common, draft.controls?.common], [undefined, undefined]);
});

test('places take only what they can draw, and what the chat needs stays', () => {
  const draft = {};
  assert.equal(move(draft, state(draft), at, 'send', 'chat', null), false);
  assert.equal(move(draft, state(draft), at, 'send', 'chat', 'options'), false);
  assert.equal(move(draft, state(draft), at, 'cost', 'mine', 'mine'), false, 'a fact is a More row');
  const all = places(state(draft).effective, 'desktop', 'idle');
  assert.equal(removable(all, 'session-title', 'chat', 'desktop'), false);
  assert.equal(removable(all, 'session-title', 'chat', 'widget'), true);
  assert.equal(accepts(all.find(place => place.key === 'swipe'), 'pin', 'menu'), false, 'the menu and the swipe are separate');
  assert.deepEqual(draft, {});
});

test('Share, Request help and People move within the header but never leave it', () => {
  const draft = {};
  assert.deepEqual(where(draft, 'chat', 'share'), ['header/bar:2:right']);
  assert.equal(move(draft, state(draft), at, 'share', 'chat', null), false);
  assert.equal(move(draft, state(draft), at, 'share', 'chat', 'composer/bar:2:left'), false);
  assert.equal(move(draft, state(draft), at, 'share', 'chat', 'options'), false);
  assert.equal(move(draft, state(draft), at, 'share', 'chat', 'header/bar:1:left'), true);
  assert.deepEqual([where(draft, 'chat', 'share'), where(draft, 'chat', 'people')], [['header/bar:1:left'], ['header/bar:2:right']]);
  assert.equal(move(draft, state(draft), at, 'request-help', 'chat', null), false);
  assert.equal(move(draft, state(draft), at, 'request-help', 'chat', 'header/bar:3:center'), true);
  assert.deepEqual(where(draft, 'chat', 'request-help'), ['header/bar:3:center']);
  // Rows that leave the buttons out show them where the server puts them back, in a website's chat too.
  const old = {header: {common: {rows: [{left: ['agent-name'], center: [], right: []}]}}};
  const all = view => places(state(old).effective, view, 'idle');
  for (const view of ['desktop', 'mobile', 'widget']) {
    assert.deepEqual(all(view).find(place => place.key === 'header/bar:2:right').ids, ['share', 'request-help', 'people'], view);
    assert.ok(!warehouse(all(view), catalogue, 'chat').some(id => ['share', 'request-help', 'people'].includes(id)), view);
  }
  const site = {};
  const widget = {view: 'widget', stage: 'idle'};
  assert.equal(move(site, state(site), widget, 'share', 'chat', null), false, 'nor in a website chat');
  assert.equal(move(site, state(site), widget, 'share', 'chat', 'header/bar:1:left'), true);
  assert.deepEqual(where(site, 'chat', 'share', 'widget'), ['header/bar:1:left']);
  assert.equal(move(old, state(old), at, 'people', 'chat', 'header/bar:1:left', 0), true);
  assert.deepEqual(old.header.common.rows.map(row => [row.left, row.right]), [[['people', 'agent-name'], []], [[], ['share', 'request-help']], [[], []]]);
});

test('order changes stay in their list', () => {
  const draft = {};
  assert.equal(step(draft, state(draft), at, 'archive', 'swipe', -1), true);
  assert.deepEqual(getAt(draft, ['sessions', 'common', 'swipe', 'order']), ['pin', 'archive', 'rename']);
  assert.equal(step(draft, state(draft), at, 'pin', 'swipe', -1), false);
  assert.deepEqual(where(draft, 'menu', 'archive'), ['menu']);
});

test('the launcher corners hold one control each', () => {
  const draft = {};
  const spot = {view: 'widget', stage: 'idle'};
  assert.equal(move(draft, state(draft), spot, 'open_all', 'launcher', null), true);
  assert.deepEqual(where(draft, 'launcher', 'open_all', 'widget'), []);
  assert.equal(move(draft, state(draft), spot, 'sessions', 'launcher', 'launcher/bottom_right'), true);
  assert.deepEqual(where(draft, 'launcher', 'sessions', 'widget'), ['launcher/bottom_right']);
});

test('a chat style and the app’s look leave the website chat’s layout and size alone', () => {
  const own = {'widget.layout': {widget: {layout: 'panel', panel: {width: 35, width_unit: '%'}}},
    'widget.window': {widget: {window: {height: 700, height_unit: 'px', radius: 4}}}, sessions: {common: {menu: {order: ['pin']}}}};
  const size = {'widget.layout': own['widget.layout'], 'widget.window': {widget: {window: {height: 700, height_unit: 'px'}}}};
  assert.deepEqual(lookOnly(own), {'widget.window': {widget: {window: {radius: 4}}}});
  assert.deepEqual(withWidgetLayout({}, own), size);
  assert.deepEqual(withWidgetLayout(own), {'widget.window': {widget: {window: {radius: 4}}}, sessions: own.sessions});
  assert.deepEqual(keepArrangement({header: {common: {band: {gap_px: 9}}}}, own), {header: {common: {band: {gap_px: 9}}}, ...size, sessions: own.sessions});
  assert.deepEqual(dropArrangement(own), {'widget.layout': own['widget.layout'], 'widget.window': own['widget.window']});
});

test('a chat style and a controls preset leave the session shelf’s views alone', () => {
  const own = {sessions: {common: {menu: {order: ['pin']}, views: {first: 'list'}}}}, views = {sessions: {common: {views: {first: 'list'}}}};
  assert.deepEqual(dropArrangement(own), views);
  assert.deepEqual(pickStyle({header: {common: {band: {gap_px: 9}}}}, views), {header: {common: {band: {gap_px: 9}}}, ...views});
  assert.deepEqual(lookOnly(own), {});
});

test('a style keeps the arrangement and an arrangement keeps the style', () => {
  const own = {header: {common: {rows: [{left: ['mode']}], band: {gap_px: 4}}}, sessions: {common: {menu: {order: ['pin']}}}};
  assert.deepEqual(lookOnly(own), {header: {common: {band: {gap_px: 4}}}});
  const next = keepArrangement({header: {common: {rows: [{center: ['agent-name']}], band: {gap_px: 9}}}}, own);
  assert.deepEqual(next, {header: {common: {rows: [{left: ['mode']}], band: {gap_px: 9}}}, sessions: own.sessions});
});

test('a picked style brings its layout, unless the agent arranged its own', () => {
  const style = (left, gap) => ({header: {common: {rows: [{left: [left]}], band: {gap_px: gap}}}, composer: {common: {idle: {rows: {1: {right: ['send']}}}}}});
  const [first, second] = [style('agent-avatar', 4), style('agent-name', 9)];
  const styles = [first, second];
  assert.deepEqual(pickStyle(first, {}, styles), first, 'an agent with nothing of its own gets the whole style');
  // Saved values come back with their keys in another order.
  const saved = {composer: first.composer, header: {common: {band: {gap_px: 4}, rows: [{left: ['agent-avatar']}]}}};
  assert.deepEqual(pickStyle(second, saved, styles), second, 'one style replaces another whole');
  assert.deepEqual(pickStyle({}, second, styles), {}, "the app's look takes a style's layout off");
  const own = {header: {common: {rows: [{left: ['mode']}], band: {gap_px: 1}}}, sessions: {common: {menu: {order: ['pin']}}}};
  const kept = pickStyle(second, own, styles);
  assert.deepEqual(kept.header, {common: {rows: [{left: ['mode']}], band: {gap_px: 9}}}, 'its own rows stay under the new look');
  assert.equal(kept.composer, undefined, 'and the style never places a control twice');
  assert.deepEqual(pickStyle(second, {sessions: own.sessions}, styles), {...second, sessions: own.sessions}, 'an own session menu keeps the style\'s header');
});

test('a level has what names it or a level below, and hiding goes down the ladder', () => {
  const order = ['operator', 'level_lead', 'member', 'visitor'];
  const record = {setup: 'standard', who: {}};
  assert.equal(levelHas(catalogue, record, order, 'member', 'chat.mode'), true);
  assert.equal(levelHas(catalogue, record, order, 'level_lead', 'chat.mode'), true);
  assert.equal(levelHas(catalogue, record, order, 'visitor', 'chat.mode'), false);
  setLevel(record, order, 'member', 'chat.mode', false);
  assert.equal(record.who['chat.mode'], 'level_lead');
  assert.equal(levelHas(catalogue, record, order, 'member', 'chat.mode'), false);
  setLevel(record, order, 'visitor', 'chat.mode', true);
  assert.equal(levelHas(catalogue, record, order, 'member', 'chat.mode'), true);
  assert.equal(levelHas(catalogue, {setup: 'standard', who: {'chat.mode': 'level_gone'}}, order, 'level_lead', 'chat.mode'), false);
});

test('the simple setup starts a website chat with New session and no session list', () => {
  const simple = withArrange(inherited, catalogue.setups.simple.arrange);
  const ids = places(draftEffective(simple, {}), 'widget', 'idle').filter(place => place.area === 'header').flatMap(place => place.ids);
  assert.deepEqual(ids, ['agent-name', 'new-session', 'share', 'request-help', 'people']);
});

test('an avatar and a name side by side become the one agent details control', () => {
  const pair = text => ({header: {common: {controls: {'agent-avatar': {size_px: 36}, 'agent-name': {dot: false, ...text}, default: {size_px: 30}}, rows: [{left: ['agent-avatar', 'agent-name'], center: [], right: ['session-title']}]},
    widget: {rows: [{left: ['window-grip', 'agent-avatar', 'agent-name'], center: [], right: []}]}}});
  assert.deepEqual(joinDetails(pair({subtitle: 'Here to help'})), {header: {common: {controls: {default: {size_px: 30}, 'agent-details': {size_px: 36, subtitle: 'Here to help'}}, rows: [{left: ['agent-details'], center: [], right: ['session-title']}]},
    widget: {rows: [{left: ['window-grip', 'agent-details'], center: [], right: []}]}}});
  assert.equal(joinDetails(pair({})).header.common.controls['agent-details'].description, false, 'no line before, none after');
  assert.deepEqual(joinDetails({header: {widget: {rows: [{center: ['agent-name']}]}}}), {header: {common: {controls: {'agent-details': {avatar: false, description: false}}}, widget: {rows: [{center: ['agent-details']}]}}});
  // Saving it takes the two older controls' settings away.
  assert.deepEqual(draftPatch(pair({}), joinDetails(pair({}))).header.common.controls, {'agent-avatar': null, 'agent-name': null, 'agent-details': {size_px: 36, description: false}});
  // Apart, in one layout only, or with a setting the one control has no place for: as it was.
  for (const own of [{header: {common: {rows: [{left: ['agent-avatar'], center: ['agent-name']}]}}}, {header: {common: {rows: [{left: ['agent-name', 'agent-avatar']}]}}},
    {header: {common: {rows: [{left: ['agent-avatar', 'agent-name']}]}, widget: {rows: [{center: ['agent-name']}]}}},
    {header: {common: {rows: [{left: ['agent-name']}], controls: {'agent-name': {space_px: 4}}}}}, {header: {common: {band: {gap_px: 2}}}}, {}]) assert.equal(joinDetails(own), own);
  // An agent saved with a style as it was is still that style, and another style replaces it whole.
  const style = {header: {common: {controls: {'agent-details': {size_px: 36}, default: {size_px: 30}}, rows: joinDetails(pair({})).header.common.rows}, widget: joinDetails(pair({})).header.widget}};
  assert.deepEqual(lookOnly(joinDetails(pair({subtitle: 'Here to help'}))), lookOnly(style));
  assert.deepEqual(pickStyle({header: {common: {band: {gap_px: 9}}}}, pair({subtitle: 'Here to help'}), [style]), {header: {common: {band: {gap_px: 9}}}});
});

test('the one control looks the same in each layout, whatever one layout has of its own', () => {
  const joined = (common, own) => {
    const draft = joinDetails({header: {common: {rows: [{left: ['agent-avatar', 'agent-name']}], ...(common && {controls: {'agent-name': common}})}, mobile: {controls: {'agent-name': own}}}});
    const {components} = draftEffective(inherited, draft), of = view => components.header[view].controls['agent-details'];
    // As the control reads them: with the description off, no line shows at all.
    const line = view => (of(view).description === false ? '' : of(view).subtitle || 'the description');
    return {desktop: [line('desktop'), of('desktop').dot === true], mobile: [line('mobile'), of('mobile').dot === true]};
  };
  assert.deepEqual(joined(null, {subtitle: 'Quick'}), {desktop: ['', false], mobile: ['Quick', false]});
  assert.deepEqual(joined({subtitle: 'Hello'}, {subtitle: {$none: true}}), {desktop: ['Hello', false], mobile: ['', false]});
  assert.deepEqual(joined({subtitle: 'Hello'}, {subtitle: 'Quick'}), {desktop: ['Hello', false], mobile: ['Quick', false]});
  assert.deepEqual(joined({dot: true}, {dot: false}), {desktop: ['', true], mobile: ['', false]});
  assert.deepEqual(joined({dot: false}, {dot: true}), {desktop: ['', false], mobile: ['', true]});
});

test('a picked style leaves an older avatar and name two controls', () => {
  // The page leaves them two where the agent says who has them (startOf in designer.js); a style must not join them either.
  const own = {header: {common: {rows: [{left: ['agent-avatar', 'agent-name'], right: ['mode']}]}}};
  assert.deepEqual(pickStyle({header: {common: {band: {gap_px: 9}}}}, own, [], inherited), {header: {common: {rows: own.header.common.rows, band: {gap_px: 9}}}});
});

test('one switch puts the agent details in every header and takes them out', () => {
  const draft = {}, resolve = () => draftEffective(inherited, draft);
  const state = {effective: resolve(), inherited, record: {setup: 'standard', who: {}}};
  const left = view => places(resolve(), view, 'idle').find(place => place.key === 'header/bar:1:left').ids;
  setDetails(draft, state, resolve, true);
  for (const view of ['desktop', 'mobile', 'widget']) assert.equal(left(view).filter(id => id === 'agent-details').length, 1, view);
  assert.deepEqual(left('mobile'), ['sidebar', 'agent-details'], 'after the sidebar button');
  const once = structuredClone(draft);
  setDetails(draft, state, resolve, true);
  assert.deepEqual(draft, once);
  setDetails(draft, state, resolve, false);
  for (const view of ['desktop', 'mobile', 'widget']) assert.ok(!left(view).includes('agent-details'), view);
});

test('the one control takes the place of the two it holds, which are not offered again', () => {
  const draft = {header: {common: {rows: [{left: ['agent-avatar'], center: ['agent-name'], right: ['session-title']}]}}}, now = draftEffective(inherited, draft);
  assert.equal(move(draft, {effective: now, inherited}, {view: 'desktop', stage: 'idle'}, 'agent-details', 'chat', 'header/bar:1:left'), true);
  assert.deepEqual(draft.header.common.rows[0], {left: ['agent-details'], center: [], right: ['session-title']});
  const free = warehouse(places(draftEffective(inherited, {}), 'desktop', 'idle'), catalogue, 'chat');
  assert.ok(free.includes('agent-details') && !free.includes('agent-name') && !free.includes('agent-avatar'));
});

test('no style brings the agent details, and no style takes them out', async () => {
  const dir = new URL('../../new-agent/templates/', import.meta.url), read = async name => JSON.parse(await readFile(new URL(name + '.json', dir), 'utf8'));
  const styles = Object.fromEntries(await Promise.all((await read('index')).templates.map(async ({id}) => [id, (await read(id)).overlay]))), all = Object.values(styles);
  const views = ['desktop', 'mobile', 'widget'], ids = (draft, view) => places(draftEffective(inherited, draft), view, 'idle').filter(place => place.area === 'header').flatMap(place => place.ids);
  const pick = (id, from) => pickStyle(id ? styles[id] : {}, from, all, inherited);
  const add = (from, only) => { const draft = structuredClone(from); setDetails(draft, {inherited, record: {who: {}}}, () => draftEffective(inherited, draft), true, only); return draft; };
  for (const [id, style] of Object.entries(styles)) for (const view of views) {
    const has = ids(pick(id, {}), view);
    assert.ok(!has.some(one => ['agent-details', 'agent-name', 'agent-avatar'].includes(one)), id + ' ' + view);
    assert.ok(has.includes(view === 'widget' ? 'session-button' : 'session-title'), id + ' ' + view);
    // Added by hand under this style, they go along to the next one, which brings all else of its own.
    const added = add(style), next = pick('fernhill-animal-clinic', added);
    assert.equal(ids(next, view).filter(one => one === 'agent-details').length, 1, id + ' ' + view);
    assert.deepEqual(next.composer, styles['fernhill-animal-clinic'].composer, id);
  }
  // The same from the app's own look, and back to it.
  const own = add({}), bayview = pick('bayview-library', own);
  assert.deepEqual(bayview.composer, styles['bayview-library'].composer);
  assert.deepEqual(ids(bayview, 'mobile').slice(0, 2), ['sidebar', 'agent-details']);
  for (const view of views) assert.ok(ids(pick('', bayview), view).includes('agent-details'), view);
  // In one layout only, with what they show; a place of their own among controls the agent arranged stays.
  const phone = add({header: {common: {controls: {'agent-details': {avatar: false, subtitle: 'Here to help'}}}}}, ['mobile']), kept = pick('bayview-library', phone);
  assert.deepEqual(views.map(view => ids(kept, view).includes('agent-details')), [false, true, false]);
  assert.deepEqual([kept.header.common.controls['agent-details'].avatar, kept.header.common.controls['agent-details'].subtitle, kept.header.common.controls['agent-details'].size_px], [false, 'Here to help', 36]);
  const moved = {header: {common: {rows: [{left: ['new-session'], center: ['agent-details'], right: ['session-title']}]}}};
  assert.deepEqual(pick('bayview-library', moved).header.common.rows[0], moved.header.common.rows[0]);
  // The header's own style chips bring rows too: the details stay, and the header is still known as that style.
  const chip = keepDetails(structuredClone(styles['basil-ember']), own, inherited);
  for (const view of views) assert.equal(ids(chip, view).filter(one => one === 'agent-details').length, 1, view);
  assert.deepEqual(withoutDetails(chip).header, styles['basil-ember'].header);
  // A chat saved with a style from when it brought the two older controls.
  const old = structuredClone(styles['bayview-library']);
  for (const layer of Object.values(old.header)) if (layer.rows) layer.rows[0].left.push('agent-avatar', 'agent-name');
  old.header.common.controls['agent-avatar'] = old.header.common.controls['agent-details']; delete old.header.common.controls['agent-details'];
  old.header.common.controls['agent-name'] = {dot: false, subtitle: 'Ask a librarian, any time'};
  const later = pick('fernhill-animal-clinic', joinDetails(old));
  assert.deepEqual(later.composer, styles['fernhill-animal-clinic'].composer);
  for (const view of views) assert.ok(ids(later, view).includes('agent-details'), view);
  assert.deepEqual(lookOnly(joinDetails(old)), lookOnly(styles['bayview-library']), 'and is still known as that style');
});
