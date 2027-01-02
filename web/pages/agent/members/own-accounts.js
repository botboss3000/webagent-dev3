// The Accounts card: whose accounts the agent uses, and "Give this agent its own accounts"
// (docs/account-databases.md). The server says who loses access and with which revision; the button
// sends that revision, so a change of the agent meanwhile is refused and shown first. New members and
// guests do not raise it: the numbers say "as of now". No card when nothing can
// be changed here.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {recordCard, recordFoot} from '../../shared/settings-look/records.js';
import {count, node} from './parts.js';

const NAMES_SHOWN = 20;

export async function createAccountsCard(stack, {agentId, request, current}) {
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/accounts';
  let now;
  try { now = await request(path); } catch { return; }
  if (!current() || (now.accounts === 'app' && !now.can_change)) return;
  const {card, say} = recordCard(stack, 'Accounts');
  const facts = node('ul', 'card-note');
  facts.style.paddingInlineStart = '18px';
  card.append(facts);
  const foot = recordFoot(card);
  let busy = false;

  function draw() {
    const own = now.accounts === 'own';
    say(own ? 'This agent has its own accounts. People sign up for this agent only.'
      : 'People use their account of this app for this agent. If you give it its own accounts:');
    // Switched off while the page was open.
    if (!own && !now.can_change) {
      say('This agent can’t be given its own accounts now.');
      facts.hidden = true;
      foot.set([]);
      return;
    }
    facts.replaceChildren(...(own ? [] : effects(now.who)).map(text => node('li', '', text)));
    facts.hidden = own;
    if (own && !now.can_change) {
      say('This agent has its own accounts. It keeps them, because somebody, or a guest, already has one.');
      foot.set([]);
      return;
    }
    foot.set([own ? ['Use the app’s accounts again', () => change('app_accounts')] : ['Give this agent its own accounts', () => change('own')]]);
  }

  async function change(accounts) {
    if (busy) return;
    const own = accounts === 'own';
    if (!await confirmDialog({
      title: own ? 'Give this agent its own accounts?' : 'Use the app’s accounts again?',
      text: own ? loses(now.who) + ' You can go back only while nobody has an account here. A guest in the chat on your website counts too.'
        : 'Nobody has an account with this agent yet, so nobody loses anything.',
      approveLabel: own ? 'Give it its own accounts' : 'Use the app’s accounts', danger: own,
    })) return;
    busy = true;
    let failed = '';
    try {
      const saved = await request(path, 'PUT', {expected_revision: now.revision, accounts});
      if (saved.follow_up_error) failed = 'Changed, but some work in progress could not be stopped: ' + saved.follow_up_error;
    } catch (error) { failed = error.message; }
    // Also after a refusal: what changed meanwhile has to be read before trying again.
    try { now = await request(path); draw(); } catch (error) { failed ||= error.message; }
    if (failed) say(failed, true);
    busy = false;
  }
  draw();
}

const loses = who => (who.people || who.guests
  ? `As of now, ${count(who.people, 'person', 'people')} and ${count(who.guests, 'guest', 'guests')} lose access at once.` : 'As of now, nobody loses access.');

/** What the owner reads before the button, in full. */
function effects(who) {
  const names = who.stay.map(one => one.username);
  const more = names.length - NAMES_SHOWN;
  return [
    loses(who),
    'These people keep access: ' + names.slice(0, NAMES_SHOWN).join(', ') + (more > 0 ? ` and ${more} more` : '') + '. So do administrators.',
    who.unreadable && count(who.unreadable, 'account', 'accounts') + ' can’t be read, so it isn’t known whether they keep access.',
    'Everybody else has to sign up again for this agent, and can’t open their old chats with it.',
    'People you blocked can sign up again with a new account.',
    'Chats open on your website start again as new guests.',
    'Anybody who knows or guesses this agent’s name can see that it has its own accounts.',
  ].filter(Boolean);
}
