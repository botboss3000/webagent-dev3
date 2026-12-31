// The Members and access page: Access, People, Levels and limits, Help and chats, and for the owner the
// Guest archive, as cards on one page. Setting edits wait in one draft (parts.js) for the page's save
// pill, which sends each kind in turn on the newest revision; people, levels' shape and archived chats
// change at once. A change made meanwhile in another tab is read again and kept.
import {mountSavePill} from '../../../components/save-pill/save-pill.js';
import {recordsPage} from '../../shared/settings-look/records.js';
import {createAccessCard} from './access.js';
import {createArchiveCard} from './archive.js';
import {createChatsCard} from './chats.js';
import {createLevelsCard} from './levels.js';
import {createDraft, node} from './parts.js';
import {createPeopleCard} from './people.js';

const PILL_CSS = '/web/components/save-pill/save-pill.css';

export async function renderMembers(host, request, {agentId, owned = false}) {
  if (!document.querySelector('link[href="' + PILL_CSS + '"]')) document.head.append(Object.assign(document.createElement('link'), {rel: 'stylesheet', href: PILL_CSS}));
  const generation = (host._membersGeneration || 0) + 1;
  host._membersGeneration = generation;
  const current = () => host._membersGeneration === generation;
  const id = encodeURIComponent(agentId);
  const identity = '/models/agents/' + id + '/identity';
  const widget = '/agents/' + id + '/embed';
  const stack = recordsPage(host, 'Members and access');
  const status = node('p', 'card-note', 'Loading…');
  status.setAttribute('role', 'status');
  stack.append(status);
  let agent;
  let embed;
  try { [agent, embed] = await Promise.all([request(identity), request(widget).catch(() => null)]); }
  catch (error) { status.textContent = 'Members and access could not be loaded: ' + error.message; return; }
  if (!current()) return;
  status.textContent = '';

  // One save at a time, each on the newest revision; a 409 rereads and tries once more.
  let queue = Promise.resolve();
  const serial = task => { const run = queue.then(task); queue = run.catch(() => {}); return run; };
  const again = async (send, live) => {
    try { return await send(); }
    catch (error) {
      if (error.status !== 409) throw error;
      const before = live.revision();
      await live.read();
      if (live.revision() === before) throw error;
      return send();
    }
  };
  const readAgent = async () => { agent = await request(identity); };
  const saveAccess = change => serial(async () => {
    agent = await again(() => request(identity, 'PUT', {revision: agent.revision, member_access: {...agent.member_access, ...change}}),
      {revision: () => agent.revision, read: readAgent});
  });
  const saveLevels = (change, {reassignments = {}, confirm_expansion = false} = {}) => serial(async () => {
    const send = () => {
      const ladder = structuredClone(agent.capability_levels);
      change(ladder);
      return request('/agents/' + id + '/capability-ladder', 'PUT', {expected_revision: agent.capability_levels.revision, ladder, reassignments, confirm_expansion});
    };
    const names = () => JSON.stringify(agent.capability_levels.order.map(level => agent.capability_levels.levels[level].name));
    const before = names();
    await again(send, {revision: () => agent.capability_levels.revision, read: readAgent});
    await readAgent();
    // People's badges show level names.
    if (before !== names()) people.load();
  });
  const saveGuests = value => serial(async () => {
    embed = await again(() => request(widget, 'PUT', {expected_revision: embed.revision, config: {...embed.config, new_guests_per_day: value}}),
      {revision: () => embed.revision, read: async () => { embed = await request(widget); }});
    await readAgent();
  });
  const draft = createDraft(() => refresh());
  const context = {agentId, owned, request, current, draft, agent: () => agent, embed: () => embed, saveLevels, visible: () => host.offsetParent !== null};
  const access = createAccessCard(stack, context);
  const people = createPeopleCard(stack, context);
  const cards = [access, createLevelsCard(stack, context), createChatsCard(stack, context)];
  if (owned) createArchiveCard(stack, context);
  stack.append(status);
  const pill = mountSavePill(host, {
    leavePrompt: 'This page has unsaved settings. Leave it?',
    onReset: async () => { draft.entries.clear(); status.textContent = ''; refresh(); },
    onSave: async () => {
      status.textContent = '';
      const of = part => [...draft.entries].filter(([, entry]) => entry.part === part);
      const done = found => { for (const [key] of found) draft.drop(key); };
      try {
        const accessed = of('access');
        const levels = of('level');
        const guests = of('guests');
        if (accessed.length) {
          await saveAccess(Object.fromEntries(accessed.map(([, {field, value}]) => [field, value])));
          done(accessed);
          // The people's automatic access follows who can use the agent.
          if (accessed.some(([, {field}]) => field === 'visitor_access')) people.load();
        }
        if (levels.length) {
          await saveLevels(next => {
            for (const [, {level, field, value}] of levels) {
              if (value == null) delete next.levels[level]?.[field];
              else if (next.levels[level]) next.levels[level][field] = value;
            }
          });
          done(levels);
        }
        if (guests.length) { await saveGuests(guests[0][1].value); done(guests); }
        status.textContent = 'Saved.';
      } finally {
        refresh();
      }
    },
  });
  function refresh() {
    for (const card of cards) card();
    pill.set({changes: [...draft.entries].map(([key, {label}]) => ({label, undo: async () => { draft.drop(key); refresh(); }}))});
  }
  refresh();
}
