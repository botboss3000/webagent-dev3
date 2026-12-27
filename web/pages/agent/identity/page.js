import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSubpage, createSubpageList} from '../../../components/subpage-list/subpage-list.js';
import {renderMemberAccess} from './member-access.js';
import {renderShortName} from './short-name.js';
import { renderSharedChat } from './shared-chat.js';
import { renderEmbedSettings } from './embed.js';
import { renderClosing } from './closing.js';
import { renderInstructions } from './instructions.js';
import { renderWelcome } from './welcome.js';
import { renderVoiceOutput } from './voice.js';
import { renderManager } from './manager.js';
import { renderToolOutputPolicy } from './tool-output-policy.js';
import { renderAppearance } from './appearance.js';
import { renderChatDesigner } from './chat-designer/designer.js';
import { renderLifecycle } from './lifecycle.js';
import { builtInTemplates, loadTemplates, replaceAgentTemplate } from '../../new-agent/templates.js';
import { createActionRow, createConfigList, createLongTextRow, createSelectRow, createTextRow } from '../../../components/config-rows/config-rows.js';
import { agentBackground, agentColor, agentLetter } from '../../../components/agent-avatar/agent-avatar.js';
import { imageLibrary, imagePicker } from '../../../components/image-picker/image-picker.js';

const IDENTITY_CHANGED = 'v3:agent-identity-changed';
function announceIdentity(agentId, agent) {
  window.dispatchEvent(new CustomEvent(IDENTITY_CHANGED, {
    detail: { agent: { id: agentId, name: agent.name || '', avatar_color: agent.avatar_color || '', avatar_image: agent.avatar_image || '' } },
  }));
}

const ICONS = {
  profile: '<circle cx="12" cy="8" r="4"/><path d="M4.5 20.5a7.5 7.5 0 0 1 15 0"/>',
  'chat-designer': '<path d="M20 14a2 2 0 0 1-2 2H8l-4 4V5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2z"/><path d="m9 9 2 2 4-4"/>',
  'member-access': '<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M17 5.2a3.5 3.5 0 0 1 0 6.6"/><path d="M18.5 20a6.5 6.5 0 0 0-2.2-4.9"/>',
  'website-chat-widget': '<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a14 14 0 0 1 0 18a14 14 0 0 1 0-18"/>',
  'shared-conversations': '<path d="M20 14a2 2 0 0 1-2 2H8l-4 4V5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2z"/>',
  'duplicate-tool-results': '<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M6 15H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v1"/>',
  'lifetime-budget-retention': '<ellipse cx="12" cy="5.5" rx="8" ry="3"/><path d="M4 5.5v13c0 1.7 3.6 3 8 3s8-1.3 8-3v-13"/><path d="M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>',
  'chat-modes': '<path d="M4 7h16"/><circle cx="9" cy="7" r="2.5"/><path d="M4 17h16"/><circle cx="15" cy="17" r="2.5"/>',
  'review-incoming-messages': '<path d="M22 12h-6l-2 3h-4l-2-3H2"/><path d="M5.4 5.1 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.4-6.9A2 2 0 0 0 16.8 4H7.2a2 2 0 0 0-1.8 1.1z"/>',
  'final-response': '<circle cx="12" cy="12" r="9"/><path d="m8.5 12.5 2.5 2.5 4.5-5"/>',
  'voice-output': '<path d="M11 5 6.5 9H3v6h3.5L11 19z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M18.5 5.5a9 9 0 0 1 0 13"/>',
  'chat-configurator': '<circle cx="12" cy="12" r="9"/><path d="M12 3a9 9 0 0 0 0 18z" fill="currentColor"/>',
  'archive-delete': '<rect x="3" y="4" width="18" height="4" rx="1"/><path d="M5 8v11a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V8"/><path d="M10 12h4"/>',
};

const HINTS = {
  profile: 'Name, description and how the agent introduces itself.',
  'chat-designer': 'Click any part of a sample chat to change its look, with a theme every part inherits.',
  'member-access': 'Who can join, conversation privacy and member levels.',
  'website-chat-widget': 'Embed this agent on your own website.',
  'shared-conversations': 'Inviting others and letting people ask for help.',
  'duplicate-tool-results': 'Reference repeated tool results instead of sending them again.',
  'lifetime-budget-retention': 'Experimental lifetime and size budgets for tool results.',
  'chat-modes': 'Default mode and the instructions each mode adds.',
  'review-incoming-messages': 'Screen visitors’ messages before the agent answers.',
  'final-response': 'Promote all messages, completion flag and statement.',
  'archive-delete': 'Archive or leave this agent; unarchive or permanently delete it once archived.',
  'voice-output': 'Choose the voice that reads replies aloud, and dictation cleanup.',
  'chat-configurator': 'How this agent\u2019s chats look and behave, with a sample chat and widget to try changes on.',
};

// List order, one-line description and icon tile for each Identity category.
const CATEGORIES = Object.keys(HINTS).map(id => ({id, hint: HINTS[id], icon: ICONS[id]}));

// Adapted V2 Identity fields; V3 transport, tenant permissions and revision fencing.
export async function renderIdentity(host, request, {agentId, onSaved = () => {}}) {
  const path = '/models/agents/' + encodeURIComponent(agentId) + '/identity';
  host.replaceChildren();
  let agent;
  try { agent = await request(path); }
  catch (error) {
    const message = document.createElement('p'); message.className = 'ac-hint';
    message.setAttribute('role', 'alert'); message.textContent = 'Identity unavailable: ' + error.message;
    host.append(message); return;
  }
  onSaved(agent);
  // A save from another tab, device or agent moves the revision this page holds. Each save sends
  // only its own fields, so on that conflict refresh the revision once and send it again.
  const put = async (patch) => {
    try { return await request(path,'PUT',{revision:agent.revision,...patch}) }
    catch(error) {
      if(error.status !== 409) throw error;
      agent.revision = (await request(path)).revision;
      return request(path,'PUT',{revision:agent.revision,...patch});
    }
  };
  // Sections build in the register's off-screen staging element, which stays in the document so
  // asynchronous sections still see themselves as connected.
  const register = createSubpageList(host, {label: 'Identity settings', categories: CATEGORIES});
  const stage = register.stage;
  // Serialize saves so concurrent fields share the latest revision.
  let queue = Promise.resolve();
  const persist = (patch) => {
    const task = queue.then(async()=>{ const saved=await put(patch); agent=saved; onSaved(saved); return saved; });
    queue=task.catch(()=>{}); return task;
  };
  // An unchanged value (compared once earlier saves land) sends nothing.
  const saveField = (field, value) => {
    const task = queue.then(async()=>{ if(value!==agent[field]){ agent=await put({[field]:value}); onSaved(agent); if(['name','avatar_color','avatar_image'].includes(field)){ paintIdentity(); announceIdentity(agentId, agent); } } return agent; });
    queue=task.catch(()=>{}); return task;
  };
  const profile = createSubpage(stage, {id:'profile', title:'Profile'});
  const content = profile.body;
  const card = document.createElement('div');
  card.className = 'identity-profile';
  card.innerHTML = '<span class="identity-avatar" aria-hidden="true"></span><span class="identity-profile-text"><span class="identity-profile-name"></span><span class="identity-profile-sub"></span></span>';
  // The same avatar the sidebar and session lists show.
  const paintIdentity = () => {
    const avatar = card.querySelector('.identity-avatar');
    avatar.textContent = agentLetter(agent);
    avatar.style.background = agentBackground(agent, '');
    avatar.style.color = agentColor(agent.avatar_color) ? '#fff' : '';
  };
  paintIdentity();
  announceIdentity(agentId, agent);
  const profileName = card.querySelector('.identity-profile-name');
  profileName.textContent = agent.name || 'Unnamed agent';
  card.querySelector('.identity-profile-sub').textContent = 'Agent · ' + agentId;
  content.append(card);
  const profileList = createConfigList(content, {label:'Profile fields'});
  const nameRow = createTextRow(profileList, {title:'Name', value:agent.name||'', placeholder:'Name this agent…', disabled:!agent.can_manage,
    onSave: async value => {
      const name = value.trim();
      if(!name) throw Error('Name cannot be blank');
      await saveField('name', name);
      if(nameRow.getValue().trim() === name) nameRow.setValue(agent.name);
      profileName.textContent = agent.name || 'Unnamed agent';
      paintIdentity();
    }});
  nameRow.control.dataset.field = 'name';
  // The agent's own addresses are made from it; it saves by itself, not with the other fields.
  let memberAccess = null;
  if(agent.short_name) renderShortName(profileList, request, {agentId, value:agent.short_name, disabled:!agent.can_manage,
    onSaved: name => { agent.short_name = name; memberAccess?.rename(name); }});
  if(agent.can_manage){
    const library = imageLibrary(request, agentId);
    const pictureRow = createActionRow(profileList, {title:'Avatar picture',
      hint:'Shown instead of the agent’s initial, on the avatar colour.'});
    pictureRow.row.classList.add('identity-picture');
    pictureRow.control.dataset.field = 'avatar_image';
    const drawPicture = () => pictureRow.control.replaceChildren(imagePicker({library, value:agent.avatar_image||'', name:'Avatar picture', choose:'Choose picture…',
      used: src => src===agent.avatar_image, onPick: async link => { await saveField('avatar_image', link||''); drawPicture(); }}));
    drawPicture();
  }
  const colorRow = createTextRow(profileList, {title:'Avatar colour', value:agentColor(agent.avatar_color)||'#1D4ED8', placeholder:'#1D4ED8', disabled:!agent.can_manage,
    hint:'The colour behind the agent’s initial or picture in the sidebar, chat and sessions. Use a hex colour like #1D4ED8.',
    onSave: async value => {
      const color = agentColor(value.trim().toUpperCase());
      if(!color) throw Error('Enter an avatar colour like #1D4ED8');
      await saveField('avatar_color', color);
      if(colorRow.getValue().trim().toUpperCase() === color) colorRow.setValue(agent.avatar_color || color);
    }});
  colorRow.control.dataset.field = 'avatar_color';
  colorRow.control.maxLength = 7;
  const colorInput = document.createElement('input');
  colorInput.type = 'color';
  colorInput.className = 'cfr-colour-input';
  colorInput.value = agentColor(agent.avatar_color) || '#1D4ED8';
  colorInput.disabled = !agent.can_manage;
  colorInput.title = 'Pick avatar colour';
  colorInput.setAttribute('aria-label', 'Pick avatar colour');
  colorInput.style.marginLeft = '8px';
  colorInput.addEventListener('input', () => {
    colorRow.control.value = colorInput.value.toUpperCase();
    colorRow.control.dispatchEvent(new Event('input', {bubbles:true}));
  });
  colorInput.addEventListener('change', () => {
    colorRow.control.value = colorInput.value.toUpperCase();
    colorRow.control.dispatchEvent(new Event('input', {bubbles:true}));
  });
  const field = colorRow.row.querySelector('.cfr-field, .ac-row-control, .cfr-control, .config-row-control') || colorRow.control.parentElement;
  (field || colorRow.control).append(colorInput);
  const descriptionRow = createLongTextRow(profileList, {title:'Description', value:agent.description||'', placeholder:'Describe what this agent is for…',
    minHeight:80, disabled:!agent.can_manage, onSave: value => saveField('description', value)});
  descriptionRow.editor.area.dataset.field = 'description';
  const contactRow = createTextRow(profileList, {title:'Administrator contact email', value:agent.admin_contact_email||'',
    placeholder:'admin@example.com', maxLength:254, disabled:!agent.can_manage, stacked:true,
    hint:'Shown to chat users when this agent\'s model cannot be reached. Leave blank to show no address.',
    onSave: value => saveField('admin_contact_email', value.trim())});
  contactRow.control.dataset.field = 'admin_contact_email';
  if(agent.can_manage){
    // Chat style: replaces this agent's whole chat look with a template (docs/agent-chat-templates.md).
    const styleRow = createSelectRow(profileList, {title:'Chat style template', options:[['','Choose a template…'],...builtInTemplates], value:'',
      hint:'Replaces this agent\'s chat look. No template and WebAgent default reset it to the app\'s chat configuration; fine-tune afterwards in Chat configurator.',
      onSave: async value => {
        if(!value) return;
        const label = styleRow.control.selectedOptions[0]?.textContent || value;
        try {
          if(!await confirmDialog({title:'Replace this agent\'s chat look with “'+label+'”?', text:'Its current chat look is lost.', approveLabel:'Replace', danger:true})) return;
          await replaceAgentTemplate(request, agentId, value);
        } finally { styleRow.setValue(''); }
      }});
    styleRow.control.dataset.field = 'chat_template';
    loadTemplates().then(list => { for(const [value,label] of list) styleRow.control.add(new Option(label,value)); }).catch(()=>{});
  }
  memberAccess = renderMemberAccess(stage,agent,persist,request,{agentId,reload:()=>renderIdentity(host,request,{agentId,onSaved})});
  let widget = null; // the website widget's saved config, once read
  if(agent.can_manage)await renderEmbedSettings(stage,request,{agentId,onConfig:config=>{widget=config;}});
  renderSharedChat(stage, agent, persist, request, agentId);
  renderToolOutputPolicy(stage, agent, persist);
  const {body:modeBody}=createSubpage(stage,{id:'chat-modes',title:'Chat modes'});
  const hint = document.createElement('p'); hint.className = 'ac-hint';
  hint.textContent = 'Default mode applies to new conversations. A mode does not change what tools may do: permissions and approvals still apply, and Auto runs tools set to ask without asking.'; modeBody.append(hint);
  const oneMode = document.createElement('p'); oneMode.className = 'ac-hint';
  oneMode.textContent = 'To keep everyone else in one mode, choose it here and give the Mode control in the Chat designer\u2019s Controls to operators only.'; modeBody.append(oneMode);
  let modes = structuredClone(agent.execution_modes);
  const choices = () => modes.filter(m=>!m._deleted&&!m._new).map(m=>[m.id,m.label]);
  const modeName = id => modes.find(m=>m.id===id)?.label || id;
  // "" = no choice of this agent's own: new chats follow the app-wide default (saving "" takes a choice back).
  const menu = () => [['', 'App-wide default'+(agent.app_default_mode?' ('+modeName(agent.app_default_mode)+')':'')], ...choices()];
  const chosen = () => agent.default_execution_mode_saved ? agent.default_execution_mode : '';
  const notice = document.createElement('p'); notice.className = 'ac-hint'; notice.setAttribute('role','status');
  // The agent's own chat setting comes before this menu; say so, or a save here would seem lost.
  const overridden = document.createElement('p'); overridden.className = 'ac-hint'; overridden.dataset.field = 'own_chat_default_mode';
  const paintOverridden = () => { const own=agent.own_chat_default_mode; overridden.hidden=!own; overridden.textContent=own?'This agent\u2019s chat settings start new chats in '+modeName(own)+', which comes before this choice.':''; };
  const defaultRow = createSelectRow(createConfigList(modeBody,{label:'Default chat mode'}), {title:'Default mode', options:menu(), value:chosen(),
    disabled:!agent.can_manage, onSave: async value => { notice.textContent=''; await persist({default_execution_mode:value}); paintOverridden(); notice.textContent=value?'Default mode saved':'New chats follow the app-wide default'; }});
  const select = defaultRow.control; select.dataset.field = 'default_execution_mode';
  // Saved mode edits can rename or remove modes, so the choices are rebuilt from the saved list.
  const fill = () => { select.replaceChildren(...menu().map(([id,label])=>{ const option=document.createElement('option'); option.value=id; option.textContent=label; return option; })); defaultRow.setValue(chosen()); };
  paintOverridden(); modeBody.append(overridden);
  modeBody.append(notice);
  // Each saved mode may use its own text model from the agent's roster; a mode
  // without one uses the agent's Default model (Models page). Saved in the Model page's draft,
  // which managers publish there; only managers can read the draft.
  const draftPath='/models/agents/'+encodeURIComponent(agentId)+'/model-draft';
  let models=null;
  try { models=await request(draftPath); } catch { models=null; }
  const roster=()=>models?.draft?.roster;
  const textModels=()=>(roster()?.entry_ids||[]).filter(id=>models.models?.[id]).map(id=>[id,models.models[id].name]);
  const saveModeModel=async(modeId,entryId)=>{
    const current=await request(draftPath);
    const next=structuredClone(current.draft);
    next.roster.mode_models={...(next.roster.mode_models||{})};
    if(entryId)next.roster.mode_models[modeId]=entryId;else delete next.roster.mode_models[modeId];
    models=await request(draftPath,'PUT',{revision:current.revision,draft:next});
  };
  const editor=document.createElement('div'); editor.style.cssText='display:flex;flex-direction:column;gap:8px;padding:10px 0';modeBody.append(editor);
  const renderModes=()=>{
    editor.replaceChildren();
    modes.forEach(mode=>{
      const card=document.createElement('details');card.dataset.modeId=mode.id;card.style.cssText='border:var(--border-width) solid var(--border);border-radius:8px;padding:8px 10px;background:var(--bg-1)';
      const summary=document.createElement('summary');summary.style.cssText='cursor:pointer;display:flex;gap:8px;font-size:12px;font-weight:650';
      const nameText=document.createElement('span');summary.append(nameText);card.append(summary);
      const fields=document.createElement('div');fields.style.cssText='display:flex;flex-direction:column;gap:8px;margin-top:10px';card.append(fields);
      const save=document.createElement('button');save.type='button';save.className='ac-btn ac-btn-ghost';save.textContent='SAVE CHANGES';save.disabled=!mode._new;save.dataset.modeCardSave='';
      const status=document.createElement('span');status.setAttribute('role','status');
      const updateSummary=()=>{nameText.textContent=(mode.label||mode.id)+(mode._deleted?' (will be removed)':'');};updateSummary();
      // The card saves every mode together with its own button, so its rows only collect edits.
      const list=createConfigList(fields,{label:(mode.label||mode.id)+' settings'}),rows=[];
      for(const [key,title] of [['label','Name'],['description','Footer description'],['prompt','Prompt injection'],['turn_label','Per-turn label'],['turn_guidance','Per-turn guidance']]){
        const long=key==='prompt'||key==='turn_guidance';
        const options={title,value:mode[key]||'',disabled:!agent.can_manage};
        if(key==='turn_label')options.maxLength=60;
        if(key==='turn_guidance')Object.assign(options,{maxLength:4000,hint:'Sent with every turn in this mode, after the per-turn label. Leave both empty to send nothing.',
          tip:'The per-turn label and this text are sent to the model with every turn while the session is in this mode, after the conversation history, and never saved in it. Use it for guidance the agent must follow on every turn, on top of the mode. Through a bridge (Claude Code, OpenCode), they are added with each user message, and again at the next step when they change.'});
        const row=long?createLongTextRow(list,options):createTextRow(list,options);
        (long?row.editor.area:row.control).dataset.modeField=key;
        row.control.addEventListener('input',()=>{mode[key]=row.getValue();save.disabled=false;status.textContent='Unsaved changes';updateSummary();});
        rows.push(row);
      }
      if(!mode._new&&roster()){
        const picker=createSelectRow(list,{title:'Model',hint:'The text model chats use in this mode. Unset uses the agent\u2019s Default model. Also on the Models page; saved in its draft: publish it there.',
          options:[['','Default model'],...textModels()],value:roster().mode_models?.[mode.id]||'',
          disabled:!agent.can_manage,onSave:value=>saveModeModel(mode.id,value)});
        picker.control.dataset.modeField='model';
      }
      if(!mode.builtin&&agent.can_manage){const remove=document.createElement('button');remove.type='button';remove.className='ac-btn ac-btn-ghost';remove.textContent='Remove mode';remove.addEventListener('click',()=>{mode._deleted=true;rows.forEach(row=>row.setDisabled(true));save.disabled=false;remove.disabled=true;updateSummary();});fields.append(remove);}
      if(agent.can_manage){fields.append(save,status);save.addEventListener('click',async()=>{
        save.disabled=true;status.textContent='Saving…';
        const payload=modes.filter(m=>!m._deleted).map(({_deleted,_new,permission_policy,...m})=>m);
        const removed=modes.filter(m=>m._deleted&&roster()?.mode_models?.[m.id]).map(m=>m.id);
        try {await persist({execution_modes:payload});
          // A removed mode's model choice goes with it.
          for(const id of removed)await saveModeModel(id,'');modes=structuredClone(agent.execution_modes);fill();renderModes();notice.textContent='Mode configurations saved';}
        catch(error){status.textContent='Save failed: '+error.message;save.disabled=false;}
      });}
      editor.append(card);
    });
    if(agent.can_manage){const add=document.createElement('button');add.type='button';add.className='ac-btn ac-btn-ghost';add.textContent='Add mode';add.addEventListener('click',()=>{let n=1;while(modes.some(m=>m.id==='custom-'+n))n++;modes.push({id:'custom-'+n,label:'New mode',description:'',prompt:'',turn_label:'Harness guidance:',turn_guidance:'',builtin:false,_new:true});renderModes();});editor.append(add);}
  };renderModes();
  void renderInstructions(stage, request, {agentId, canManage: agent.can_manage});
  renderManager(stage, agent, persist, request, agentId);

  renderClosing(stage, agent, persist);
  renderVoiceOutput(stage, agent, persist);
  void renderWelcome(stage, request, {agentId, canManage: agent.can_manage});
  renderAppearance(stage, request, {agentId, canManage: agent.can_manage});
  // Whether the app has a Designer agent for the Ask tab; no answer means no tab.
  const designer = agent.can_manage ? request('/designer').catch(() => null) : null;
  renderChatDesigner(stage, request, {agentId, canManage: agent.can_manage, levels: agent.capability_levels, identity: () => agent, widget: () => widget, designer});

  await renderLifecycle(stage, request, {agentId});
  register.present();
  // `identitySection=<id>` in the address opens that page directly (the Models page links Chat modes).
  const section = new URLSearchParams(location.search).get('identitySection');
  if (section && HINTS[section]) register.open(section);
}
