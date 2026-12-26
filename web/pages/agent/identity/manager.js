import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createActionRow,createConfigForm,createConfigList,createLongTextRow,createTextRow,createToggleRow} from '../../../components/config-rows/config-rows.js';
// Expansion and enablement are independent; prompt saves retain the saved enabled state.
export function renderManager(content, agent, persist, request, agentId) {
  const settings=agent.manager_incoming_message;
  if(!settings)return;
  const {body,toggle,setExpanded}=createSubpage(content,{id:'review-incoming-messages',title:'Review incoming messages',toggleLabel:'Enable incoming-message review'});
  toggle.disabled=!agent.can_manage;
  const note=document.createElement('p');note.className='ac-hint';note.textContent='Reviews visitors’ messages. The agent’s owner and members added by hand skip review unless Also review staff is checked; people who only have an app login are reviewed. Save the settings with review on or off. Uses the models of the Message review job on this agent’s Model page. With letting through on, a message reaches the agent unreviewed when no review model answers because of an outage, a usage limit or a time-out.';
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
  if(agent.can_manage)renderTrial(body,()=>criteria.getValue(),request,agentId);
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
// Which of the job's two models gave the verdict; nothing when the job has no decision model.
function decidedBy({verdict,decision}) {
  if(!verdict||!decision)return '';
  const said=decision.model?' '+decision.model+' was '+Math.round(decision.confidence*100)+'% sure of “'+decision.choice+'”.':'';
  return decision.left_open?' The text model decided, because '+decision.left_open+'.'+said:' The decision model decided.'+said;
}
// Asks the agent's reviewer about a typed message, with the prompt above as it stands now. Nothing is sent to the agent or saved.
function renderTrial(body, criteria, request, agentId) {
  const about=document.createElement('p');about.className='ac-hint review-trial-about';
  about.textContent='Test a message: the reviewer decides with the acceptance prompt above, saved or not. The agent does not receive the message.';body.append(about);
  const list=createConfigList(body,{label:'Test a message'});
  const visitor=createTextRow(list,{title:'Earlier visitor message (optional)',stacked:true,maxLength:2000,placeholder:'Do you have summer shirts?'});
  const reply=createTextRow(list,{title:'The agent’s reply to it (optional)',stacked:true,maxLength:2000,placeholder:'Yes. Which colour would you like?'});
  const message=createTextRow(list,{title:'Message to test',stacked:true,maxLength:8000,placeholder:'light blue'});
  const outcome=document.createElement('p');outcome.className='ac-hint review-trial-outcome';outcome.setAttribute('role','status');outcome.setAttribute('aria-live','polite');
  createActionRow(list,{title:'Ask the reviewer',actions:[{label:'Test',kind:'primary',onClick:async()=>{
    outcome.textContent='';
    if(!criteria().trim())throw Error('Enter an acceptance prompt first');
    if(!message.getValue().trim())throw Error('Enter a message to test');
    outcome.textContent='Checking…';
    const earlier=[['visitor',visitor.getValue()],['agent',reply.getValue()]].filter(([,text])=>text.trim()).map(([from,text])=>({from,text}));
    try {
      const result=await request('/models/agents/'+encodeURIComponent(agentId)+'/review-test','POST',{criteria:criteria(),message:message.getValue(),earlier});
      outcome.textContent=(result.verdict==='acceptable'?'Accepted: the agent would receive this message.'
        :result.verdict==='unacceptable'?'Refused: the agent would not receive this message.'
        :'No verdict: the review failed ('+(result.failure||'unknown reason')+').')+decidedBy(result);
    } catch(error){outcome.textContent='';throw error;}
  }}]});
  body.append(outcome);
}
