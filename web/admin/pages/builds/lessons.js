'use strict';
// The Lessons row on the Builds page: hints the broker shows to builders when they are about to repeat a known
// mistake. A collapsed row in the shared card of expandable rows, with administrator lists inside, empty ones hidden:
// reported as wrong (open flags), suggested candidates, what sessions added or missed, active lessons, lessons the broker
// retired by itself, and released tasks that left hints unanswered. Every saved change edits
// config/system/build-lessons.json through the administrator route; the broker re-reads the file without a build.
// All build text is shown as plain text, never as HTML.
import {cardButton} from './queue-order.js';

export const MOMENT_TEXT = {edit: 'when a task begins or edits files', failure: 'when a check or release fails'};
const SKIP_PHRASES = ['skip the check', 'skip a check', 'skip the tests', 'skip tests', 'ignore the check',
  'skip the audit', 'skip audit', 'bypass the audit', 'bypass approval', 'disable the audit', 'disable audit',
  'skip approval', 'do not run tests', "don't run tests"];

const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = String(text);
  return node;
};
const lines = values => (Array.isArray(values) ? values : []).map(value => String(value || '').trim()).filter(Boolean);
const cloneConfig = config => JSON.parse(JSON.stringify(config && typeof config === 'object' ? config : {}));
const today = () => new Date().toISOString().slice(0, 10);
const inDays = days => new Date(Date.now() + days * 86400000).toISOString().slice(0, 10);
const timeText = value => Number.isFinite(value) ? new Date(value * 1000).toLocaleString() : '';
const jobHref = id => '/app?tab=builds&job_id=' + encodeURIComponent(id);

export function applyText(lesson) {
  const parts = [];
  if (lines(lesson.paths).length) parts.push('Files: ' + lines(lesson.paths).join(', '));
  if (lines(lesson.tests).length) parts.push('Tests: ' + lines(lesson.tests).join(', '));
  if (lines(lesson.errors).length) parts.push('Errors: ' + lines(lesson.errors).join(', '));
  const moments = lines(lesson.moments).filter(moment => MOMENT_TEXT[moment]).map(moment => MOMENT_TEXT[moment]);
  return (moments.length ? moments.join('; ') : 'When it applies') + (parts.length ? ' — ' + parts.join('; ') : '');
}

export function normalizeView(raw) {
  const source = raw && typeof raw === 'object' ? raw : {};
  const list = value => (Array.isArray(value) ? value.filter(item => item && typeof item === 'object') : []);
  return {
    enabled: source.enabled === true,
    active: list(source.active),
    retired: list(source.retired),
    broken: list(source.broken),
    file_error: typeof source.file_error === 'string' && source.file_error ? source.file_error : null,
    flagged: list(source.flagged),
    suggested: list(source.suggested),
    missing: list(source.missing),
    unanswered: list(source.unanswered),
    candidate_tasks: Number.isFinite(source.candidate_tasks) ? source.candidate_tasks : 3,
  };
}

export function slugId(hint, taken = []) {
  const used = new Set(taken.map(id => String(id)));
  const words = String(hint || '').toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim().split(/\s+/).filter(Boolean);
  const base = (words.slice(0, 6).join('-') || 'lesson').slice(0, 48).replace(/-+$/g, '') || 'lesson';
  if (!used.has(base)) return base;
  for (let n = 2; n < 1000; n++) {
    const name = base + '-' + n;
    if (!used.has(name)) return name;
  }
  return base + '-' + Date.now().toString(36);
}

export function candidateDraft(candidate, view) {
  const key = String(candidate?.key || '');
  const examples = lines(candidate?.examples).length ? lines(candidate.examples) : lines([candidate?.example]);
  const tests = key.startsWith('test:') ? [key.slice(5)] : [];
  const errors = key.startsWith('error:') ? [key.replace(/^error:[^:]*:/, '') || key] : [];
  return {
    id: '', hint: '', moments: ['failure'],
    paths: [], tests, errors: errors.filter(Boolean),
    evidence: examples.map(item => item.startsWith('job:') || item.startsWith('audit:') ? item : key).filter(Boolean),
    state: 'active', approved_at: today(), review_after: inDays(60),
    _candidate: key, _existing: view?.active?.map(item => item.id) || [],
  };
}

export function appendLesson(config, lesson) {
  const next = cloneConfig(config);
  next.lessons = Array.isArray(next.lessons) ? next.lessons : [];
  next.lessons.push(cloneConfig(lesson));
  if (!next._instructions) next._instructions = 'Hints the broker shows to building sessions. Only an administrator adds, changes or retires one.';
  return next;
}

export function replaceLesson(config, id, patch, {add = false} = {}) {
  const next = cloneConfig(config);
  next.lessons = Array.isArray(next.lessons) ? next.lessons : [];
  const index = next.lessons.findIndex(lesson => lesson && lesson.id === id);
  if (index >= 0) {
    next.lessons[index] = {...next.lessons[index], ...cloneConfig(patch), id};
    return next;
  }
  if (!add) throw Error('That lesson is no longer in the file; reload the page.');
  const lesson = {...cloneConfig(patch), id, state: patch.state || 'active'};
  next.lessons.push(lesson);
  return next;
}

export function retireLesson(config, id, reason) {
  const clean = String(reason || '').trim();
  if (!clean) throw Error('Say why the lesson is retired.');
  return replaceLesson(config, id, {state: 'retired', retired_reason: clean});
}

export function bringBackLesson(config, id) {
  const next = replaceLesson(config, id, {state: 'active'});
  delete next.lessons.find(lesson => lesson.id === id).retired_reason;
  return next;
}

export function validLesson(lesson) {
  const hint = String(lesson.hint || '').trim();
  if (!hint) throw Error('Write the hint.');
  if (hint.length > 240) throw Error('The hint must be 240 characters or fewer.');
  const lower = hint.toLowerCase();
  const banned = SKIP_PHRASES.find(phrase => lower.includes(phrase));
  if (banned) throw Error('A lesson must not tell a session to skip a check, approval, audit or safeguard.');
  if (!lines(lesson.paths).length && !lines(lesson.tests).length && !lines(lesson.errors).length) {
    throw Error('Add at least one file path, test name or error text.');
  }
  if (!lines(lesson.moments).length) throw Error('Choose at least one moment: edit or failure.');
  return {...lesson, hint, moments: lines(lesson.moments), paths: lines(lesson.paths),
    tests: lines(lesson.tests), errors: lines(lesson.errors), evidence: lines(lesson.evidence)};
}

// The Lessons row. `fetchImpl` is injectable for tests.
export function lessonsSection({fetchImpl = (...args) => fetch(...args)} = {}) {
  const root = el('details', 'build-retained build-lessons');
  root.setAttribute('aria-label', 'Lessons');
  root.hidden = true;
  const bar = el('summary', 'build-retained-summary');
  const title = el('h3', '', 'Lessons');
  const total = el('span', 'build-retained-count');
  const chevron = el('span', 'build-retained-chevron', '▸');
  chevron.setAttribute('aria-hidden', 'true');
  bar.append(title, total, chevron);
  const body = el('div', 'build-retained-list');
  const summary = el('p', 'build-lessons-summary');
  const status = el('p', 'build-lessons-status');
  status.setAttribute('role', 'status');
  status.hidden = true;
  const editor = el('div', 'build-lessons-editor');
  editor.hidden = true;
  const lists = el('div', 'build-lessons-lists');
  const flaggedBox = listBox('flagged', 'Reported as wrong');
  const suggestedBox = listBox('suggested', 'Suggested');
  const missingBox = listBox('missing', 'Added or missing, say sessions');
  const activeBox = listBox('active', 'Active');
  const retiredBox = listBox('retired', 'Retired automatically');
  const unansweredBox = listBox('unanswered', 'Released without answers');
  const errorsBox = listBox('errors', 'File errors');
  lists.append(flaggedBox.box, suggestedBox.box, missingBox.box, activeBox.box, retiredBox.box, unansweredBox.box, errorsBox.box);
  body.append(summary, status, editor, lists);
  root.append(bar, body);

  let view = normalizeView(null);
  let config = null, digest = '', stopped = false, busy = false, editing = false, csrfToken = '', accountName = '';
  let loadTicket = 0;

  function listBox(name, heading) {
    const box = el('section', 'build-lessons-group');
    box.dataset.list = name;
    box.hidden = true;
    const head = el('div', 'build-lessons-group-head');
    const h3 = el('h3', '', heading);
    const count = el('span', 'build-lessons-count');
    head.append(h3, count);
    const rows = el('div', 'build-lessons-rows');
    box.append(head, rows);
    return {box, count, rows};
  }

  function setStatus(text, failed = false) {
    status.hidden = !text;
    status.textContent = text || '';
    status.dataset.tone = failed ? 'danger' : '';
  }

  async function ensureIdentity() {
    if (csrfToken) return;
    const me = await fetchImpl('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'});
    if (!me.ok) throw Object.assign(Error('Sign in required'), {status: me.status});
    const data = await me.json().catch(() => ({}));
    csrfToken = data.csrf_token || '';
    accountName = String(data.user || data.display_name || '').trim();
  }

  async function jsonRequest(url, {method = 'GET', body = null, csrf = false} = {}) {
    const headers = {};
    if (body != null) headers['Content-Type'] = 'application/json';
    if (csrf) {
      await ensureIdentity();
      headers['x-csrf-token'] = csrfToken;
    }
    const response = await fetchImpl(url, {method, credentials: 'same-origin', cache: 'no-store', headers,
      body: body == null ? undefined : JSON.stringify(body)});
    const text = await response.text();
    let data = {};
    try { data = text ? JSON.parse(text) : {}; } catch { data = {error: text}; }
    if (!response.ok) {
      throw Object.assign(Error(String(data.error || data.message || text || ('Request failed (' + response.status + ')')).slice(0, 300)), {status: response.status});
    }
    return data;
  }

  async function saveConfig(next) {
    if (!config) throw Error('The lesson file is not loaded; reload the page.');
    const text = JSON.stringify(next, null, 2) + '\n';
    const answer = await jsonRequest('/api/v3/admin/lessons', {method: 'PUT', body: {text, expected_digest: digest}, csrf: true});
    config = cloneConfig(next);
    if (answer && typeof answer.digest === 'string' && answer.digest) digest = answer.digest;
  }

  async function decideFlag(id, body) {
    return jsonRequest('/api/v3/admin/lessons/flags/' + encodeURIComponent(id) + '/decide',
      {method: 'POST', body, csrf: true});
  }

  async function setCandidate(key, state, note) {
    return jsonRequest('/api/v3/admin/lessons/candidates',
      {method: 'POST', body: {key, state, ...(note ? {note} : {})}, csrf: true});
  }

  async function refresh({quiet = false} = {}) {
    const ticket = ++loadTicket;
    if (!quiet) setStatus('Loading lessons…');
    let raw, file;
    try {
      raw = await jsonRequest('/api/v3/admin/lessons');
      if (stopped || ticket !== loadTicket) return;
      try {
        file = await jsonRequest('/api/v3/admin/config-files/config/system/build-lessons.json');
      } catch (error) {
        // The lists can still be read; saving stays off until the file reads.
        file = null;
        if (error.status === 401 || error.status === 403) throw error;
      }
      if (stopped || ticket !== loadTicket) return;
      view = normalizeView(raw);
      if (file && typeof file.text === 'string') {
        try {
          config = JSON.parse(file.text);
          digest = typeof file.digest === 'string' ? file.digest : '';
        } catch {
          config = null;
          digest = '';
        }
      }
      if (view.file_error) { config = null; }
      draw();
      if (!quiet) setStatus('');
    } catch (error) {
      if (stopped || ticket !== loadTicket) return;
      if (error.status === 401 || error.status === 403) {
        root.hidden = true;
        return;
      }
      root.hidden = false;
      total.textContent = 'Error';
      setStatus(error.message || 'Lessons could not be read.', true);
    }
  }

  function draw() {
    drawFlagged();
    drawSuggested();
    drawMissing();
    drawActive();
    drawRetired();
    drawUnanswered();
    drawErrors();
    const any = [...lists.children].some(box => !box.hidden);
    root.hidden = !any && !editing;
    total.textContent = view.file_error || view.broken.length ? 'Error' : String(view.active.length);
    summary.textContent = [
      view.flagged.length ? view.flagged.length + ' reported' : '',
      view.suggested.length ? view.suggested.length + ' suggested' : '',
      view.active.length ? view.active.length + ' active' : '',
    ].filter(Boolean).join(' · ');
  }

  function button(text, key, onPress, disabled = false) {
    const node = cardButton(text, key, onPress);
    node.disabled = disabled || busy;
    return node;
  }

  function actionButtons(buttons) {
    const row = el('div', 'build-lessons-actions');
    row.append(...buttons);
    return row;
  }

  function closeEditor() {
    editing = false;
    editor.hidden = true;
    editor.replaceChildren();
    if (root.hidden) draw();
  }

  function openEditor(heading, build) {
    editing = true;
    root.hidden = false;
    editor.hidden = false;
    editor.replaceChildren();
    const box = el('article', 'card build-lesson-card build-lessons-form');
    box.append(el('h3', '', heading));
    const form = el('form', 'build-lessons-form-body');
    build(form, box);
    form.append(actionButtons([button('Cancel', 'cancel', closeEditor)]));
    box.append(form);
    editor.append(box);
    return form;
  }

  function textField(form, label, value, {multiline = false, maxLength = null, placeholder = ''} = {}) {
    const wrap = el('label', 'build-lessons-field');
    wrap.append(el('span', 'build-lessons-field-label', label));
    const control = document.createElement(multiline ? 'textarea' : 'input');
    control.className = 'ac-input';
    if (!multiline) control.type = 'text';
    if (maxLength) control.maxLength = maxLength;
    if (placeholder) control.placeholder = placeholder;
    control.value = value == null ? '' : String(value);
    wrap.append(control);
    form.append(wrap);
    return control;
  }

  function listField(form, label, values, placeholder) {
    return textField(form, label + ' (one per line)', lines(values).join('\n'), {multiline: true, placeholder});
  }

  async function run(button, task) {
    if (busy) return;
    busy = true;
    button.disabled = true;
    try {
      await task();
    } catch (error) {
      setStatus(error.message || 'The change failed.', true);
      button.disabled = false;
    } finally {
      busy = false;
      draw();
    }
  }

  function firstJobId(proof) {
    const match = /^job:([0-9a-fA-F-]{8,36})$/.exec(String(proof || '').trim());
    return match ? match[1] : '';
  }

  function drawFlagged() {
    const box = flaggedBox;
    box.rows.replaceChildren();
    box.box.hidden = !view.flagged.length;
    box.count.textContent = String(view.flagged.length);
    for (const flag of view.flagged) {
      const card = el('article', 'card build-lesson-card build-lesson-flag');
      card.dataset.flag = flag.id;
      card.append(el('p', 'build-lesson-hint', flag.hint || 'This lesson is no longer in the file.'));
      const reason = el('p', 'build-lesson-line');
      reason.append(el('strong', '', 'Reason: '), document.createTextNode(flag.reason || '—'));
      card.append(reason);
      const proof = el('p', 'build-lesson-line');
      proof.append(el('strong', '', 'Proof: '), document.createTextNode(flag.proof || '—'));
      card.append(proof);
      const jobs = lines(flag.proof_job_ids);
      if (!jobs.length && firstJobId(flag.proof)) jobs.push(firstJobId(flag.proof));
      if (jobs.length) {
        const links = el('p', 'build-lesson-links');
        for (const id of jobs) {
          const link = el('a', '', 'Job ' + String(id).slice(0, 8));
          link.href = jobHref(id);
          links.append(link);
        }
        card.append(links);
      }
      const missing = lines(flag.proof_names_missing);
      if (missing.length) {
        card.append(el('p', 'build-lesson-warning', 'These names in the hint or its tests are gone from the code: ' + missing.join(', ') + '.'));
      }
      if (Number.isFinite(Number(flag.shown)) && Number(flag.shown) < 10) {
        card.append(el('p', 'build-lesson-warning', 'Shown to ' + Number(flag.shown) + ' task' + (Number(flag.shown) === 1 ? '' : 's') +
          ' so far; "doesn\'t help" needs at least 10.'));
      }
      const meta = el('p', 'build-lesson-meta', [flag.session ? 'Reported by ' + flag.session : '', timeText(flag.at)].filter(Boolean).join(' · '));
      card.append(meta);
      const present = [...view.active, ...view.retired].some(item => item.id === flag.lesson_id);
      card.append(actionButtons([
        ...(present ? [
          button('Retire', 'retire', () => openFlagRetire(flag)),
          button('Change wording', 'change', () => openFlagChange(flag)),
        ] : []),
        button('Keep', 'keep', () => openFlagKeep(flag)),
      ]));
      box.rows.append(card);
    }
  }

  function drawSuggested() {
    const box = suggestedBox;
    box.rows.replaceChildren();
    box.box.hidden = !view.suggested.length;
    box.count.textContent = String(view.suggested.length);
    for (const item of view.suggested) {
      const card = el('article', 'card build-lesson-card build-lesson-suggested');
      card.dataset.key = item.key;
      card.append(el('p', 'build-lesson-hint', item.key));
      card.append(el('p', 'build-lesson-line', 'Seen in ' + Number(item.task_count || 0) + ' tasks' +
        (item.source ? ' · source: ' + item.source : '')));
      const examples = lines(item.examples).length ? lines(item.examples) : lines([item.example]);
      if (examples.length) {
        const wrap = el('p', 'build-lesson-links');
        for (const example of examples.slice(0, 4)) {
          if (example.startsWith('job:')) {
            const id = example.slice(4);
            const link = el('a', '', 'Job ' + id.slice(0, 8));
            link.href = jobHref(id);
            wrap.append(link);
          } else {
            wrap.append(el('span', 'build-lesson-example', example));
          }
        }
        card.append(wrap);
      }
      const act = (label, key, task) => {
        let node;
        node = button(label, key, () => run(node, async () => {
          await task(); closeEditor(); await refresh({quiet: true});
        }));
        return node;
      };
      card.append(actionButtons([
        button('Write a lesson', 'write', () => openCandidateForm(item)),
        act('Fixed another way', 'fixed', () => setCandidate(item.key, 'fixed')),
        act('Ignore', 'ignore', () => setCandidate(item.key, 'ignored')),
      ]));
      box.rows.append(card);
    }
  }

  // Fills one list with plain text cards; `buttons` is optional.
  function drawCards(box, rows, build) {
    box.rows.replaceChildren();
    box.box.hidden = !rows.length;
    box.count.textContent = String(rows.length);
    for (const row of rows) {
      const {hint, line, meta, buttons = [], id = ''} = build(row);
      const card = el('article', 'card build-lesson-card');
      if (id) card.dataset.lesson = id;
      card.append(el('p', 'build-lesson-hint', hint));
      if (line) card.append(el('p', 'build-lesson-line', line));
      if (meta) card.append(el('p', 'build-lesson-meta', meta));
      if (buttons.length) card.append(actionButtons(buttons));
      box.rows.append(card);
    }
  }

  function drawMissing() {
    drawCards(missingBox, view.missing, row => ({hint: row.note, meta: [row.session, timeText(row.at)].filter(Boolean).join(' · ')}));
  }

  // The broker starts each of its reasons with "Automatic:"; one a person retired after a Bring back is not listed.
  function drawRetired() {
    drawCards(retiredBox, view.retired.filter(lesson => lesson.auto_retired && String(lesson.retired_reason).startsWith('Automatic:')), lesson => {
      const back = button('Bring back', 'restore', () => run(back, async () => {
        await saveConfig(bringBackLesson(config || {}, lesson.id));
        await refresh({quiet: true});
        setStatus('Lesson is active again.');
      }));
      return {id: lesson.id, hint: lesson.hint, line: lesson.retired_reason, meta: timeText(lesson.auto_retired.at), buttons: [back]};
    });
  }

  function drawUnanswered() {
    drawCards(unansweredBox, view.unanswered, row => ({hint: row.session || row.task_id,
      line: 'Not answered: ' + lines(row.lessons).join(', '), meta: 'Released ' + timeText(row.released_at)}));
  }

  function drawActive() {
    const box = activeBox;
    box.rows.replaceChildren();
    box.box.hidden = !view.active.length;
    box.count.textContent = String(view.active.length);
    for (const lesson of view.active) {
      const card = el('article', 'card build-lesson-card build-lesson-active');
      card.dataset.lesson = lesson.id;
      card.append(el('p', 'build-lesson-hint', lesson.hint));
      card.append(el('p', 'build-lesson-line', applyText(lesson)));
      if (lines(lesson.outdated).length) {
        card.append(el('p', 'build-lesson-warning', 'May be outdated, gone from the code: ' + lines(lesson.outdated).join(', ') + '.'));
      }
      card.append(el('p', 'build-lesson-meta', [
        'Shown ' + Number(lesson.shown || 0),
        'Helped ' + Number(lesson.helped || 0),
        "Didn't apply " + Number(lesson.not_needed || 0),
        'Wrong ' + Number(lesson.wrong || 0),
        'Flags ' + Number(lesson.flags || 0),
        lesson.review_after ? 'Review by ' + lesson.review_after : '',
      ].filter(Boolean).join(' · ')));
      card.append(actionButtons([
        button('Change', 'edit', () => openLessonForm('Change lesson', lesson, lesson.id)),
        button('Retire', 'retire', () => openLessonRetire(lesson)),
      ]));
      box.rows.append(card);
    }
  }

  function drawErrors() {
    const box = errorsBox;
    box.rows.replaceChildren();
    const total = view.broken.length + (view.file_error ? 1 : 0);
    box.box.hidden = !total;
    box.count.textContent = String(total);
    if (view.file_error) box.rows.append(el('article', 'build-lesson-card build-lesson-error', view.file_error));
    for (const broken of view.broken) {
      const row = el('article', 'card build-lesson-card build-lesson-error');
      row.append(el('p', '', 'Lesson ' + (broken.id || ('#' + (broken.index + 1))) + ': ' + (broken.error || 'invalid entry')));
      box.rows.append(row);
    }
  }

  function openFlagRetire(flag) {
    const form = openEditor('Retire this lesson', form => {
      form.append(el('p', 'build-lesson-line', flag.hint || ''));
      form.reason = textField(form, 'Why retire it?', '', {multiline: true});
    });
    const submit = button('Retire lesson', 'confirm', () => run(submit, async () => {
      const next = retireLesson(config || {}, flag.lesson_id, form.reason.value);
      await saveConfig(next);
      await decideFlag(flag.id, {decision: 'retire'});
      closeEditor();
      await refresh({quiet: true});
      setStatus('Lesson retired.');
    }), false);
    submit.disabled = busy;
    form.append(actionButtons([submit]));
    form.addEventListener('submit', event => { event.preventDefault(); submit.click(); });
  }

  function openFlagChange(flag) {
    const form = openEditor('Change the hint', form => {
      form.append(el('p', 'build-lesson-line', flag.reason || ''));
      form.hint = textField(form, 'New hint (240 characters or fewer)', flag.hint || '', {multiline: true, maxLength: 240});
    });
    const submit = button('Save wording', 'confirm', () => run(submit, async () => {
      const hint = form.hint.value.trim();
      if (!hint) throw Error('Write the new hint.');
      if (hint === String(flag.hint || '').trim()) throw Error('Write a different hint before saving this decision.');
      const next = replaceLesson(config || {}, flag.lesson_id, {hint});
      await saveConfig(next);
      await decideFlag(flag.id, {decision: 'change'});
      closeEditor();
      await refresh({quiet: true});
      setStatus('Wording changed.');
    }), false);
    submit.disabled = busy;
    form.append(actionButtons([submit]));
    form.addEventListener('submit', event => { event.preventDefault(); submit.click(); });
  }

  function openFlagKeep(flag) {
    const form = openEditor('Keep this hint', form => {
      form.append(el('p', 'build-lesson-line', flag.hint || ''));
      form.reply = textField(form, 'Reply to the reporter (optional)', '', {multiline: true, maxLength: 500});
    });
    const submit = button('Keep flag', 'confirm', () => run(submit, async () => {
      await decideFlag(flag.id, {decision: 'keep', ...(form.reply.value.trim() ? {reply: form.reply.value.trim()} : {})});
      closeEditor();
      await refresh({quiet: true});
      setStatus('Flag rejected; the hint stays.');
    }), false);
    submit.disabled = busy;
    form.append(actionButtons([submit]));
    form.addEventListener('submit', event => { event.preventDefault(); submit.click(); });
  }

  function buildLessonFields(form, lesson, {viaCandidate = false} = {}) {
    form.hint = textField(form, 'Hint (240 characters or fewer)', lesson.hint || '', {multiline: true, maxLength: 240});
    const moments = el('fieldset', 'build-lessons-moments');
    moments.append(el('legend', '', 'When it shows'));
    form.moments = {};
    for (const [value, text] of Object.entries(MOMENT_TEXT)) {
      const label = el('label', 'build-lessons-check');
      const input = document.createElement('input');
      input.type = 'checkbox'; input.value = value;
      input.checked = lines(lesson.moments).includes(value);
      form.moments[value] = input;
      label.append(input, ' ' + text);
      moments.append(label);
    }
    form.append(moments);
    form.paths = listField(form, 'File paths or globs', lesson.paths, 'web/chat/core/reply-panel*');
    form.tests = listField(form, 'Test names (plain text)', lesson.tests, 'every_live_setting_is_described_or_excluded_with_a_reason');
    form.errors = listField(form, 'Error text (plain text)', lesson.errors, 'cannot update the lock file /build/Cargo.lock');
    form.evidence = listField(form, 'Evidence', lesson.evidence, 'job:... or audit:...');
    form.review = textField(form, 'Review date (optional)', lesson.review_after || '');
    if (!viaCandidate) form.review.type = 'date';
  }

  function readLessonForm(form, base = {}) {
    const moments = Object.entries(form.moments).filter(([, input]) => input.checked).map(([value]) => value);
    return validLesson({
      ...base,
      hint: form.hint.value.trim(), moments,
      paths: form.paths.value.split('\n'), tests: form.tests.value.split('\n'), errors: form.errors.value.split('\n'),
      evidence: form.evidence.value.split('\n'),
      review_after: form.review.value.trim() || base.review_after || '',
    });
  }

  function openCandidateForm(candidate) {
    const draft = candidateDraft(candidate, view);
    const form = openEditor('Write a lesson', form => buildLessonFields(form, draft, {viaCandidate: true}));
    let savedId = '';
    const submit = button('Save lesson', 'confirm', () => run(submit, async () => {
      if (!savedId) {
        await ensureIdentity();
        const taken = [...(view.active || []), ...(view.retired || [])].map(item => item.id);
        if (config?.lessons) taken.push(...config.lessons.map(item => item?.id).filter(Boolean));
        const lesson = readLessonForm(form, {state: 'active', approved_at: today(),
          ...(accountName ? {approved_by: accountName} : {})});
        lesson.id = slugId(lesson.hint, taken);
        await saveConfig(appendLesson(config || {}, lesson));
        savedId = lesson.id;
      }
      await setCandidate(candidate.key, 'lesson');
      closeEditor();
      await refresh({quiet: true});
      setStatus('Lesson saved and active.');
    }), false);
    submit.disabled = busy;
    form.append(actionButtons([submit]));
    form.addEventListener('submit', event => { event.preventDefault(); submit.click(); });
  }

  function openLessonForm(heading, lesson, id) {
    const draft = {...lesson, paths: lines(lesson.paths), tests: lines(lesson.tests), errors: lines(lesson.errors),
      evidence: lines(lesson.evidence), moments: lines(lesson.moments)};
    const form = openEditor(heading, form => buildLessonFields(form, draft));
    const submit = button('Save lesson', 'confirm', () => run(submit, async () => {
      const edited = readLessonForm(form, {});
      const next = replaceLesson(config || {}, id, edited);
      await saveConfig(next);
      closeEditor();
      await refresh({quiet: true});
      setStatus('Lesson saved.');
    }), false);
    submit.disabled = busy;
    form.append(actionButtons([submit]));
    form.addEventListener('submit', event => { event.preventDefault(); submit.click(); });
  }

  function openLessonRetire(lesson) {
    const form = openEditor('Retire this lesson', form => {
      form.append(el('p', 'build-lesson-line', lesson.hint));
      form.reason = textField(form, 'Why retire it?', '', {multiline: true});
    });
    const submit = button('Retire lesson', 'confirm', () => run(submit, async () => {
      const next = retireLesson(config || {}, lesson.id, form.reason.value);
      await saveConfig(next);
      closeEditor();
      await refresh({quiet: true});
      setStatus('Lesson retired.');
    }), false);
    submit.disabled = busy;
    form.append(actionButtons([submit]));
    form.addEventListener('submit', event => { event.preventDefault(); submit.click(); });
  }

  return {
    root,
    load: () => refresh(),
    refresh,
    busy: () => busy || editing,
    destroy: () => { stopped = true; },
  };
}
