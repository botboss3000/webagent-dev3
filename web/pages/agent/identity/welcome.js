import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createConfigForm, createConfigList, createLongTextRow, createTextRow} from '../../../components/config-rows/config-rows.js';
// Welcome: the text and up to four starter questions an empty chat with this agent shows, in the
// app and on websites (agent chat-config document `welcome`; docs/web-chat-config.md). Plain text
// only; never part of the conversation.
export async function renderWelcome(content, request, {agentId, canManage}) {
  if (!canManage) return;
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/welcome';
  const {body} = createSubpage(content, {id:'welcome', title:'Welcome'});
  const status = document.createElement('p');
  status.className = 'cfr-hint';
  status.textContent = 'Shown in an empty chat until the first message. Website visitors see it too while the website widget is on. Plain text; links are not clickable.';
  body.append(status);
  let current;
  try { current = await request(path); } catch (error) { status.textContent = 'Welcome unavailable: ' + error.message; return; }
  const saved = current.welcome || {text:'', starters:[]};
  const form = createConfigForm(body, {onSave: async values => {
    const starters = [0, 1, 2, 3].map(i => (values['starter_' + i] || '').trim()).filter(Boolean);
    current = await request(path, 'PATCH', {expected_revision: current.revision,
      patch: {text: (values.text || '').trim() || null, starters: starters.length ? starters : null}});
  }});
  const list = createConfigList(body, {label:'Welcome settings'});
  createLongTextRow(list, {title:'Welcome text', value: saved.text || '', placeholder:'Hi! I can help with orders, returns and opening hours.',
    maxLength:500, minHeight:80, key:'text', form});
  for (const i of [0, 1, 2, 3]) {
    createTextRow(list, {title:'Starter question ' + (i + 1), value: (saved.starters || [])[i] || '', maxLength:120,
      placeholder: i ? '' : 'Where is my order?', key:'starter_' + i, form});
  }
  form.attach();
}
