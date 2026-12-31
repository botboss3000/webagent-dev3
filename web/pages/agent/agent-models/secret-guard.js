'use strict';
// The secret guard's card, below the incoming-message review (docs/secret-guard.md): the owner's
// switch for the whole guard, a Send anyway switch per level, and the exact checks. Each switch
// saves at once.
import {createConfigList, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {createOpenRow} from '../../shared/settings-look/open-rows.js';
import {saveIdentity} from './identity-save.js';

const LEVELS = [['operator', 'Operators'], ['member', 'Members'], ['visitor', 'Visitors']];
const ABOUT = 'A fixed check, no model. A message, form answer, widget or outside-agent message, or attached text file that matches a check below is not sent, and the person is told to use the agent’s credential box instead. Where Send anyway is on, the person can still send it in two steps; the second warns that it then stays in the agent’s context and the chat’s history. Outside agents never get Send anyway. Secrets in the agent’s own replies are shown and saved as [hidden secret].';

export function createSecretGuard(host, {request, agentId, identity}) {
  const settings = identity?.secret_guard;
  if (!settings) return null;
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
  const disabled = identity.can_manage !== true;
  let saved = {enabled: settings.enabled !== false, send_anyway: {...settings.send_anyway}};
  const list = createConfigList(host, {label: 'Secret guard'});
  // Each switch sends only its own change, merged into the setting as the server has it now, and
  // saves run one after another: quick taps, or another tab, never write back an older value.
  let queue = Promise.resolve();
  const save = (change) => {
    const run = queue.then(async () => {
      const result = await saveIdentity(request, path, (live) => {
        const now = live.secret_guard || {};
        return {secret_guard: {enabled: now.enabled !== false, ...change.enabled === undefined ? {} : {enabled: change.enabled},
          send_anyway: {...now.send_anyway, ...change.send_anyway}}};
      });
      saved = {enabled: result.secret_guard?.enabled !== false, send_anyway: {...result.secret_guard?.send_anyway}};
      paint();
    });
    queue = run.catch(() => {});
    return run;
  };
  const enabled = createToggleRow(list, {title: 'Check messages for secrets', hint: 'Off: nothing is checked or hidden.',
    value: saved.enabled, disabled, onSave: (on) => save({enabled: on})});
  const levels = LEVELS.map(([level, title]) => [level, createToggleRow(list, {title: title + ' may send anyway',
    value: saved.send_anyway[level] !== false, disabled,
    onSave: (on) => save({send_anyway: {[level]: on}})})]);
  createOpenRow(list, {id: 'secret-guard-checks', title: 'What counts as a secret', hint: 'The exact checks, the same for every agent.',
    build: (body) => {
      const about = document.createElement('p');
      about.className = 'card-note';
      about.textContent = ABOUT;
      const items = document.createElement('ul');
      items.className = 'review-scope';
      for (const {name, rule} of settings.patterns || []) {
        const item = document.createElement('li');
        item.append(Object.assign(document.createElement('strong'), {textContent: name + ': '}), rule.replaceAll('`', ''));
        items.append(item);
      }
      body.append(about, items);
    }});
  function paint() {
    enabled.setValue(saved.enabled);
    for (const [level, row] of levels) {
      row.setValue(saved.send_anyway[level] !== false);
      row.row.hidden = !saved.enabled;
    }
  }
  paint();
  return {list};
}
