'use strict';
// The Review incoming messages card on Modes & Models (moved from Identity): models check a
// visitor's message before the agent gets it (`manager_incoming_message`, docs/message-review.md).
// The switch, prompt, options and limits wait in the page's save pill; the two review models are
// part of the shared model draft (`roster.roles.review_decision` and `roster.roles.manager`).
import {createActionRow, createConfigList, createLongTextRow, createNumberRow, createSelectRow, createTextRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {numberText} from '../../../components/config-controls/number-text.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {NONE, saveSlot, slotOptions} from './pickers.js';
import {besideOpenRows, createOpenRow} from '../../shared/settings-look/open-rows.js';
import {saveIdentity} from './identity-save.js';

// Role key, title, hint, the capability a model needs, the words for choosing none.
const MODELS = [
  ['review_decision', 'Decision model', 'Asked first, and fast. The text model decides when it is unsure or fails.', 'decision', 'None (text model only)'],
  ['manager', 'Text model', 'Decides when the decision model doesn’t, and always on messages with pictures, for which it must see images.', 'text'],
];
const SWITCHES = [
  ['review_staff', 'Also review staff', 'The owner and the members added by hand, who skip review otherwise. People who only have an app login are always reviewed.'],
  ['allow_unreviewed', 'Let messages through when no review model answers', 'After an outage, a usage limit or a time-out. Off: the visitor can try again.'],
];
const ATTACHMENTS = [['review', 'Review them'], ['refuse', 'Refuse them'], ['allow', 'Allow without review']];
// Key, title, least value, unit, hint. The server sends each one's default and most (`manager_limits`).
const LIMITS = [
  ['at_once', 'Reviews at once', 1, '', 'Further messages wait their turn.'],
  ['message_chars', 'Longest message', 100, 'characters', 'A longer message is not sent; the visitor is told the limit.'],
  ['pictures', 'Pictures per message', 1, '', ''],
  ['picture_mb', 'Size of the pictures together', 1, 'MB', ''],
  ['texts_per_day', 'Other texts reviewed per person a day', 0, '', 'Task edits, saved memories, edits of the Main Notes and similar.'],
  ['failed_per_day', 'Failed reviews not counted per person a day', 0, '', 'A message whose review failed does not use up one of the person’s messages, up to this many.'],
  ['tests_per_day', 'Test messages per person a day', 1, '', 'For “Test a message”.'],
  ['tidies_per_day', 'Dictations cleaned up per person a day', 0, '', 'For people whose messages are reviewed. Later ones stay as they were heard.'],
  ['seconds', 'Longest wait for a verdict', 10, 'seconds', ''],
  ['accept_percent', 'Certainty to accept', 50, '%', 'Below this the decision model leaves the message to the text model.'],
  ['refuse_percent', 'Certainty to refuse', 50, '%', 'Never lower than the certainty to accept.'],
  ['earlier', 'Earlier messages the reviewer sees', 0, '', 'And as many replies of the agent.'],
  ['keep_days', 'Days the reviewed messages go back', 1, 'days', 'Older entries are deleted; the chats stay.'],
];
// What review covers, as the server reviews it.
const REVIEWED = [
  ['Messages', 'typed, dictated, sent while the agent works or from the website widget, events of the widget’s page, and what another agent sends.'],
  ['Forms and panels', 'the answers a person gives in the agent’s forms, and what the buttons of a page in Artifacts send.'],
  ['Pictures and files', 'as chosen under “Pictures and long files”. Of audio, video and scans only the name and type are checked.'],
  ['Tasks and plans', 'new words in the Tasks panel, also when they change the steps of a saved plan.'],
  ['Main Notes and memories', 'entries a person writes or approves, and memories they save. Main Notes of people who manage the agent are never reviewed, also when staff are.'],
  ['Automations', 'the instructions and other words of an automation they save.'],
  ['Outside agents and webhooks', 'what a person’s outside agent sends or saves here, and webhook events when the agent reads them.'],
  ['Small texts', 'chat titles, the focus of /compact, the note sent with a problem report, and a result typed for an interrupted action.'],
];
const NOT_REVIEWED = 'Not reviewed: approving, rejecting, stopping or deleting something, because it carries no words; people’s names, which the agent does not see; and the People panel, which the agent never reads. Other artifacts, such as pages and scripts, have no text a person can edit.';
const paragraph = (text = '') => Object.assign(document.createElement('p'), {className: 'ac-hint', textContent: text});

/** Draws the card into `host`; null when the identity has no message review. Returns the save
 *  pill's part ({changes, problems, save, reset}) and `refresh()` for a changed model draft. */
export function createReview(host, {request, agentId, identity, draft, canEditModels, changed = () => {}}) {
  if (!identity?.manager_incoming_message) return null;
  const agent = '/models/agents/' + encodeURIComponent(agentId);
  const disabled = identity.can_manage !== true;
  const {defaults, most} = identity.manager_limits || {};
  const read = (value) => ({enabled: false, criteria: '', review_staff: false, rejection: '', allow_unreviewed: false, attachments: 'review', ...value, limits: {...value?.limits}});
  let saved = read(identity.manager_incoming_message);
  let now = structuredClone(saved);
  // A limit at its default is not stored.
  const limitOf = (state, key) => Math.min(state.limits[key] ?? defaults[key], most[key]);
  const setLimit = (limits, key, value) => { if (value === defaults[key]) delete limits[key]; else limits[key] = value; };
  const limitChanged = (key) => limitOf(now, key) !== limitOf(saved, key);
  const model = (key, roster = draft.roster()) => { const role = roster?.roles?.[key]; return role?.entry_id === '' ? NONE : role?.entry_id || ''; };
  const publishedModel = (key) => { const view = draft.view(); return view ? model(key, view.published?.roster) : model(key); };
  const edit = (change) => { Object.assign(now, change); refresh(); changed(); };
  // Text fields report every edit at once; the save pill keeps them until Save.
  const live = (key) => ({register() {}, set: (_, next, first) => { if (!first) { now[key] = next; paint(); changed(); } }});
  const list = createConfigList(host, {label: 'Review Incoming Messages'});
  list.classList.add('mode-list');
  const beside = (make, options) => besideOpenRows(make(list, {draft: true, disabled, ...options}));
  const rows = {};
  rows.enabled = beside(createToggleRow, {title: 'Review Incoming Messages', hint: 'Models check a visitor’s message before the agent gets it.',
    onSave: async (on) => {
      edit({enabled: on});
      // Review needs a prompt: open it to be written.
      if (on && !now.criteria.trim()) { prompt.open(); rows.criteria.editor.focus(); }
    }});
  const prompt = createOpenRow(list, {id: 'review-prompt', title: 'Acceptance prompt', hint: 'What visitors may write about. Anything else is refused.',
    build: (body) => {
      rows.criteria = createLongTextRow(createConfigList(body, {plain: true}), {title: 'What to accept and refuse', value: now.criteria, maxLength: 8192, minHeight: 100,
        disabled, hover: false, placeholder: 'Accept questions about clothing, sizes, availability and orders. Reject unrelated requests.', key: 'criteria', form: live('criteria')});
      rows.criteria.editor.area.dataset.field = 'criteria';
    }});
  createOpenRow(list, {id: 'review-scope', title: 'What gets reviewed', hint: 'Everything a person can send the agent in words.',
    build: (body) => {
      const items = document.createElement('ul');
      items.className = 'review-scope';
      for (const [name, text] of REVIEWED) {
        const item = document.createElement('li');
        item.append(Object.assign(document.createElement('strong'), {textContent: name + ': '}), text);
        items.append(item);
      }
      body.append(items, paragraph(NOT_REVIEWED));
    }});
  const models = MODELS.map(([key, title, hint, cap, none]) => {
    const row = beside(createSelectRow, {title, hint, disabled: !canEditModels, onSave: (value) => saveSlot(draft, 'role', key, value)});
    row.control.dataset.modelSlot = 'role:' + key;
    return {key, row, cap, none};
  });
  for (const [key, title, hint] of SWITCHES) rows[key] = beside(createToggleRow, {title, hint, onSave: async (on) => edit({[key]: on})});
  rows.attachments = beside(createSelectRow, {title: 'Pictures and long files', options: ATTACHMENTS, value: now.attachments,
    hint: 'Long: over about 16,000 characters. Of a reviewed long file the agent reads only the checked start. Without review they reach it whole.',
    onSave: async (value) => edit({attachments: value})});
  rows.rejection = beside(createTextRow, {title: 'Reply to a refused message', hint: 'What the visitor reads. Empty uses the standard text.', value: now.rejection, maxLength: 500,
    placeholder: 'Not sent: this is outside the topics this assistant can help with.', key: 'rejection', form: live('rejection')});
  for (const [key, row] of Object.entries(rows)) row.control.dataset.field = key;

  const limitRows = new Map();
  const refused = (row) => row.control.getAttribute('aria-invalid') === 'true';
  const wrongNumber = (key) => 'Enter a whole number from ' + numberText(LIMITS.find(([id]) => id === key)[2]) + ' to ' + numberText(most[key]) + '.';
  const limits = defaults && most ? createOpenRow(list, {id: 'review-limits', title: 'Limits', hint: 'Length, pictures, reviews a day and how sure the decision model must be.',
    build: (body) => {
      body.append(paragraph('Each review asks a model at your cost. How many messages a person may send a day is set per member level in the agent’s access settings.'));
      const inner = createConfigList(body, {plain: true});
      for (const [key, title, min, unit, hint] of LIMITS) {
        const row = createNumberRow(inner, {title, min, max: most[key], unit, disabled, draft: true, hover: false, value: limitOf(now, key),
          hint: (hint ? hint + ' ' : '') + 'Default ' + numberText(defaults[key]) + ', at most ' + numberText(most[key]) + '.',
          onSave: async (value) => { setLimit(now.limits, key, value); refresh(); changed(); }});
        // A number out of range stays in its field, said under it, and stops Save.
        row.control.addEventListener('change', () => {
          row.row.querySelector('.cfr-error').textContent = refused(row) ? wrongNumber(key) : '';
          changed();
        });
        limitRows.set(key, row);
      }
      refresh();
    }}) : null;
  if (!disabled) {
    createOpenRow(list, {id: 'review-test', title: 'Test a message', hint: 'Ask the reviewer about a message, with the settings above, saved or not. The agent doesn’t get it.',
      build: (body) => trial(body, {request, path: agent + '/review-test', settings: () => ({criteria: now.criteria, limits: now.limits})})});
    createOpenRow(list, {id: 'review-outcomes', title: 'Reviewed messages', hint: 'How many were accepted or refused, and the refused and failed ones.',
      build: (body) => outcomes(body, {request, path: agent + '/reviews'})});
  }
  // With review off only its switch shows.
  const others = [...list.children].filter((row) => row !== rows.enabled.row);

  function paint() {
    const mark = (row, edited) => _markDrafted(row, edited, {fit: false});
    mark(prompt.head, now.criteria !== saved.criteria);
    for (const key of ['enabled', 'review_staff', 'allow_unreviewed', 'attachments', 'rejection']) mark(rows[key].row, now[key] !== saved[key]);
    for (const {key, row} of models) mark(row.row, model(key) !== publishedModel(key));
    if (limits) mark(limits.head, LIMITS.some(([key]) => limitChanged(key)));
    for (const [key, row] of limitRows) mark(row.row, limitChanged(key));
  }
  // `typed`: keep a refused number where the person typed it.
  function refresh({typed = true} = {}) {
    for (const row of others) row.hidden = !now.enabled;
    for (const key of ['enabled', 'review_staff', 'allow_unreviewed', 'attachments']) rows[key].setValue(now[key]);
    for (const key of ['criteria', 'rejection']) if (rows[key] && rows[key].getValue() !== now[key]) rows[key].setValue(now[key]);
    for (const [key, row] of limitRows) if (!typed || !now.enabled || !refused(row)) {
      row.setValue(limitOf(now, key));
      row.control.removeAttribute('aria-invalid');
      row.row.querySelector('.cfr-error').textContent = '';
    }
    for (const {key, row, cap, none} of models) {
      row.control.replaceChildren(...slotOptions(draft, key, cap, model(key), none).map(([id, label]) => new Option(label, id)));
      row.setValue(model(key));
    }
    paint();
  }
  refresh();
  const undo = (work) => async () => { work(); refresh({typed: false}); changed(); };
  const onOff = (on) => (on ? 'on' : 'off');
  const shown = (value) => ATTACHMENTS.find(([id]) => id === value)?.[1] || value;
  const LABELS = {
    enabled: () => 'Review incoming messages → ' + onOff(now.enabled),
    criteria: () => 'Acceptance prompt changed',
    ...Object.fromEntries(SWITCHES.map(([key, title]) => [key, () => title + ' → ' + onOff(now[key])])),
    attachments: () => 'Pictures and long files: ' + shown(saved.attachments) + ' → ' + shown(now.attachments),
    rejection: () => 'Reply to a refused message changed',
  };
  const edited = () => Object.keys(LABELS).filter((key) => now[key] !== saved[key]);
  const editedLimits = () => (limits ? LIMITS.filter(([key]) => limitChanged(key)) : []);
  return {
    refresh,
    changes: () => [
      ...edited().map((key) => ({label: LABELS[key](), undo: undo(() => { now[key] = saved[key]; })})),
      ...editedLimits().map(([key, title]) => ({label: title + ': ' + limitOf(saved, key) + ' → ' + limitOf(now, key),
        undo: undo(() => { if (key in saved.limits) now.limits[key] = saved.limits[key]; else delete now.limits[key]; })})),
    ],
    problems: () => [
      ...[...limitRows].filter(([, row]) => refused(row)).map(([key]) => LIMITS.find(([id]) => id === key)[1] + ': ' + wrongNumber(key).replace('Enter', 'enter')),
      ...(now.enabled && !now.criteria.trim() ? ['Enter an acceptance prompt before you switch on the review of incoming messages.'] : []),
      ...(limits && editedLimits().length && limitOf(now, 'refuse_percent') < limitOf(now, 'accept_percent') ? ['The certainty to refuse can’t be lower than the certainty to accept.'] : []),
    ],
    /** Sends only the edited settings and limits, on top of the identity as it is now. */
    async save() {
      const keys = edited(), changedLimits = editedLimits().map(([key]) => key);
      if (!keys.length && !changedLimits.length) return;
      let sent;
      const fresh = await saveIdentity(request, agent + '/identity', (current) => {
        sent = read(current.manager_incoming_message);
        for (const key of keys) sent[key] = key === 'rejection' ? now.rejection.trim() : now[key];
        for (const key of changedLimits) setLimit(sent.limits, key, limitOf(now, key));
        return {manager_incoming_message: sent};
      });
      saved = read(fresh?.manager_incoming_message || sent);
      now = structuredClone(saved);
      refresh({typed: false});
    },
    async reset() { now = structuredClone(saved); refresh({typed: false}); },
  };
}

// Which model decided, from a review result.
function decidedBy({verdict, decision}) {
  if (!verdict || !decision) return '';
  const said = decision.model ? ' ' + decision.model + ' was ' + Math.round(decision.confidence * 100) + '% sure of “' + decision.choice + '”.' : '';
  return decision.left_open ? ' The text model decided, because ' + decision.left_open + '.' + said : ' The decision model decided.' + said;
}

// "Test a message": asks the reviewer with the card's settings, saved or not.
function trial(body, {request, path, settings}) {
  const list = createConfigList(body, {plain: true});
  const field = (title, maxLength, placeholder) => createTextRow(list, {title, maxLength, placeholder, hover: false});
  const visitor = field('Earlier visitor message (optional)', 2000, 'Do you have summer shirts?');
  const reply = field('The agent’s reply to it (optional)', 2000, 'Yes. Which colour would you like?');
  const message = field('Message to test', 8000, 'light blue');
  const outcome = paragraph();
  outcome.classList.add('review-trial-outcome');
  outcome.setAttribute('role', 'status');
  createActionRow(list, {title: 'Ask the reviewer', hover: false, actions: [{label: 'Test', kind: 'primary', onClick: async () => {
    outcome.textContent = '';
    const {criteria, limits} = settings();
    if (!criteria.trim()) throw Error('Enter an acceptance prompt first');
    if (!message.getValue().trim()) throw Error('Enter a message to test');
    outcome.textContent = 'Checking…';
    const earlier = [['visitor', visitor.getValue()], ['agent', reply.getValue()]].filter(([, text]) => text.trim()).map(([from, text]) => ({from, text}));
    try {
      const result = await request(path, 'POST', {criteria, limits, message: message.getValue(), earlier});
      outcome.textContent = (result.verdict === 'acceptable' ? 'Accepted: the agent would receive this message.'
        : result.verdict === 'unacceptable' ? 'Refused: the agent would not receive this message.'
          : 'No verdict: the review failed (' + (result.failure || 'unknown reason') + ').') + decidedBy(result);
    } catch (error) { outcome.textContent = ''; throw error; }
  }}]});
  body.append(outcome);
}

// "Reviewed messages": the counts, then the refused and failed ones, newest first, a page at a time.
function outcomes(body, {request, path}) {
  const counts = paragraph('Loading reviewed messages…');
  counts.classList.add('review-outcomes-counts');
  counts.setAttribute('role', 'status');
  body.append(counts);
  const list = createConfigList(body, {plain: true});
  const pager = createActionRow(createConfigList(body, {plain: true}), {title: '', hover: false, actions: [{label: 'Show older messages', onClick: () => load()}]});
  pager.row.classList.add('review-outcomes-more');
  pager.row.hidden = true;
  let next = null, totals = null, days = 0;
  const paintCounts = () => {
    const said = [totals.accepted + ' accepted', totals.refused + ' refused' + (totals.wrong ? ' (' + totals.wrong + ' marked as wrong)' : ''), totals.failed + ' failed'];
    if (totals.not_reviewed) said.push(totals.not_reviewed + ' let through without review');
    const any = totals.accepted + totals.refused + totals.failed + totals.not_reviewed;
    counts.textContent = (days === 1 ? 'Last 24 hours: ' : 'Last ' + days + ' days: ') + (any ? said.join(', ') + '.' : 'no messages were reviewed.');
  };
  async function load() {
    const page = await request(path + (next ? '?before=' + next : ''));
    totals = page.counts; days = page.days; next = page.next;
    paintCounts();
    for (const item of page.messages) reviewedRow(list, item, async (wrong) => {
      await request(path + '/' + item.id, 'POST', {wrong});
      totals.wrong += wrong ? 1 : -1;
      paintCounts();
    });
    pager.row.hidden = !next;
    pager.buttons[0].textContent = 'Show older messages';
  }
  load().catch((error) => {
    counts.textContent = 'Reviewed messages could not be loaded: ' + error.message;
    pager.buttons[0].textContent = 'Try again';
    pager.row.hidden = false;
  });
}

// One refused or failed message. A private or deleted chat gives only the time and the result.
function reviewedRow(list, item, mark) {
  const refused = item.status === 'unacceptable', message = item.message;
  const result = refused ? 'Refused' : 'Review failed' + (item.failure ? ' (' + item.failure + ')' : '');
  const about = !message ? 'Message not shown: the chat is private, archived or deleted.'
    : message.text === null ? 'The text of this message is no longer kept.' : (message.text || '(No text)') + (message.cut ? '…' : '');
  let wrong = item.wrong;
  const row = createActionRow(list, {title: result + ' · ' + new Date(item.at * 1000).toLocaleString([], {dateStyle: 'medium', timeStyle: 'short'}), hint: about, hover: false,
    actions: refused && message ? [{label: '', onClick: async () => { await mark(!wrong); wrong = !wrong; paint(); }}] : []});
  row.row.classList.add('review-outcome');
  const label = row.row.querySelector('.cfr-label');
  label.querySelector('.list-hint').classList.toggle('review-outcome-text', !!message?.text);
  const more = document.createElement('div');
  more.className = 'list-hint';
  if (refused && item.by) more.append(item.by === 'decision' ? 'Decision model' + (item.confidence === null ? '' : ', ' + Math.round(item.confidence * 100) + '% sure') : 'Text model');
  if (message) {
    const link = document.createElement('a');
    link.href = '/app?session_id=' + encodeURIComponent(message.session_id);
    link.textContent = message.sender ? 'Open the chat of ' + message.sender : 'Open the chat';
    if (more.textContent) more.append(' · ');
    more.append(link);
  }
  if (more.childNodes.length) label.append(more);
  const marked = document.createElement('div');
  marked.className = 'list-hint review-outcome-wrong';
  marked.textContent = 'You or a colleague marked this refusal as wrong.';
  label.append(marked);
  const paint = () => { marked.hidden = !wrong; if (row.buttons[0]) row.buttons[0].textContent = wrong ? 'Take back' : 'This was wrong'; };
  paint();
}
