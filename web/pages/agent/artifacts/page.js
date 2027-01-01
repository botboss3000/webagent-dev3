import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createMainNotes} from '../../../chat/elements/main-notes/index.js';
import {buttons, meta, recordCard, recordList, recordsPage, when} from '../../shared/settings-look/records.js';

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});

/**
 * Artifacts, in the settings look: what an agent keeps across conversations for this user, one card
 * each: Main Notes, UI elements (rows that open) and saved scripts (the Actions list's look, a
 * proposal open until it is approved or rejected). Text-only DOM; script and element content is untrusted.
 */
export async function renderArtifacts(host, request, {agentId}) {
  const generation = (host._artifactsGeneration || 0) + 1;
  host._artifactsGeneration = generation;
  const current = () => host._artifactsGeneration === generation;
  host._artifactsNotes?.destroy();
  const stack = recordsPage(host, 'Artifacts');
  const scope = '/agents/' + encodeURIComponent(agentId);
  host._artifactsNotes = drawNotes(stack, request, agentId);
  recordList(stack, 'UI Elements', {current, draw: (card) => drawElements(card, request, scope + '/ui-elements')});
  recordList(stack, 'Saved Scripts', {current, expand: true, draw: (card) => drawScripts(card, request, scope + '/saved-scripts')});
}

// Main Notes drawn straight into its card, titled as the chat names them.
function drawNotes(stack, request, agentId) {
  const {card, say} = recordCard(stack, 'Main Notes');
  const place = node('div');
  card.append(place);
  say('Loading…');
  const notes = createMainNotes({request, agentId, host: place, onChange: () => {
    if (!notes.available()) say('Off for this agent. Saved notes are kept and return when it is on again.');
    if (!notes.shown()) return;
    say('');
    card.querySelector('.card-title').textContent = notes.name?.() || 'Main Notes';
    if (!place.childElementCount) notes.panel();
  }});
  return notes;
}

// UI elements: the agent saves them with sandbox_save (approved in the chat in Ask mode); this lists and deletes them.
async function drawElements(card, request, path) {
  const data = await request(path);
  const mine = data.mine || [], shared = data.shared || [];
  for (const [items, scope, canDelete] of [[mine, 'mine', true], [shared, 'shared', data.can_manage === true]]) {
    for (const element of items) card.open({title: element.title || element.name, hint: element.description || '', badge: scope === 'shared' ? 'Shared' : '',
      build: (body) => {
        body.append(meta(element.name, element.revision ? 'revision ' + element.revision : '', element.saved_at ? 'saved ' + when(element.saved_at) : ''));
        if (canDelete) body.append(buttons(card.button('Delete', 'btn-danger', async () => (await confirmDialog({title: 'Delete the UI element “' + element.name + '”?',
          text: 'Cards that show it stop working. This cannot be undone.', approveLabel: 'Delete', danger: true}))
          ? request(path + '/' + scope + '/' + encodeURIComponent(element.name), 'DELETE') : null)));
      }});
  }
  card.say(mine.length || shared.length ? mine.length + ' of ' + data.max_elements + ' saved' + (shared.length ? ' · ' + shared.length + ' shared' : '')
    : 'None yet. The agent saves pages worth reusing here.');
}

// Saved scripts and the agent's proposals, as tasks of the shared expand list. Each action carries
// the revision this view was drawn from, so a stale page cannot overwrite a newer decision.
async function drawScripts(card, request, path) {
  const data = await request(path);
  const proposals = Object.values(data.proposals || {}).sort((a, b) => (a.created_at || 0) - (b.created_at || 0));
  const saved = Object.entries(data.scripts || {}).sort(([a], [b]) => a.localeCompare(b));
  card.say(saved.length || proposals.length ? saved.length + ' of ' + data.max_saved + ' saved' : 'None yet. The agent proposes steps worth reusing here.');
  const row = (id, script, about) => ({id, title: script.name, description: script.description || '', badges: [], ...about,
    content: (host) => { scriptBody(host, script); about.end(host); }});
  return [
    ...proposals.map((proposal) => {
      const decide = (approve) => () => request(path + '/proposals/' + encodeURIComponent(proposal.id), 'POST', {expected_revision: data.revision, approve});
      return row('proposal:' + proposal.id, proposal.script, {status: 'need-help', pill: 'Needs approval', badges: [proposal.created_at ? when(proposal.created_at) : ''].filter(Boolean),
        end: (host) => host.append(
          node('p', 'actions-hint', (data.scripts?.[proposal.script.name] ? 'Replaces your saved script of the same name. ' : '') + 'From chat ' + String(proposal.origin_session_id).slice(0, 8) + '.'),
          actionButtons(card.button('Approve', null, decide(true)), card.button('Reject', null, decide(false))))});
    }),
    ...saved.map(([name, entry]) => row('script:' + name, entry.script, {status: 'completed', pill: 'Saved', badges: [entry.saved_at ? when(entry.saved_at) : ''].filter(Boolean),
      end: (host) => host.append(actionButtons(card.button('Delete', null, async () => (await confirmDialog({title: 'Delete the saved script “' + name + '”?',
        text: 'Agents can no longer run it. This cannot be undone.', approveLabel: 'Delete', danger: true}))
        ? request(path + '/scripts/' + encodeURIComponent(name), 'DELETE', {expected_revision: data.revision}) : null)))})),
  ];
}

const actionButtons = (...all) => { const bar = node('div', 'actions-buttons'); bar.append(...all); return bar; };

/** One script's params and each step's tool and arguments. */
function scriptBody(host, script) {
  const params = (script.params || []).map((param) => (typeof param === 'string' ? {name: param} : param));
  if (params.length) host.append(node('small', 'actions-label', 'Params'),
    node('p', 'actions-request', params.map((param) => param.name + (param.description ? ': ' + param.description : '')).join('\n')));
  script.steps.forEach((step, index) => host.append(node('small', 'actions-label', 'Step ' + (index + 1) + ': ' + step.tool),
    node('pre', 'actions-args-body', JSON.stringify(step.arguments ?? {}, null, 2))));
}
