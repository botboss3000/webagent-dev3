// Embedding Options: the agent's chat on websites. "Your Website" turns it on and lists the allowed
// websites (who may use it, and new guests a day, are on Members & Access); the code to add, the
// layout and size (widget-layout.js) and the page triggers (docs/widget-triggers.md) show while it is
// on. Every card's edits wait for the page's save pill, which saves them all.
import {createAddressRow, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {copyText} from '../../../components/models/clipboard.js';
import {mountSavePill} from '../../../components/save-pill/save-pill.js';
import {linkPill, recordCard, recordFoot, recordsPage, settingCard} from '../../shared/settings-look/records.js';
import {createRowDraft} from '../../shared/settings-look/row-draft.js';
import {createWidgetLayout} from './widget-layout.js';
import {createWebsiteSignIn} from './website-sign-in.js';

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
// A list of addresses as the rows hold it: one per line.
const lines = value => (Array.isArray(value) ? value : String(value || '').split(/\s+/)).filter(Boolean).join('\n');

/** A text area row in a config list, for the shared row draft (createRowDraft). */
export function createAreaRow(list, {title, hint, value = '', rows = 4, placeholder = '', code = false, onSave}) {
  const row = node('div', 'list-row cfr-row cfr-stacked cfr-no-hover');
  const text = node('div', 'list-text cfr-label');
  const field = node('div', 'cfr-field');
  const area = Object.assign(document.createElement('textarea'), {className: 'ac-input embed-area' + (code ? ' is-code' : ''), rows, placeholder, value, spellcheck: false});
  area.setAttribute('aria-label', title);
  area.addEventListener('input', () => { onSave(area.value); });
  text.append(node('div', 'list-title', title), node('div', 'list-hint', hint));
  field.append(area);
  row.append(text, field);
  list.append(row);
  return {row, control: area, getValue: () => area.value, setValue: next => { area.value = next; }};
}

/** What the server would refuse in the return pages: each on an allowed website, one for each, without #. */
export function pageProblems(pages, websites) {
  const allowed = websites.split('\n').filter(Boolean);
  const on = (page, website) => page.startsWith(website) && /^([/?]|$)/.test(page.slice(website.length));
  const listed = pages.split('\n').filter(Boolean);
  const wrong = listed.find(page => !allowed.some(website => on(page, website)));
  if (wrong) return [`The return page ${wrong} is not on an allowed website.`];
  const marked = listed.find(page => page.includes('#'));
  if (marked) return [`The return page ${marked} can’t contain #.`];
  const twice = allowed.find(website => listed.filter(page => on(page, website)).length > 1);
  return twice ? [`${twice} has more than one return page.`] : [];
}

export async function renderEmbedding(host, request, {agentId}) {
  linkPill();
  const scope = '/agents/' + encodeURIComponent(agentId) + '/embed';
  const stack = recordsPage(host, 'Embedding Options');
  const website = settingCard(stack, 'Your Website');
  let embed;
  let triggers = null;
  website.say('Loading…');
  try { embed = await request(scope); }
  catch (error) { website.say('Embedding unavailable: ' + error.message, true); return; }
  if (!website.card.isConnected) return;
  website.say(planLine(embed.widget_plan));
  // Each card is a part of the page's one draft: {changes, reset, collect, problems, save}.
  const parts = [];
  const changed = () => show();
  const read = () => ({enabled: embed.config.enabled === true, allowed_origins: lines(embed.config.allowed_origins), return_pages: lines(embed.config.return_pages)});
  const own = createRowDraft(read(), changed);
  own.add(createToggleRow, website.list, 'enabled', {title: 'Show the chat on websites', hint: 'Visitors chat with this agent there.'});
  const origins = own.add(createAddressRow, website.list, 'allowed_origins', {title: 'Allowed websites',
    hint: 'Type https:// first for a website without www.', onInvalid: changed, clean: lines});
  const pages = own.add(createAddressRow, website.list, 'return_pages', {title: 'Return pages', hint: 'Where people go after joining a chat by a link; one page per website, showing the chat. Without one they stay in the app.',
    kind: 'page', onInvalid: changed, clean: lines});
  parts.push({
    changes: own.changes, reset: own.reset, collect: own.collect,
    // A refused address is not saved, and its row is hidden while the chat is off: it holds nothing back then.
    problems: () => [...(own.now.enabled ? own.refused() : []).map(() => 'One of the addresses is not a web address.'), ...pageProblems(own.now.return_pages, own.now.allowed_origins)],
    async save() {
      if (!own.changes().length) return;
      embed = await request(scope, 'PUT', {expected_revision: embed.revision,
        config: {...embed.config, enabled: own.now.enabled, allowed_origins: own.now.allowed_origins.split('\n').filter(Boolean),
          return_pages: own.now.return_pages.split('\n').filter(Boolean)}});
      own.take(read());
      website.say(planLine(embed.widget_plan));
    },
  });
  // These show only while the chat is on for websites.
  const only = [origins.row, pages.row, snippetCard(stack, agentId)];
  const layout = settingCard(stack, 'Layout & Size', 'A website can choose its own in the tag.');
  const events = settingCard(stack, 'Page Triggers', 'Website events that become suggestions next to the chat.');
  const signIn = createWebsiteSignIn(stack, request, {agentId});
  only.push(layout.card, events.card, signIn.card);
  const pill = mountSavePill(host, {
    leavePrompt: 'The embedding options have unsaved changes. Leave them?',
    onReset: async () => { for (const part of parts) part.reset(); },
    onSave: async () => {
      for (const part of parts) part.collect();
      show();
      const [problem] = problems();
      if (problem) throw Error(problem);
      try {
        for (const part of parts) await part.save();
      } catch (error) {
        if (error.status !== 409) throw error;
        await again();
        throw Error('Some of these settings changed elsewhere meanwhile. Press Save again to replace them with yours.');
      } finally {
        show();
      }
    },
  });
  const problems = () => parts.flatMap(part => part.problems());
  // After a conflict: take the newer documents, so a second Save lays the draft over them. The whole embed
  // document, not only its revision: settings saved elsewhere (new guests per day, on Members) are kept.
  async function again() {
    embed = await request(scope);
    if (triggers) triggers = {...triggers, revision: (await request(scope + '/triggers')).revision};
  }
  function show() {
    for (const element of only) element.hidden = !own.now.enabled;
    if (signIn.absent) signIn.card.hidden = true;
    pill.set({problems: problems(), changes: parts.flatMap(part => part.changes()).map(({label, undo}) => ({label, undo: async () => undo()}))});
  }
  show();
  // Saved at once and by itself, so it ends no other visitor's chat the way the settings above do.
  signIn.ready.then(show);
  const drawn = await createWidgetLayout(layout, request, {agentId, changed});
  if (!host.isConnected) return;
  if (drawn) parts.push(drawn);
  try { triggers = await request(scope + '/triggers'); }
  catch (error) { events.say('Page triggers unavailable: ' + error.message, true); return; }
  if (!host.isConnected) return;
  const values = () => ({rules: JSON.stringify(triggers.rules, null, 2)});
  const rules = createRowDraft(values(), changed);
  rules.add(createAreaRow, events.list, 'rules', {title: 'Rules', hint: 'A JSON list.', rows: 8, code: true});
  const parsed = () => {
    try { const list = JSON.parse(rules.now.rules); return Array.isArray(list) ? list : null; }
    catch { return null; }
  };
  parts.push({
    changes: rules.changes, reset: rules.reset, collect: rules.collect,
    problems: () => (rules.changes().some(({key}) => key === 'rules') && !parsed() ? ['The page trigger rules must be a JSON list.'] : []),
    async save() {
      if (!rules.changes().length) return;
      triggers = await request(scope + '/triggers', 'PUT', {expected_revision: triggers.revision, rules: parsed()});
      rules.take(values());
    },
  });
  show();
}

/** The tag to add to a website, with Copy code and the tag's options. */
function snippetCard(stack, agentId) {
  const {card, say} = recordCard(stack, 'Code For Your Website');
  const tag = '<script src="' + location.origin + '/web/embed/loader.js" data-agent="' + agentId + '" async></script>';
  const code = node('pre', 'record-json embed-tag', tag);
  say('Add this tag to every page that shows the chat.');
  const notes = node('ul', 'embed-notes');
  notes.append(
    note('Its own layout: ', 'data-layout="panel"', ' or ', 'data-layout="floating"', ', and ', 'data-side="left"', ' or ', 'data-side="right"', '.'),
    note('Inside the page: add ', 'data-target="#chat"', ' to the tag and an empty box where the chat goes, like ', '<div id="chat" style="height:600px"></div>', '.'));
  card.append(code, notes);
  recordFoot(card).set([['Copy code', async () => {
    try { await copyText(tag); say('Copied.'); }
    catch { window.getSelection()?.selectAllChildren(code); say('Could not copy. The tag is selected: copy it by hand.', true); }
  }]]);
  return card;
}

/** A note line: text, then code, then text, alternating. */
function note(...parts) {
  const line = node('li');
  line.append(...parts.map((text, at) => (at % 2 ? node('code', '', text) : text)));
  return line;
}

/** The owner's plan for chats on websites: included, not included, or the one-time trial. */
export function planLine(plan) {
  const date = at => new Date(at * 1000).toLocaleDateString(undefined, {year: 'numeric', month: 'short', day: 'numeric'});
  if (!plan || plan.plan === 'included') return '';
  if (plan.plan === 'not_included') return 'The owner’s plan doesn’t include chats on websites.';
  if (plan.state === 'not_started') return 'Trial: ' + plan.days + ' days for all of the owner’s agents, starting when this is first turned on.';
  if (plan.state === 'running') return 'Trial until ' + date(plan.ends_at) + ', for all of the owner’s agents.';
  return 'The trial ended on ' + date(plan.ends_at) + '. The chats on websites are paused, and a plan that includes them turns them back on.';
}
