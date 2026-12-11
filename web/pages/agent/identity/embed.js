import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {createConfigForm,createConfigList,createToggleRow} from '../../../components/config-rows/config-rows.js';
/** Loads and saves per-agent embed enablement, guest access, and exact allowed origins; appearance stays in the chat UI profile. */
export async function renderEmbedSettings(host,request,{agentId}){
 const row=createSubpage(host,{id:'website-chat-widget',title:'Website chat widget',toggleLabel:'Enable website embedding'});
 const section=row.body;row.toggle.disabled=true;
 const status=document.createElement('p');status.className='ac-hint';status.setAttribute('role','status');section.append(status);
 // The owner's plan line: widget trial state and end date, refreshed after each save.
 const plan=document.createElement('p');plan.className='ac-hint';plan.dataset.widgetPlan='';section.prepend(plan);
 let current;try{current=await request('/agents/'+encodeURIComponent(agentId)+'/embed')}catch(error){status.textContent='Widget settings unavailable: '+error.message;return}
 showWidgetPlan(plan,current.widget_plan);
 const enabled=row.toggle;enabled.checked=!!current.config.enabled;enabled.disabled=false;
 // The header switch, guest switch and origins save together with one explicit Save.
 const form=createConfigForm(section,{saveLabel:'Save widget settings',onSave:async values=>{
  current=await request('/agents/'+encodeURIComponent(agentId)+'/embed','PUT',{expected_revision:current.revision,config:{enabled:values.enabled,guest_access:values.guest_access,allowed_origins:values.allowed_origins.split(/\s+/).filter(Boolean),new_guests_per_day:Number(values.new_guests_per_day)||undefined}});
  status.textContent='Widget settings saved';showWidgetPlan(plan,current.widget_plan);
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
 const hint=document.createElement('p');hint.className='ac-hint';hint.textContent='Allow exact website origins. Agent, account and tool policies govern chat actions. Appearance and launcher choices use chat.json → chat_widget.';
 section.append(origins,capLabel,hint);form.attach();
 const snippet=document.createElement('pre');snippet.style.whiteSpace='pre-wrap';snippet.textContent='<script src="'+location.origin+'/web/embed/loader.js" data-agent="'+agentId+'" async></script>';
 section.append(snippet);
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
