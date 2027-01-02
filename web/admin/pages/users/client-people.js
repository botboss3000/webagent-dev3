// People of clients' agents on the Users page: agents with accounts of their own keep their people
// apart, so the lists above do not have them. Find somebody, suspend them, restore them
// (docs/account-databases.md, "Suspending somebody in a client's accounts"). Collapsed; it asks
// the server when opened or searched.
import { el, request, button } from './support.js';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';

const PATH = '/admin/access/client-accounts';
const STATUS = { active: 'Active', suspended: 'Suspended', pending: 'Waiting for approval', unreadable: 'Cannot be read' };

function field(label, hint) {
  const wrap = el('label', 'client-people-field', label), input = el('input', 'ac-input');
  input.maxLength = 128;
  input.placeholder = hint;
  input.autocomplete = 'off';
  input.spellcheck = false;
  wrap.append(input);
  return [wrap, input];
}

function row(person, status) {
  const item = el('div', 'list-row client-person'), text = el('div', 'client-person-text');
  const guest = person.role === 'guest';
  const name = guest ? 'Guest' : person.display_name || person.username || person.user_id;
  text.append(el('div', 'members-user-name', name));
  if (!guest && person.username && person.username !== name) text.append(el('div', 'members-user-sub', person.username));
  text.append(el('div', 'members-user-sub client-person-id', person.user_id));
  const state = el('span', 'members-user-sub', '');
  item.append(text, state);
  let act;
  const show = () => {
    state.textContent = STATUS[person.status] || person.status;
    act?.remove();
    if (person.status !== 'active' && person.status !== 'suspended') return;
    const suspend = person.status === 'active';
    act = button(suspend ? 'Suspend' : 'Restore', () => change(suspend));
    act.setAttribute('aria-label', act.textContent + ' ' + (guest ? 'guest ' + person.user_id : name));
    item.append(act);
  };
  async function change(suspend) {
    const yes = await confirmDialog(suspend ? {
      title: 'Suspend ' + (guest ? 'this guest' : name) + '?',
      text: 'They are signed out everywhere at once, their open chats close and waiting work stops. They cannot sign in again until you restore them. This counts for every agent that uses the same accounts.' + (guest ? '\n\nA guest can come back as a new guest.' : ''),
      approveLabel: 'Suspend', danger: true,
    } : {
      title: 'Restore ' + (guest ? 'this guest' : name) + '?',
      text: guest ? 'Their old sign-in stays ended, and a guest has no other way in: they come back only as a new guest.' : 'They can sign in again. Their old sign-ins stay ended.',
      approveLabel: 'Restore',
    });
    if (!yes) return;
    act.disabled = true;
    status.textContent = 'Saving…';
    try {
      const answer = await request(PATH + '/' + encodeURIComponent(person.user_id), 'PUT', { expected_revision: person.access_revision, suspended: suspend });
      Object.assign(person, answer.person);
      status.textContent = (suspend ? 'Suspended.' : 'Restored.') + (answer.follow_up_error ? ' Some of their work could not be stopped yet: ' + answer.follow_up_error : '');
      show();
      act.focus();
    } catch (error) {
      status.textContent = error.message;
      act.disabled = false;
    }
  }
  show();
  return item;
}

export function clientPeopleSection() {
  const section = el('details', 'members-section client-people');
  section.append(el('summary', 'members-policy-title guest-log-summary', "People of clients' agents"));
  const intro = el('p', 'members-user-sub', 'Agents with accounts of their own keep their people apart from the lists on this page.');
  const form = el('form', 'client-people-form');
  const [agentWrap, agent] = field('Agent', 'Short name or ID');
  const [nameWrap, name] = field('Username starts with', 'Empty for everybody');
  const [siteWrap, site] = field('Or their ID on the client’s website', 'Exactly as the website has it');
  const [idWrap, id] = field('Or a person’s ID here, without an agent', '');
  const find = el('button', 'btn btn-sm', 'Find');
  find.type = 'submit';
  form.append(agentWrap, nameWrap, siteWrap, idWrap, find);
  const status = el('p', 'members-user-sub client-people-status'), list = el('div', 'list');
  status.setAttribute('role', 'status');
  section.append(intro, form, status, list);
  // One way to search at a time: what is typed empties the fields it cannot go with.
  const only = (input, others) => { input.oninput = () => { if (input.value) for (const other of others) other.value = ''; }; };
  only(id, [agent, name, site]);
  only(agent, [id]);
  only(name, [id, site]);
  only(site, [id, name]);
  let asked = 0;
  form.onsubmit = async event => {
    event.preventDefault();
    const query = new URLSearchParams();
    if (id.value.trim()) query.set('user_id', id.value.trim());
    else if (agent.value.trim()) { query.set('agent', agent.value.trim()); if (site.value.trim()) query.set('website_id', site.value.trim()); else query.set('search', name.value.trim()); }
    else { status.textContent = site.value || name.value ? 'Type the agent too.' : 'Type an agent or a person’s ID.'; return; }
    const mine = ++asked;
    status.textContent = 'Searching…';
    list.replaceChildren();
    try {
      const found = await request(PATH + '?' + query);
      if (mine !== asked) return;
      list.replaceChildren(...found.people.map(person => row(person, status)));
      status.textContent = !found.people.length ? 'Nobody found.' : found.more ? 'The first ' + found.people.length + ' are shown. Type more of the name to find the others.' : '';
    } catch (error) {
      if (mine === asked) status.textContent = error.message;
    }
  };
  let known = false;
  section.ontoggle = async () => {
    if (!section.open || known) return;
    try {
      const { groups } = await request(PATH);
      known = true;
      if (!groups) intro.textContent = 'No agent has accounts of its own, so there is nobody to find here yet.';
    } catch (error) { status.textContent = error.message; }
  };
  return section;
}
