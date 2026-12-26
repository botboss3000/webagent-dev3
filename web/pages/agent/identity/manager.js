import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createConfigForm,createConfigList,createLongTextRow,createTextRow,createToggleRow} from '../../../components/config-rows/config-rows.js';
// Expansion and enablement are independent; prompt saves retain the saved enabled state.
export function renderManager(content, agent, persist) {
  const settings=agent.manager_incoming_message;
  if(!settings)return;
  const {body,toggle,setExpanded}=createSubpage(content,{id:'review-incoming-messages',title:'Review incoming messages',toggleLabel:'Enable incoming-message review'});
  toggle.disabled=!agent.can_manage;
  const note=document.createElement('p');note.className='ac-hint';note.textContent='Reviews visitors’ messages. The agent’s owner and members added by hand skip review unless Also review staff is checked; people who only have an app login are reviewed. Save the settings with review on or off. Uses the model of the Manager and scheduler job on this agent’s Model page. With letting through on, a message reaches the agent unreviewed when no review model answers because of an outage, a usage limit or a time-out.';
  // The rows save together with the Save button; the header switch saves them with the new state.
  const form=createConfigForm(body,{saveLabel:'Save review settings',onSave:()=>commit(saved.enabled)});
  const list=createConfigList(body,{label:'Incoming-message review settings'});
  const criteria=createLongTextRow(list,{title:'Acceptance prompt',value:settings.criteria||'',maxLength:8192,minHeight:100,disabled:!agent.can_manage,
    placeholder:'Accept questions about clothing, sizes, availability and orders. Reject unrelated requests.',key:'criteria',form});
  const staff=createToggleRow(list,{title:'Also review staff (owner and members added by hand)',value:!!settings.review_staff,disabled:!agent.can_manage,key:'review_staff',form});
  const rejection=createTextRow(list,{title:'Reply to a refused message',hint:'What the visitor reads. Empty uses the standard text.',value:settings.rejection||'',maxLength:500,stacked:true,disabled:!agent.can_manage,
    placeholder:'Not sent: this is outside the topics this assistant can help with.',key:'rejection',form});
  const unreviewed=createToggleRow(list,{title:'Let messages through when no review model answers',hint:'Off: the visitor can try again.',
    value:!!settings.allow_unreviewed,disabled:!agent.can_manage,key:'allow_unreviewed',form});
  const status=document.createElement('span');status.setAttribute('role','status');status.setAttribute('aria-live','polite');
  body.append(note);form.attach();body.append(status);
  let saved={...settings},busy=false;
  const paint=()=>{toggle.checked=!!saved.enabled;};
  paint();
  const lock=off=>{toggle.disabled=off;criteria.setDisabled(off);staff.setDisabled(off);rejection.setDisabled(off);unreviewed.setDisabled(off);};
  async function commit(enabled) {
    if(busy)throw Error('A save is already running');
    if(enabled&&!criteria.getValue().trim()){paint();setExpanded(true);status.textContent='Enter an acceptance prompt before enabling review.';criteria.editor.focus();throw Error('Enter an acceptance prompt first');}
    busy=true;lock(true);status.textContent='Saving…';
    try {
      const result=await persist({manager_incoming_message:{enabled,criteria:criteria.getValue(),review_staff:staff.getValue(),rejection:rejection.getValue().trim(),allow_unreviewed:unreviewed.getValue()}});
      saved={...result.manager_incoming_message};criteria.setValue(saved.criteria);staff.setValue(!!saved.review_staff);rejection.setValue(saved.rejection||'');unreviewed.setValue(!!saved.allow_unreviewed);paint();status.textContent='Saved';
      form.set('criteria',saved.criteria,true);form.set('review_staff',!!saved.review_staff,true);form.set('rejection',saved.rejection||'',true);form.set('allow_unreviewed',!!saved.allow_unreviewed,true);
    } catch(error){setExpanded(true);paint();status.textContent='Save failed: '+error.message;throw error;}
    finally{busy=false;lock(!agent.can_manage);}
  }
  toggle.addEventListener('click',event=>{event.stopPropagation();commit(!saved.enabled).catch(()=>{});});
}
