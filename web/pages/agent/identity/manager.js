import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createActionRow,createConfigForm,createConfigList,createLongTextRow,createNumberRow,createSelectRow,createTextRow,createToggleRow} from '../../../components/config-rows/config-rows.js';
// The limits an owner may change, in the order shown: name, title, lowest value, unit, hint.
const LIMITS=[
  ['at_once','Reviews at once',1,'','Further messages wait their turn.'],
  ['message_chars','Longest message',100,'characters','A longer message is not sent; the visitor is told the limit.'],
  ['pictures','Pictures per message',1,'',''],
  ['picture_mb','Size of the pictures together',1,'MB',''],
  ['texts_per_day','Other texts reviewed per person a day',0,'','Task edits, saved memories, edits of the Main Notes and similar.'],
  ['failed_per_day','Failed reviews not counted per person a day',0,'','A message whose review failed does not use up one of the person’s messages, up to this many.'],
  ['tests_per_day','Test messages per person a day',1,'','For the test below.'],
  ['tidies_per_day','Dictations cleaned up per person a day',0,'','For people whose messages are reviewed. Later ones stay as they were heard.'],
  ['seconds','Longest wait for a verdict',10,'seconds',''],
  ['accept_percent','Certainty to accept',50,'%','Below this the decision model leaves the message to the text model.'],
  ['refuse_percent','Certainty to refuse',50,'%','Never lower than the certainty to accept.'],
  ['earlier','Earlier messages the reviewer sees',0,'','And as many replies of the agent.'],
  ['keep_days','Days the list below goes back',1,'days','Older entries are deleted; the chats stay.'],
];
// Number rows for the limits. A value equal to the app's default is not stored, so it follows a later change of the default.
function renderLimits(body, form, chosen, {defaults, most}, disabled) {
  const heading=document.createElement('p');heading.className='ac-hint review-limits-about';
  heading.textContent='Limits. Each review asks a model at your cost. Of a long file the reviewer and the agent read the first 16,384 characters. How many messages a person may send a day is set per member level in the agent’s access settings.';body.append(heading);
  const list=createConfigList(body,{label:'Review limits'});list.classList.add('review-limits');
  const rows=LIMITS.map(([key,title,min,unit,hint])=>[key,createNumberRow(list,{title,min,max:most[key],unit,disabled,key:'limit_'+key,form,
    hint:(hint?hint+' ':'')+'Default '+defaults[key]+', at most '+most[key]+'.',value:Math.min(chosen?.[key]??defaults[key],most[key])})]);
  return {
    // Stops with the first number outside its range, or not whole: the field keeps what was typed.
    check:()=>{for(const [index,input] of [...list.querySelectorAll('input[type="number"]')].entries())if(input.value===''||!input.checkValidity()){input.focus();throw Error(LIMITS[index][1]+' must be a whole number from '+input.min+' to '+input.max);}},
    values:()=>Object.fromEntries(rows.map(([key,row])=>[key,row.getValue()]).filter(([key,value])=>value!==defaults[key])),
    show:next=>{for(const [key,row] of rows){const value=Math.min(next?.[key]??defaults[key],most[key]);row.setValue(value);form.set('limit_'+key,value,true);}},
    setDisabled:off=>{for(const [,row] of rows)row.setDisabled(off);},
  };
}
// Everything a reviewed person can send the agent, and what is left out (docs/manager.md, "Texts that are not messages").
const REVIEWED=[
  ['Messages','typed, dictated, sent while the agent works or from the website widget, events of the widget’s page, and what another agent sends.'],
  ['Forms and panels','the answers a person gives in the agent’s forms, and what the buttons of a page in Artifacts send.'],
  ['Pictures and files','as chosen under “Pictures and long files”. Of audio, video and scans only the name and type are checked.'],
  ['Tasks and plans','new words in the Tasks panel, also when they change the steps of a saved plan.'],
  ['Main Notes and memories','entries a person writes or approves, and memories they save. Main Notes of people who manage the agent are never reviewed, also when staff are.'],
  ['Automations','the instructions and other words of an automation they save.'],
  ['Outside agents and webhooks','what a person’s outside agent sends or saves here, and webhook events when the agent reads them.'],
  ['Small texts','chat titles, the focus of /compact, the note sent with a problem report, and a result typed for an interrupted action.'],
];
const NOT_REVIEWED='Not reviewed: approving, rejecting, stopping or deleting something, because it carries no words; people’s names, which the agent does not see; and the People panel, which the agent never reads. Other artifacts, such as pages and scripts, have no text a person can edit.';
function renderScope(body) {
  const box=document.createElement('details');box.className='review-scope';
  const summary=document.createElement('summary');summary.textContent='What gets reviewed when this is on';
  summary.addEventListener('click',event=>{requestTouchVibration(event);});
  const list=document.createElement('ul');
  for(const [name,text] of REVIEWED){const item=document.createElement('li'),title=document.createElement('strong');title.textContent=name+': ';item.append(title,text);list.append(item);}
  const rest=document.createElement('p');rest.textContent=NOT_REVIEWED;
  box.append(summary,list,rest);body.append(box);
}
// Expansion and enablement are independent; prompt saves retain the saved enabled state.
export function renderManager(content, agent, persist, request, agentId) {
  const settings=agent.manager_incoming_message;
  if(!settings)return;
  const {body,toggle,setExpanded}=createSubpage(content,{id:'review-incoming-messages',title:'Review incoming messages',toggleLabel:'Enable incoming-message review'});
  toggle.disabled=!agent.can_manage;
  const note=document.createElement('p');note.className='ac-hint';note.textContent='Reviews visitors’ messages. The agent’s owner and members added by hand skip review unless Also review staff is checked; people who only have an app login are reviewed. Save the settings with review on or off. Uses the models of the Message review job on this agent’s Model page. With letting through on, a message reaches the agent unreviewed when no review model answers because of an outage, a usage limit or a time-out. Reviewed pictures are checked by a text model of that job that can see images; without one they are refused. Of a reviewed long file the agent reads only the checked start. Allowed without review, pictures and long files reach the agent whole and only the words are checked.';
  renderScope(body);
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
  const attachments=createSelectRow(list,{title:'Pictures and long files',hint:'Long: over about 16,000 characters.',
    options:[['review','Review them'],['refuse','Refuse them'],['allow','Allow without review']],value:settings.attachments||'review',disabled:!agent.can_manage,key:'attachments',form});
  const status=document.createElement('span');status.setAttribute('role','status');status.setAttribute('aria-live','polite');
  body.append(note);
  const limits=agent.manager_limits?renderLimits(body,form,settings.limits,agent.manager_limits,!agent.can_manage):null;
  form.attach();body.append(status);
  if(agent.can_manage){renderTrial(body,()=>{limits?.check();return {criteria:criteria.getValue(),limits:limits?.values()||{}};},request,agentId);renderReviewed(body,request,agentId);}
  let saved={...settings},busy=false;
  const paint=()=>{toggle.checked=!!saved.enabled;};
  paint();
  const lock=off=>{toggle.disabled=off;criteria.setDisabled(off);staff.setDisabled(off);rejection.setDisabled(off);unreviewed.setDisabled(off);attachments.setDisabled(off);limits?.setDisabled(off);};
  async function commit(enabled) {
    if(busy)throw Error('A save is already running');
    if(enabled&&!criteria.getValue().trim()){paint();setExpanded(true);status.textContent='Enter an acceptance prompt before enabling review.';criteria.editor.focus();throw Error('Enter an acceptance prompt first');}
    try{limits?.check();}catch(error){paint();setExpanded(true);status.textContent=error.message;throw error;}
    busy=true;lock(true);status.textContent='Saving…';
    try {
      const result=await persist({manager_incoming_message:{enabled,criteria:criteria.getValue(),review_staff:staff.getValue(),rejection:rejection.getValue().trim(),allow_unreviewed:unreviewed.getValue(),attachments:attachments.getValue(),limits:limits?limits.values():saved.limits||{}}});
      saved={...result.manager_incoming_message};criteria.setValue(saved.criteria);staff.setValue(!!saved.review_staff);rejection.setValue(saved.rejection||'');unreviewed.setValue(!!saved.allow_unreviewed);attachments.setValue(saved.attachments||'review');paint();status.textContent='Saved';
      form.set('criteria',saved.criteria,true);form.set('review_staff',!!saved.review_staff,true);form.set('rejection',saved.rejection||'',true);form.set('allow_unreviewed',!!saved.allow_unreviewed,true);form.set('attachments',saved.attachments||'review',true);limits?.show(saved.limits);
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
function renderTrial(body, typed, request, agentId) {
  const about=document.createElement('p');about.className='ac-hint review-trial-about';
  about.textContent='Test a message: the reviewer decides with the acceptance prompt and the limits above, saved or not. The agent does not receive the message.';body.append(about);
  const list=createConfigList(body,{label:'Test a message'});
  const visitor=createTextRow(list,{title:'Earlier visitor message (optional)',stacked:true,maxLength:2000,placeholder:'Do you have summer shirts?'});
  const reply=createTextRow(list,{title:'The agent’s reply to it (optional)',stacked:true,maxLength:2000,placeholder:'Yes. Which colour would you like?'});
  const message=createTextRow(list,{title:'Message to test',stacked:true,maxLength:8000,placeholder:'light blue'});
  const outcome=document.createElement('p');outcome.className='ac-hint review-trial-outcome';outcome.setAttribute('role','status');outcome.setAttribute('aria-live','polite');
  createActionRow(list,{title:'Ask the reviewer',actions:[{label:'Test',kind:'primary',onClick:async()=>{
    outcome.textContent='';
    const {criteria,limits}=typed();
    if(!criteria.trim())throw Error('Enter an acceptance prompt first');
    if(!message.getValue().trim())throw Error('Enter a message to test');
    outcome.textContent='Checking…';
    const earlier=[['visitor',visitor.getValue()],['agent',reply.getValue()]].filter(([,text])=>text.trim()).map(([from,text])=>({from,text}));
    try {
      const result=await request('/models/agents/'+encodeURIComponent(agentId)+'/review-test','POST',{criteria,limits,message:message.getValue(),earlier});
      outcome.textContent=(result.verdict==='acceptable'?'Accepted: the agent would receive this message.'
        :result.verdict==='unacceptable'?'Refused: the agent would not receive this message.'
        :'No verdict: the review failed ('+(result.failure||'unknown reason')+').')+decidedBy(result);
    } catch(error){outcome.textContent='';throw error;}
  }}]});
  body.append(outcome);
}
// What became of real messages: the counts, then the refused and failed ones, newest first. Read when this part first comes into view.
function renderReviewed(body, request, agentId) {
  const path='/models/agents/'+encodeURIComponent(agentId)+'/reviews';
  const part=document.createElement('div');part.className='review-outcomes';body.append(part);
  const counts=document.createElement('p');counts.className='ac-hint review-outcomes-counts';counts.setAttribute('role','status');counts.textContent='Reviewed messages';part.append(counts);
  const list=createConfigList(part,{label:'Refused and failed messages'});list.hidden=true;
  const pager=createActionRow(createConfigList(part,{plain:true}),{title:'',hover:false,actions:[{label:'Show older messages',onClick:()=>load()}]});
  pager.row.classList.add('review-outcomes-more');pager.row.hidden=true;
  let next=null,totals=null,days=0;
  const paintCounts=()=>{
    const said=[totals.accepted+' accepted',totals.refused+' refused'+(totals.wrong?' ('+totals.wrong+' marked as wrong)':''),totals.failed+' failed'];
    if(totals.not_reviewed)said.push(totals.not_reviewed+' let through without review');
    const any=totals.accepted+totals.refused+totals.failed+totals.not_reviewed;
    counts.textContent=(days===1?'Last 24 hours: ':'Last '+days+' days: ')+(any?said.join(', ')+'.':'no messages were reviewed.');
  };
  async function load() {
    const page=await request(path+(next?'?before='+next:''));
    totals=page.counts;days=page.days;next=page.next;paintCounts();
    for(const item of page.messages)reviewedRow(list,item,async wrong=>{
      await request(path+'/'+item.id,'POST',{wrong});totals.wrong+=wrong?1:-1;paintCounts();
    });
    list.hidden=!list.childElementCount;pager.row.hidden=!next;pager.buttons[0].textContent='Show older messages';
  }
  const seen=new IntersectionObserver(entries=>{
    if(!entries.some(entry=>entry.isIntersecting))return;
    seen.disconnect();counts.textContent='Loading reviewed messages…';
    load().catch(error=>{counts.textContent='Reviewed messages could not be loaded: '+error.message;pager.buttons[0].textContent='Try again';pager.row.hidden=false;});
  });
  seen.observe(counts);
}
// One refused or failed message. A private or deleted chat gives only the time and the result.
function reviewedRow(list, item, mark) {
  const refused=item.status==='unacceptable',message=item.message;
  const result=refused?'Refused':'Review failed'+(item.failure?' ('+item.failure+')':'');
  const about=!message?'Message not shown: the chat is private, archived or deleted.'
    :message.text===null?'The text of this message is no longer kept.':(message.text||'(No text)')+(message.cut?'…':'');
  let wrong=item.wrong;
  const row=createActionRow(list,{title:result+' · '+new Date(item.at*1000).toLocaleString([],{dateStyle:'medium',timeStyle:'short'}),hint:about,
    actions:refused&&message?[{label:'',onClick:async()=>{await mark(!wrong);wrong=!wrong;paint();}}]:[]});
  row.row.classList.add('review-outcome');
  const label=row.row.querySelector('.cfr-label');
  label.querySelector('.list-hint').classList.toggle('review-outcome-text',!!message?.text);
  const more=document.createElement('div');more.className='list-hint';
  if(refused&&item.by)more.append(item.by==='decision'?'Decision model'+(item.confidence===null?'':', '+Math.round(item.confidence*100)+'% sure'):'Text model');
  if(message){
    const link=document.createElement('a');link.href='/app?session_id='+encodeURIComponent(message.session_id);
    link.textContent=message.sender?'Open the chat of '+message.sender:'Open the chat';
    if(more.textContent)more.append(' · ');more.append(link);
  }
  if(more.childNodes.length)label.append(more);
  const marked=document.createElement('div');marked.className='list-hint review-outcome-wrong';marked.textContent='You or a colleague marked this refusal as wrong.';label.append(marked);
  const paint=()=>{marked.hidden=!wrong;if(row.buttons[0])row.buttons[0].textContent=wrong?'Take back':'This was wrong';};
  paint();
}
