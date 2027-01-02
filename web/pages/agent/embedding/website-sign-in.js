// Embedding Options, card "Sign-in From Your Website" (docs/website-sign-in.md): people who are signed in on the
// owner's website use the chat as themselves. The website's server makes a short signed pass with one of the keys
// here. Every change is saved at once. A key's secret is in one answer only and stays on screen until the page is left.
import {createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {copyText} from '../../../components/models/clipboard.js';
import {agentPagePath} from '../../../shell/agent-address.js';
import {RULES, pageCode, serverCode} from './website-sign-in-code.js';
import {recordFoot, settingCard, textRow, when} from '../../shared/settings-look/records.js';

const MAX_KEYS = 2;
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});

/** `ready` resolves once the card is drawn; `absent` then tells that there is nothing to set up here. */
export function createWebsiteSignIn(stack, request, {agentId}) {
  const {card, list, say} = settingCard(stack, 'Sign-in From Your Website');
  const path = '/agents/' + encodeURIComponent(agentId) + '/client-pass';
  const body = node('div', 'site-sign-in');
  card.append(body);
  const made = {card, absent: false, ready: null};
  let now = null;
  let toggle = null;
  let language = 0;
  let fresh = null;

  const names = () => now.agents.filter(one => one.known).map(one => one.name);

  function draw() {
    toggle.setValue(now.enabled);
    toggle.setDisabled(!now.keys.length && !now.enabled);
    const shared = names();
    const unread = now.agents.filter(one => !one.known).length;
    say(['People signed in on your website chat as themselves, without signing in again.',
      shared.length ? 'The same people and keys count for ' + shared.join(', ') + '.' : '',
      unread ? `For ${unread} of your agents this could not be read.` : ''].filter(Boolean).join(' '));
    if (!now.keys.some(key => key.kid === fresh?.kid)) fresh = null;
    body.replaceChildren(...[now.restored_at && restoredPart(), fresh && secretPart(fresh), keys(), refused(), now.keys.length ? instructions() : null].filter(Boolean));
  }

  /** Runs one change and draws what the server then has; a refusal is said, over fresh values. */
  async function change(run) {
    let failed = '';
    try { now = await run() || await request(path); }
    catch (error) {
      failed = error.message;
      try { now = await request(path); } catch { /* the first error says it */ }
    }
    if (!card.isConnected) return;
    draw();
    if (failed) say(failed, true);
  }

  function keys() {
    const part = node('div', 'site-sign-in-part');
    part.append(node('h3', 'record-label', 'Keys'));
    const rows = node('div', 'list cfr-list');
    for (const key of now.keys) {
      const {row} = textRow(rows, key.kid, `Made ${when(key.created_at)}. ` + (key.last_used_at ? `Last used ${when(key.last_used_at)}.` : 'Not used yet.'));
      const remove = Object.assign(node('button', 'btn btn-sm', 'Remove'), {type: 'button'});
      remove.setAttribute('aria-label', 'Remove key ' + key.kid);
      remove.addEventListener('click', async () => {
        if (!await confirmDialog({title: 'Remove this key?', danger: true, approveLabel: 'Remove key', from: remove,
          text: 'Everybody who came in with it is signed out of the chat at once, and passes made with it are refused.'
            + (now.keys.length > 1 ? '' : ' It is the only key, so nobody can come in from your website until you make another.')})) return;
        remove.disabled = true;
        await change(() => request(path + '/keys/' + encodeURIComponent(key.kid), 'DELETE'));
      });
      const control = node('div', 'list-control');
      control.append(remove);
      row.append(control);
    }
    if (now.keys.length) part.append(rows);
    else part.append(node('p', 'record-meta', 'Make a key first. Your server signs the passes with it.'));
    const foot = recordFoot(part);
    if (now.keys.length < MAX_KEYS) foot.set([['New key', event => newKey(event.currentTarget)]]);
    else part.append(node('p', 'record-meta', 'To change keys: install the new one, see it used here, then remove the old one.'));
    return part;
  }

  async function newKey(button) {
    button.disabled = true;
    await change(async () => { fresh = await request(path + '/keys', 'POST', {}); return null; });
  }

  /** After a backup: the owner looks through the keys, and switching on ends this. */
  function restoredPart() {
    const part = node('div', 'site-sign-in-part');
    part.setAttribute('role', 'note');
    part.append(node('h3', 'record-label', 'Switched off: a backup was put back'),
      node('p', 'record-meta', `On ${when(now.restored_at)} a backup of these accounts was put back, so keys you had removed may be here again. Remove every key your server no longer uses, then switch this on.`));
    return part;
  }

  function secretPart(key) {
    const part = node('div', 'site-sign-in-part site-sign-in-secret');
    part.append(node('h3', 'record-label', 'The secret of key ' + key.kid),
      node('p', 'record-meta', 'Shown only now. Put it on your server as CHAT_SECRET, never in a page.'));
    part.append(...codeWithCopy(key.secret, 'Copy secret'));
    return part;
  }

  function refused() {
    if (!now.refused.length) return null;
    const part = node('details', 'site-sign-in-part');
    part.append(node('summary', '', 'Refused lately'));
    const rows = node('div', 'list cfr-list');
    for (const one of now.refused) textRow(rows, one.explanation, [when(one.last_at), one.repeats > 1 ? one.repeats + ' times' : '', one.origin, one.kid && 'key ' + one.kid].filter(Boolean).join(' · '));
    part.append(rows);
    return part;
  }

  function instructions() {
    const part = node('details', 'site-sign-in-part');
    part.append(node('summary', '', 'For your website’s developer'));
    const rules = node('ul', 'embed-notes');
    rules.append(...RULES.map(text => node('li', '', text)));
    const samples = serverCode(now.connection_id, now.keys.at(-1).kid);
    const server = node('div');
    const show = () => server.replaceChildren(...codeWithCopy(samples[language][1], 'Copy server code'));
    const choice = node('div', 'list cfr-list');
    createSelectRow(choice, {title: 'On your server', options: samples.map(([name], at) => [String(at), name]), value: String(language),
      onSave: async value => { language = Number(value); show(); }});
    show();
    part.append(rules, choice, server, node('h3', 'record-label', 'On every page with the chat, instead of its usual tag'),
      ...codeWithCopy(pageCode(location.origin, agentId), 'Copy page code'));
    return part;
  }

  function codeWithCopy(text, label) {
    const code = node('pre', 'record-json embed-tag', text);
    const holder = node('div');
    recordFoot(holder).set([[label, async event => {
      const button = event.currentTarget;
      try { await copyText(text); button.textContent = 'Copied'; }
      catch { window.getSelection()?.selectAllChildren(code); button.textContent = 'Selected: copy it by hand'; }
    }]]);
    return [code, holder];
  }

  async function load() {
    say('Loading…');
    try { now = await request(path); }
    catch (error) {
      // An Operator of somebody else's agent does not set this up.
      if (error.status === 403) made.absent = true;
      say('Sign-in from your website is unavailable: ' + error.message, true);
      return;
    }
    if (now.accounts === 'app') {
      made.absent = !now.own_possible;
      say('This agent uses the accounts of this app. Give it its own accounts first, under ');
      const link = Object.assign(node('a', '', 'Members & Access'), {href: agentPagePath(agentId, 'members')});
      card.querySelector('.card-hint').append(link, '.');
      list.hidden = true;
      return;
    }
    toggle = createToggleRow(list, {title: 'Let people in from your website', hint: 'Off: everybody who came in this way is signed out at once.',
      onSave: async enabled => {
        try { now = await request(path, 'PUT', {expected_revision: now.revision, enabled}); }
        catch (error) { try { now = await request(path); } catch { /* the first error says it */ } throw error; }
        finally { setTimeout(draw); }
      }});
    draw();
  }
  made.ready = load();
  return made;
}
