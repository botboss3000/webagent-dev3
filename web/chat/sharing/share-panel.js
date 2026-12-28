// The Share panel: makes a link to the open chat, lists the open links and says whether joined
// people may make links too. The server decides all of it (docs/shared-conversations.md); a link's
// token is only ever put in the link field and the clipboard.

import { createChoiceCards, createStepper, createSwitch } from '../../components/config-controls/config-controls.js';
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { copyText } from '../../components/models/clipboard.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { button, dayTime, node } from './panel-frame.js';

export const title = 'Share this chat';

const linkOf = (token) => new URL('/app#/join/' + encodeURIComponent(token), location.origin).href;
const FAILED = 'The link couldn\'t be made. Try again.';

/** What a link's row says about it. */
export function linkText(link) {
  return [
    link.max_joins === 1 ? 'One person' : `Group, ${link.joins} of ${link.max_joins} joined`,
    link.whole_history ? 'whole chat' : 'from joining',
    'until ' + dayTime(link.expires_at),
    ...(link.mine ? [] : [`made by ${link.made_by_name}`]),
  ].join(' · ');
}

export function fill({ body, close, people, client }) {
  const session = people.session;
  const max = people.data.links?.group_max || 50;
  const wholeAllowed = () => people.data?.access?.can_give_whole_history === true;
  const owner = () => people.data?.participants?.some((person) => person.you && person.role === 'owner') === true;

  // The form: every choice under its heading.
  const section = (label, ...rest) => {
    const part = node('section', 'share-part');
    part.append(node('h3', '', label), ...rest);
    return part;
  };
  const cards = (label, options, value, onChange) => createChoiceCards({ label, value, onChange, options: options.map(([key, text]) => ({ value: key, title: text })) });
  const limitLine = node('div', 'share-limit');
  const limit = createStepper({ label: 'How many people can join', value: people.data.links?.group_default || 10, min: 2, max });
  limitLine.append(node('span', '', 'How many people can join:'), limit.element, node('span', 'share-hint', `Up to ${max}.`));
  const history = node('p', 'share-hint');
  const who = cards('Who is the link for?', [['one', 'One person'], ['group', 'A group']], 'one', () => paintForm());
  const whole = wholeAllowed();
  const see = cards('What can they see?', [...(whole ? [['whole', 'The whole chat']] : []), ['joining', 'Only from when they join']], whole ? 'whole' : 'joining', () => paintForm());
  const lasts = cards('The link works for:', [['3600', '1 hour'], ['86400', '24 hours'], ['604800', '7 days']], '86400', () => paintForm());
  // The same request sent again after a lost answer gives the same link; a changed one is new.
  let requestId = crypto.randomUUID();
  function paintForm() {
    requestId = crypto.randomUUID();
    limitLine.hidden = who.getValue() !== 'group';
    history.textContent = !whole ? 'You joined later, so your links show the chat from now on.'
      : see.getValue() === 'whole' ? 'They can read everything written here so far, including files.'
        : 'Earlier messages and files stay hidden, and the agent doesn\'t use them for their requests. The agent still knows them when it answers you, so its answers can mention them.';
  }
  limit.input.addEventListener('change', () => { requestId = crypto.randomUUID(); });

  const error = node('p', 'share-error');
  error.setAttribute('role', 'alert');
  const create = button('Create link', (event) => { requestTouchVibration(event); void make(); }, 'btn btn-primary share-create');

  // The link just made, or one the browser would not copy by itself.
  const result = node('div', 'share-result');
  result.hidden = true;
  const field = node('input', 'ac-input ac-input-lg share-link');
  field.readOnly = true;
  field.setAttribute('aria-label', 'Link to this chat');
  field.addEventListener('focus', () => field.select());
  const told = node('p', 'share-hint share-told');
  told.setAttribute('role', 'status');
  const copyButton = button('Copy link', (event) => { requestTouchVibration(event); void copy(field.value); }, 'btn');
  const actions = node('div', 'share-actions');
  actions.append(copyButton);
  // A website's frame may lack the permission: canShare knows.
  if (navigator.canShare?.({ url: location.href }) && matchMedia('(pointer: coarse)').matches) {
    actions.append(button('Send', (event) => { requestTouchVibration(event); void navigator.share({ url: field.value }).catch(() => {}); }));
  }
  const reach = node('p', 'share-hint');
  result.append(field, actions, told, reach);
  let shownLink = '';
  function showLink(id, token, single) {
    shownLink = id;
    field.value = linkOf(token);
    reach.textContent = single ? 'The first person who opens it can join.' : 'Anyone with this link can join until it is used up, expires or you turn it off.';
    told.textContent = '';
    result.hidden = false;
  }
  function hideLink() {
    shownLink = '';
    field.value = '';
    result.hidden = true;
  }
  async function copy(link) {
    try { await copyText(link); told.textContent = 'Link copied'; return true; }
    catch { field.focus(); field.select(); return false; }
  }

  async function make() {
    if (create.disabled) return;
    create.disabled = true;
    error.textContent = '';
    const single = who.getValue() === 'one';
    try {
      const made = await client.invite(session, { client_request_id: requestId, expires_in: Number(lasts.getValue()),
        max_joins: single ? 1 : limit.getValue(), whole_history: see.getValue() === 'whole' });
      requestId = crypto.randomUUID();
      showLink(made.id, made.token, single);
      result.scrollIntoView({ block: 'nearest' });
      copyButton.focus({ preventScroll: true });
      await people.refresh().catch(() => {});
    } catch (failure) {
      // The limit of open links is a setting, so the server says it.
      error.textContent = failure.status === 409 ? failure.message : FAILED;
    } finally { create.disabled = false; }
  }

  // The open links: a row stays the same element while its link does.
  const list = node('div', 'share-links');
  const links = section('Links', list);
  const rows = new Map();
  function rowOf(link) {
    const row = node('div', 'share-link-row');
    const said = node('p', 'share-link-text');
    const note = node('p', 'share-error');
    note.setAttribute('role', 'status');
    const act = async (work) => {
      for (const item of row.querySelectorAll('button')) item.disabled = true;
      note.textContent = '';
      try { await work(); }
      catch (failure) { note.textContent = failure.status === 404 ? 'This link doesn\'t work any more.' : 'That didn\'t work. Try again.'; void people.refresh().catch(() => {}); }
      finally { for (const item of row.querySelectorAll('button')) item.disabled = false; }
    };
    const buttons = node('div', 'share-actions');
    const copyRow = button('Copy link', (event) => {
      requestTouchVibration(event);
      void act(async () => {
        const { token } = await client.inviteLink(session, link.id);
        // A browser that refuses the clipboard after the wait gets the link to copy by hand.
        if (await copyText(linkOf(token)).then(() => true, () => false)) { copyRow.textContent = 'Link copied'; setTimeout(() => { copyRow.textContent = 'Copy link'; }, 2000); }
        else { showLink(link.id, token, link.max_joins === 1); field.focus(); }
      });
    }, 'btn btn-sm');
    buttons.append(copyRow, button('Turn off', async (event) => {
      requestTouchVibration(event);
      if (!await confirmDialog({ title: 'Turn off this link?', text: 'People who already joined stay in the chat.', approveLabel: 'Turn off', danger: true, from: list })) return;
      void act(async () => {
        await client.revokeInvite(session, link.id, { client_request_id: crypto.randomUUID() });
        await people.refresh().catch(() => {});
      });
    }, 'btn btn-sm'));
    row.append(said, buttons, note);
    return { row, said };
  }
  function paintLinks() {
    const open = (people.data?.invitations || []).filter((link) => link.state === 'open' && link.expires_at * 1000 > Date.now());
    for (const [id, held] of rows) if (!open.some((link) => link.id === id)) { held.row.remove(); rows.delete(id); }
    open.forEach((link, index) => {
      if (!rows.has(link.id)) rows.set(link.id, rowOf(link));
      const { row, said } = rows.get(link.id);
      const text = linkText(link);
      if (said.textContent !== text) said.textContent = text;
      if (list.children[index] !== row) list.insertBefore(row, list.children[index] || null);
    });
    links.hidden = !open.length;
  }

  // Joined people's own links: the owner's switch.
  const others = node('div', 'share-switch');
  const othersText = node('div');
  othersText.append(node('h3', '', 'Joined people can invite too'), node('p', 'share-hint', 'They can make their own links. You can see and turn off every link.'));
  const othersError = node('p', 'share-error');
  othersError.setAttribute('role', 'alert');
  let saving = false;
  const allow = createSwitch({ label: 'Joined people can invite too', onChange: async (allowed) => {
    saving = true;
    allow.setDisabled(true);
    othersError.textContent = '';
    try {
      const theirs = (people.data?.invitations || []).some((link) => !link.mine && link.state === 'open');
      if (!allowed && theirs && !await confirmDialog({ title: 'Joined people can invite too', text: 'Links made by others stop working.', approveLabel: 'Turn off', danger: true, from: list })) { allow.setValue(true); return; }
      await client.peopleInvite(session, { allowed, expected_revision: people.data?.people?.revision || 0 });
      await people.refresh().catch(() => {});
    } catch {
      allow.setValue(!allowed);
      othersError.textContent = 'Not saved. Try again.';
      await people.refresh().catch(() => {});
    } finally {
      saving = false;
      allow.setDisabled(false);
      allow.setValue(people.data?.people?.joined_can_invite === true);
    }
  } });
  others.append(othersText, allow.element, othersError);

  const asks = node('p', 'share-hint', 'While others are in this chat, the agent always asks you before it does something.');
  body.append(section('Who is the link for?', who.element, limitLine), section('What can they see?', see.element, history),
    section('The link works for:', lasts.element), create, error, result, links, others, asks);
  paintForm();
  const stop = people.subscribe((data) => {
    // Another chat, or no longer allowed to invite here.
    if (people.session !== session || data?.access?.can_invite !== true) { setTimeout(close); return; }
    others.hidden = asks.hidden = !owner();
    if (!saving) allow.setValue(data.people?.joined_can_invite === true);
    if (shownLink && (data.invitations || []).some((link) => link.id === shownLink && link.state !== 'open')) hideLink();
    paintLinks();
  });
  return () => { stop(); hideLink(); };
}
