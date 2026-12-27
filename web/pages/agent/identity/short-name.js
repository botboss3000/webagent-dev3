// The agent's short name on Identity, Profile: the unique name its own links are made from
// (docs/outside-agents.md). While typing, the server says whether a name is free; saving another one
// asks first, because the links with the old name stop at once.
import {createTextRow} from '../../../components/config-rows/config-rows.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';

const CHECK_MS = 350;

export function renderShortName(list, request, {agentId, value, disabled = false, onSaved = () => {}}) {
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/short-name';
  // Without an onSave the row only collects what is typed; the button below saves it.
  const row = createTextRow(list, {title:'Short name', value, maxLength:40, disabled, stacked:true,
    hint:'The unique name in this agent\u2019s own links. Lowercase letters, digits and hyphens.'});
  const input = row.control;
  input.dataset.field = 'short_name';
  Object.assign(input, {spellcheck:false, autocapitalize:'none', autocomplete:'off'});
  const box = document.createElement('div');
  box.className = 'identity-short-name';
  const address = document.createElement('code');
  const status = document.createElement('p');
  status.className = 'ac-hint';
  status.setAttribute('role', 'status');
  const save = document.createElement('button');
  save.type = 'button'; save.className = 'ac-btn'; save.textContent = 'Change short name'; save.hidden = true;
  box.append(address, status, save);
  row.row.querySelector('.cfr-error').before(box);

  let saved = value, timer = null, asked = 0;
  const typed = () => input.value.trim().toLowerCase();
  const show = name => { address.textContent = window.location.origin + '/a/' + (name || '\u2026') + '/mcp'; };
  const say = (text, bad = false) => { status.textContent = text; status.classList.toggle('is-bad', bad); };
  const check = async (name, turn) => {
    try {
      const answer = await request(path + '/check', 'POST', {short_name:name});
      if (turn !== asked) return;
      save.disabled = !answer.free;
      say(answer.free ? '\u201c' + name + '\u201d is free.' : answer.reason || '\u201c' + name + '\u201d is taken.', !answer.free);
    } catch (error) { if (turn === asked) say('Could not check this name: ' + error.message, true); }
  };
  const changed = () => {
    clearTimeout(timer);
    const name = typed(), turn = ++asked;
    show(name);
    save.disabled = true;
    save.hidden = name === saved;
    if (name === saved || !name) { say(''); return; }
    say('Checking\u2026');
    timer = setTimeout(() => void check(name, turn), CHECK_MS);
  };
  const send = async () => {
    const name = typed();
    if (save.disabled || save.hidden) return;
    if (!await confirmDialog({title:'Change the short name to \u201c' + name + '\u201d?',
      text:'Links with \u201c' + saved + '\u201d stop working at once: the address for assistants and the shared chat link. Everyone who connected an assistant through the old address has to connect again.\n\nNo other agent can ever take the old name.',
      approveLabel:'Change name', danger:true})) return;
    input.disabled = save.disabled = true;
    try {
      const answer = await request(path, 'PUT', {short_name:name});
      saved = answer.short_name;
      row.setValue(saved);
      show(saved);
      save.hidden = true;
      say('Saved. Give people the new link.');
      onSaved(saved);
    } catch (error) { say('Not saved: ' + error.message, true); save.disabled = false; }
    finally { input.disabled = false; }
  };
  input.addEventListener('input', changed);
  input.addEventListener('keydown', event => { if (event.key === 'Enter') { event.preventDefault(); void send(); } });
  save.addEventListener('click', event => { requestTouchVibration(event); void send(); });
  show(saved);
}
