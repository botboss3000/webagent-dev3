import { brand } from '../../shared-assets/brand/brand.js';
import {requestTouchVibration} from '../../components/vibrate/vibrate.js';
import {createConfigList,createTextRow,createLongTextRow,createSelectRow} from '../../components/config-rows/config-rows.js';
const node=(tag,text='',cls='')=>{const el=document.createElement(tag);el.textContent=text;el.className=cls;return el;};
import {builtInTemplates as templateOptions,loadTemplates,applyTemplateToNewAgent as applyTemplate} from '../shared/chat-templates/templates.js';
const requestId=()=>globalThis.crypto?.randomUUID?.()||'create-'+Date.now()+'-'+Math.random().toString(16).slice(2);
/** One request ID per draft: a retried submit is idempotent, a changed draft gets a new ID. */
export function renderCreateAgent(host,request,{onCreated,templates=loadTemplates}) {
  host.replaceChildren(node('h2','Create Agent'),node('p','You own the new agent. Choose its model, abilities and members next.','ac-hint'));
  const form=node('form','','ac-model-table'),submit=node('button','Create agent','btn btn-primary');
  // The shared rows only collect the draft here: the agent is created by the submit below.
  const list=createConfigList(form,{label:'New agent'});
  const name=createTextRow(list,{title:'Name',hint:'Shown on the agent card and in chat.',placeholder:'Research assistant',maxLength:200}).control;
  const description=createLongTextRow(list,{title:'Description',hint:'Helps members pick the right agent.',placeholder:'What this agent is for (optional)',maxLength:2000,bytes:true,minHeight:72});
  const instructions=createLongTextRow(list,{title:'What should this agent do?',hint:'Its main instructions; change them later under Identity → Instructions, where every save is kept.',placeholder:'Answer questions about our products politely and briefly. (optional)',maxLength:16384,bytes:true,minHeight:96});
  const style=createSelectRow(list,{title:'Chat style',hint:`Starting look for the agent's chat. No template and ${brand.name} default both follow the app's chat configuration; a template copies a saved agent's look, which you can change later under Identity → Chat configurator.`,options:templateOptions,value:'none'});
  templates().then(list=>{const select=style.control;for(const [value,label] of list)select.add(new Option(label,value));}).catch(()=>{});
  const status=node('p','','ac-hint');status.setAttribute('role','status');
  name.id='create-agent-name';name.required=true;name.autocomplete='off';
  submit.type='submit';submit.style.webkitTapHighlightColor='transparent';submit.addEventListener('click',requestTouchVibration);
  form.append(submit);
  host.append(form,status);
  let id=requestId(),draft='';
  form.onsubmit=async event=>{
    event.preventDefault();
    const body={client_request_id:id,name:name.value.trim(),description:description.getValue().trim()||null};
    if(!body.name){status.textContent='Enter a name for the agent.';name.focus();return;}
    const current=JSON.stringify([body.name,body.description]);if(draft&&draft!==current)body.client_request_id=id=requestId();draft=current;
    submit.disabled=true;status.textContent='Creating…';
    try{
      const created=await request('/models/agents','POST',body);
      let done='Created '+created.name+'.';
      try{await applyTemplate(request,created.id,style.getValue());}catch(error){done='Created '+created.name+', but its chat style was not applied: '+error.message;}
      const text=instructions.getValue().trim();
      if(text){try{await request('/agents/'+encodeURIComponent(created.id)+'/slots/identity','PUT',{content:text,expected_revision:0});}catch(error){done+=' Its instructions were not saved: '+error.message;}}
      id=requestId();draft='';form.reset();description.setValue('');instructions.setValue('');style.setValue('none');status.textContent=done;
      await onCreated(created);
    }catch(error){status.textContent='Agent not created: '+error.message;}
    finally{submit.disabled=false;}
  };
  name.focus({preventScroll:true});
}
