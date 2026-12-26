import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createConfigForm,createConfigList,createToggleRow} from '../../../components/config-rows/config-rows.js';
// Shared-chat policy uses Identity's serialized, revision-fenced persistence.
export function renderSharedChat(host,agent,persist,request,agentId) {
  const {body:section}=createSubpage(host,{id:'shared-conversations',title:'Shared conversations'});
  const hint=document.createElement('p');hint.className='ac-hint';hint.textContent='Sharing applies immediately: while it is off, people who joined a chat cannot open it. Operator review is controlled by the privacy mode captured when each conversation was created. Joining is announced.';section.append(hint);
  const list=createConfigList(section,{label:'Shared-chat policy'}),rows={};
  // The three switches save together with one explicit Save.
  const form=createConfigForm(section,{saveLabel:'Save shared-chat policy',onSave:async values=>{
    if(!agent.can_manage)throw Error('Only an agent manager can change this policy');
    if(agent.shared_chat?.shareable&&!values.shareable&&!await mayTurnOff(request,agentId))throw Error('Sharing stays on, nothing was saved');
    const saved=await persist({shared_chat:values});agent=saved;
    for(const [key,row] of Object.entries(rows)){row.setValue(saved.shared_chat[key]);form.set(key,row.getValue(),true);}
  }});
  for(const [key,title,defaultValue] of [['shareable','Allow sharing chats',false],['help','Enable Request help',false],['initial_active','Start new chats with the agent active',true]]){
    const row=createToggleRow(list,{title,value:agent.shared_chat?.[key]??defaultValue,disabled:!agent.can_manage,key,form});
    row.control.dataset.sharedChatField=key;rows[key]=row;
  }
  form.attach();
}
const count=(n,one,many)=>n+' '+(n===1?one:many);
// Whoever joined a chat loses it when sharing goes off, so the owner is asked with the numbers.
async function mayTurnOff(request,agentId) {
  const {people,chats}=await request('/agents/'+encodeURIComponent(agentId)+'/shared-people');
  if(!people)return true;
  return confirmDialog({title:'Turn off sharing?',approveLabel:'Turn off',danger:true,
    text:count(people,'person','people')+' in '+count(chats,'chat','chats')+(people===1?' loses':' lose')+' access until you turn this on again.'});
}
