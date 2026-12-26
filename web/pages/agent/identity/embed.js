import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createConfigForm,createConfigList,createToggleRow} from '../../../components/config-rows/config-rows.js';
import {renderWidgetLayout} from './widget-layout.js';
/** Loads and saves per-agent embed enablement, guest access, and exact allowed origins (`onConfig` gets them as saved); the layout and size rows are in widget-layout.js, colours and the chat button in the Chat configurator. */
export async function renderEmbedSettings(host,request,{agentId,onConfig=()=>{}}){
 const row=createSubpage(host,{id:'website-chat-widget',title:'Website chat widget',toggleLabel:'Enable website embedding'});
 const section=row.body;row.toggle.disabled=true;
 const status=document.createElement('p');status.className='ac-hint';status.setAttribute('role','status');section.append(status);
 // The owner's plan line: widget trial state and end date, refreshed after each save.
 const plan=document.createElement('p');plan.className='ac-hint';plan.dataset.widgetPlan='';section.prepend(plan);
 let current;try{current=await request('/agents/'+encodeURIComponent(agentId)+'/embed')}catch(error){status.textContent='Widget settings unavailable: '+error.message;return}
 showWidgetPlan(plan,current.widget_plan);onConfig(current.config);
 const enabled=row.toggle;enabled.checked=!!current.config.enabled;enabled.disabled=false;
 // The header switch, guest switch and origins save together with one explicit Save.
 const form=createConfigForm(section,{saveLabel:'Save widget settings',onSave:async values=>{
  current=await request('/agents/'+encodeURIComponent(agentId)+'/embed','PUT',{expected_revision:current.revision,config:{enabled:values.enabled,guest_access:values.guest_access,allowed_origins:values.allowed_origins.split(/\s+/).filter(Boolean),new_guests_per_day:Number(values.new_guests_per_day)||undefined}});
  onConfig(current.config);status.textContent='Widget settings saved';showWidgetPlan(plan,current.widget_plan);
 }});
 form.register('enabled');form.set('enabled',enabled.checked,true);enabled.addEventListener('change',()=>form.set('enabled',enabled.checked));
 const guests=createToggleRow(createConfigList(section,{label:'Widget access'}),{title:'Allow guest chat when the app admits guests',value:!!current.config.guest_access,key:'guest_access',form});
 // Origins are a list, one per line, so they keep a plain list box rather than the prose editor.
 const origins=document.createElement('textarea');origins.className='ac-input';origins.rows=3;origins.value=current.config.allowed_origins.join('\n');origins.placeholder='https://example.com';origins.setAttribute('aria-label','Allowed website origins, one per line');
 form.register('allowed_origins');form.set('allowed_origins',origins.value,true);origins.addEventListener('input',()=>form.set('allowed_origins',origins.value));
 // A daily cap on new guest accounts for this agent; empty leaves only the app-wide cap.
 const cap=document.createElement('input');cap.type='number';cap.min='1';cap.max='100000';cap.className='ac-input';cap.placeholder='App limit';cap.value=current.config.new_guests_per_day??'';cap.setAttribute('aria-label','New guests per day');
 const capLabel=document.createElement('label');capLabel.className='ac-hint';capLabel.textContent='New guests per day (empty: the app limit)';capLabel.append(cap);
 form.register('new_guests_per_day');form.set('new_guests_per_day',cap.value,true);cap.addEventListener('input',()=>form.set('new_guests_per_day',cap.value));
 const hint=document.createElement('p');hint.className='ac-hint';hint.textContent='Allow exact website origins. Agent, account and tool policies govern chat actions. Colours, corners and the chat button are in the Chat configurator.';
 section.append(origins,capLabel,hint);form.attach();
 const snippet=document.createElement('pre');snippet.style.whiteSpace='pre-wrap';snippet.style.overflowWrap='anywhere';snippet.textContent='<script src="'+location.origin+'/web/embed/loader.js" data-agent="'+agentId+'" async></script>';
 const own=document.createElement('p');own.className='ac-hint';own.textContent='To give one website a layout of its own, add data-layout="panel" or data-layout="floating" to this tag, and data-side="left" or data-side="right" for the panel’s side.';
 const placed=document.createElement('p');placed.className='ac-hint';placed.textContent='To place the chat inside a page, put an empty box where it belongs, such as <div id="chat" style="height:600px"></div>, and add data-target="#chat" to this tag. The chat fills the box and stays open.';
 section.append(snippet,own,placed);
 await renderWidgetLayout(section,request,{agentId,stage:host});
 await renderTriggerRules(section,request,agentId);
}
// Page triggers (docs/widget-triggers.md): the rules that turn the website's events into
// suggestions by the widget, edited as JSON and saved on their own (saving them does not sign
// widget visitors out). The agent's widget_triggers tool writes the same rules.
async function renderTriggerRules(section,request,agentId){
 const path='/agents/'+encodeURIComponent(agentId)+'/embed/triggers';
 const heading=document.createElement('h4');heading.className='ac-subheading';heading.textContent='Page triggers';
 const hint=document.createElement('p');hint.className='ac-hint';hint.textContent='Rules that turn website events (WebAgentWidget.trigger, data-wa-trigger, data-wa-view) into suggestions next to the widget. JSON list of rules; see docs/widget-triggers.md.';
 const status=document.createElement('p');status.className='ac-hint';status.setAttribute('role','status');
 const editor=document.createElement('textarea');editor.className='ac-input';editor.rows=8;editor.spellcheck=false;editor.setAttribute('aria-label','Page trigger rules (JSON)');editor.style.fontFamily='var(--font-mono, monospace)';
 section.append(heading,hint,editor,status);
 let current;try{current=await request(path)}catch(error){status.textContent='Trigger rules unavailable: '+error.message;editor.disabled=true;return}
 editor.value=JSON.stringify(current.rules,null,2);
 const routing=document.createElement('select');routing.className='ac-input';routing.setAttribute('aria-label','Where auto-run events go');
 for(const [value,label] of [['open_chat','The chat that is open, else the Main Chat'],['main_chat','Always the Main Chat']])routing.append(new Option('Auto-run events: '+label,value));
 routing.value=current.routing||'open_chat';editor.before(routing);
 const form=createConfigForm(section,{saveLabel:'Save trigger rules',onSave:async values=>{
  let rules;try{rules=JSON.parse(values.rules)}catch{throw Error('Rules must be valid JSON')}
  current=await request(path,'PUT',{expected_revision:current.revision,routing:values.routing,rules});
  editor.value=JSON.stringify(current.rules,null,2);form.set('rules',editor.value,true);status.textContent='Trigger rules saved';
 }});
 form.register('routing');form.set('routing',routing.value,true);routing.addEventListener('change',()=>form.set('routing',routing.value));
 form.register('rules');form.set('rules',editor.value,true);editor.addEventListener('input',()=>form.set('rules',editor.value));form.attach();
}
// Describes the agent owner's widget plan: included, not included, or the one-time trial with its end date.
function showWidgetPlan(line,plan){
 const date=at=>new Date(at*1000).toLocaleDateString(undefined,{year:'numeric',month:'short',day:'numeric'});
 const text=!plan||plan.plan==='included'?'':plan.plan==='not_included'?"The owner's plan doesn't include website widgets.":
  plan.state==='not_started'?'Widget trial: '+plan.days+' days, starting when a widget is first turned on and saved. It covers all of the owner\'s agents and runs once.':
  plan.state==='running'?'Widget trial on until '+date(plan.ends_at)+'. It covers all of the owner\'s agents and runs once.':
  'Widget trial ended on '+date(plan.ends_at)+'. Widgets are paused; their settings and visitor chats are kept. A plan that includes widgets turns them back on.';
 line.textContent=text;line.hidden=!text;line.dataset.widgetPlan=plan?.state||plan?.plan||'';
}
