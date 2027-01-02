'use strict';
// The agent's welcome on the Chat Designer page: the text and up to four starter questions an empty
// chat with this agent shows, on every level and on websites (agent chat-config document `welcome`;
// docs/web-chat-config.md). Plain text only; never part of the conversation. Its edits wait for the
// designer's save pill: changes() lists them, save() sends them in one PATCH.
import {createListRow, createLongTextRow} from '../../../components/config-rows/config-rows.js';
import {settingCard} from '../../shared/settings-look/records.js';
import {createRowDraft} from '../../shared/settings-look/row-draft.js';

// As many, and as long, as the server takes (crates/modules/chat/src/agent_config.rs).
const MAX_STARTERS = 4, MAX_STARTER_CHARS = 120;
const trim = value => String(value || '').trim();
const filled = starters => (starters || []).map(trim).filter(Boolean);
const read = welcome => ({text: trim(welcome?.text), starters: filled(welcome?.starters)});

/** The welcome card at the end of `host`; resolves to its draft, or null when it cannot load. */
export async function createWelcome(host, request, {agentId, changed}) {
  const stack = Object.assign(document.createElement('div'), {className: 'grid grid-one cd-welcome'});
  host.append(stack);
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/welcome';
  const {say, list} = settingCard(stack, 'Welcome', 'Shown in an empty chat, on every level and on websites, until the first message.');
  let current;
  try { current = await request(path); }
  catch (error) { say('Welcome unavailable: ' + error.message, true); return null; }
  const draft = createRowDraft(read(current.welcome), changed);
  draft.add(createLongTextRow, list, 'text', {title: 'Welcome text', placeholder: 'Hi! I can help with orders, returns and opening hours.',
    maxLength: 500, minHeight: 80, clean: trim});
  draft.add(createListRow, list, 'starters', {title: 'Starter questions', hint: 'Up to ' + MAX_STARTERS + '. A tap sends one.', each: 'Starter question',
    max: MAX_STARTERS, maxLength: MAX_STARTER_CHARS, placeholder: 'Enter a question', clean: filled});
  return {
    changes: draft.changes,
    collect: draft.collect,
    reset: draft.reset,
    async save() {
      if (!draft.changes().length) return;
      const {text, starters} = draft.now;
      try {
        current = await request(path, 'PATCH', {expected_revision: current.revision, patch: {text: text || null, starters: starters.length ? starters : null}});
      } catch (error) {
        if (error.status !== 409) throw error;
        // Someone else saved meanwhile: take their revision so a second Save replaces it with these.
        current = await request(path);
        throw Error('The welcome changed elsewhere meanwhile. Press Save again to replace it with yours.');
      }
      draft.take(read({text, starters}));
    },
  };
}
