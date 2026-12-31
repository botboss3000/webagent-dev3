// Connections and sharing: Shared conversations (shared-chat.js, the same on every level), then, for
// the agent's managers, the Connections card for one capability level: the ways assistants such as
// Claude connect (outside-access.js), the links and who is connected now. All edits wait
// for the page's one save pill; its level picker switches the level the Connections card shows.
import {mountSavePill} from '../../../components/save-pill/save-pill.js';
import {CONFLICT, HELD, createAbilityDraft} from '../abilities/draft.js';
import {lookHero} from '../../shared/settings-look/settings-look.js';
import {levelRefusal} from '../visitor-level.js';
import {buildConnectedNow, buildOutsideAccess} from './outside-access.js';
import {createSharedChat} from './shared-chat.js';

const PILL_CSS = '/web/components/save-pill/save-pill.css';
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});

export async function renderConnections(host, send, {agentId, levelId = 'operator'}) {
  if (!document.querySelector('link[href="' + PILL_CSS + '"]')) document.head.append(Object.assign(document.createElement('link'), {rel: 'stylesheet', href: PILL_CSS}));
  const scope = '/agents/' + encodeURIComponent(agentId);
  const path = '/models' + scope + '/identity';
  const page = node('div', 'connections-page');
  const stack = node('div', 'grid grid-one');
  page.append(lookHero(page, 'Connections and sharing'), stack);
  const draft = createAbilityDraft(send);
  const failed = [];
  const read = (what, promise) => promise.catch(error => { failed.push(what + ' could not be loaded: ' + error.message); return null; });
  const [identity, first] = await Promise.all([read('Shared conversations', send(path)), read('Connections', draft.request(scope + '/abilities'))]);
  if (!host.isConnected) return;
  let data = first;
  host.replaceChildren(page);
  for (const message of failed) {
    const note = node('p', 'card-note', message);
    note.setAttribute('role', 'alert');
    stack.append(note);
  }
  const sharingCard = node('section', 'card');
  const draw = () => { drawConnections(); showChanges(); };
  sharingCard.append(node('h2', 'card-title', 'Shared conversations'),
    node('p', 'card-hint', 'The same on every level. Whether the team can read a chat depends on the privacy mode it was started with.'));
  const sharing = createSharedChat(sharingCard, {request: send, agentId, path, identity, changed: () => showChanges()});
  if (sharing) stack.append(sharingCard);
  const ladder = () => data?.capability_levels || {};
  const connects = data?.authority?.can_manage === true && !!data.outside_agents && !!ladder().levels?.[levelId];
  const status = node('p', 'card-note');
  status.setAttribute('role', 'status');
  const connected = connects ? buildConnectedNow({agentId, request: send}) : null;
  let card = null;
  function drawConnections() {
    if (!connects) return;
    const next = buildOutsideAccess({data, levelId, scope, request: draft.request, connected});
    if (card) card.replaceWith(next); else stack.append(next);
    card = next;
  }
  drawConnections();
  stack.append(status);
  if (!connects && identity?.can_manage !== true) return;
  // Rereads the levels after a save or undo and draws the card again on them.
  const again = async () => {
    if (connects) data = await draft.request(scope + '/abilities');
    draw();
  };
  const pill = mountSavePill(host, {
    leavePrompt: 'This page has unsaved settings. Leave it?',
    onReset: async () => { sharing?.reset(); draft.reset(); status.textContent = ''; await again(); },
    onSave: async () => {
      status.textContent = '';
      if (sharing && !(await sharing.mayTurnOff())) throw Error('Sharing stays on, nothing was saved.');
      let kept;
      try {
        await sharing?.save();
        kept = await draft.save();
      } catch (error) {
        await again().catch(() => showChanges());
        if (!changes().length) status.textContent = error.status === 409 ? 'Saved.' : error.message;
        throw Error(error.status === 409 ? CONFLICT : error.message);
      }
      try { await again(); }
      catch {
        showChanges();
        status.textContent = 'Everything was sent, but the page could not be read again. Reload the page.';
        return;
      }
      status.textContent = (changes().length ? 'Saved, except the changes still listed at the bottom right.' : 'Saved.')
        + (kept.length ? ' These levels kept their stricter value: ' + kept.join(', ') + '.' : '');
    },
  });
  const changes = () => [...(sharing?.changes() || []), ...draft.changes()];
  function showChanges() {
    const found = changes();
    pill.set({
      ...(found.some(change => change.held) ? {result: HELD} : {}),
      changes: found.map(({label, undo}) => ({label, undo: async () => { undo(); status.textContent = ''; await again(); }})),
    });
    card?.mark(draft.marks(levelId));
  }
  draft.onChange(() => showChanges());
  if (connects) {
    pill.setLevel({
      label: 'Capability level to configure',
      value: levelId,
      levels: (ladder().order || []).map(id => ({id, name: ladder().levels[id]?.name || id,
        refusal: () => levelRefusal(agentId, identity, id, ladder().levels[id]?.name)})),
      onChange: id => { levelId = id; status.textContent = ''; draw(); },
    });
  }
  showChanges();
}
