'use strict';
// The Time limits row of the Builds page: config/system/build-limits.json, saved through the administrator's configuration
// files route. The broker reads the file at each use, so a saved limit needs no build (build-service/README.md "Time limits").
import {createConfigForm, createConfigList, createNumberRow} from '../../../components/config-rows/config-rows.js';

const PATH = '/api/v3/admin/config-files/config/system/build-limits.json';
/** Each limit: its key, title, explanation and the values the broker accepts, minutes unless `unit` says otherwise. `fallback` is what the broker uses
    while the file has no value. */
export const LIMITS = [
  {key: 'check_compile_minutes', title: 'Check that compiles', hint: 'How long a check may take when it compiles code. A combined check gets this once for each of its parts, 60 minutes at most.', min: 10, max: 60},
  {key: 'audit_minutes', title: 'Build audit', hint: 'How long an auditor has for its answer, and how long a finished build waits for it. Used from the next audit.', min: 5, max: 60},
  {key: 'audit_extra_minutes', title: 'Extra time for the audit', hint: 'What an auditor that is still working when its time is over gets on top, once. The finished build waits as long. 0 gives no extra time.', min: 0, max: 30, fallback: 10},
  {key: 'audit_tries', title: 'Audit attempts for one build', hint: 'How many auditors in a row may end without an answer before that build goes on without its audit. Changes to access, payment and deletion, and builds the audit sent back before, ask you instead. One build can ask for more attempts for itself.', min: 1, max: 10, unit: 'attempts', fallback: 3},
  {key: 'audit_pause_failures', title: 'Failed audits before a pause', hint: 'When this many builds in a row end without an audit answer, no release waits for an audit for an hour. Any answer starts the count again. Changes to access, payment and deletion, and builds the audit sent back before, still wait.', min: 2, max: 100, unit: 'builds', fallback: 3}
];
/** The words in the row's heading, such as "check 20 min · audit 15 min". */
export const limitWords = values => ['check', 'audit'].map((name, index) => name + ' ' + values[LIMITS[index].key] + ' min').join(' · ');

const el = (tag, className, text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
async function answer(response) {
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Error(data.error || data.message || 'The server refused it (' + response.status + ')');
  return data;
}

export function limitsSection() {
  const root = el('details', 'build-retained build-limits'), summary = el('summary', 'build-retained-summary'), said = el('span', 'build-settings-said');
  const chevron = el('span', 'build-retained-chevron', '▸'), body = el('div', 'build-settings-body'), status = el('p', 'build-auditors-status');
  chevron.setAttribute('aria-hidden', 'true');
  status.setAttribute('role', 'status');
  status.hidden = true;
  summary.append(el('h3', '', 'Time Limits'), said, chevron);
  body.append(status);
  root.append(summary, body);
  let digest = '', config = {};
  const form = createConfigForm(body, {saveLabel: 'Save limits', onSave: async values => {
    const me = await answer(await fetch('/api/v3/auth/me', {credentials: 'same-origin', cache: 'no-store'}));
    const next = {...config, ...values};
    const data = await answer(await fetch(PATH, {method: 'PUT', credentials: 'same-origin', cache: 'no-store',
      headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
      body: JSON.stringify({text: JSON.stringify(next, null, 2) + '\n', expected_digest: digest})}));
    config = next;
    digest = data.digest;
    said.textContent = limitWords(config);
  }});
  const list = createConfigList(body, {label: 'Time limits'});
  void (async () => {
    try {
      const file = await answer(await fetch(PATH, {credentials: 'same-origin', cache: 'no-store'}));
      config = JSON.parse(file.text);
      digest = file.digest;
      for (const limit of LIMITS) createNumberRow(list, {unit: 'min', ...limit, value: config[limit.key] ?? limit.fallback, form});
      form.attach();
      said.textContent = limitWords(config);
    } catch (error) {
      status.hidden = false;
      status.textContent = 'The time limits could not be read: ' + error.message;
    }
  })();
  return root;
}
