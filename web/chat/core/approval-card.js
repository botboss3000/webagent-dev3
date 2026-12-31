// The chat's card primitives and its tool approval card, shared by the app (chat-action-panel.js)
// and the public landing page (web/landing/guard-cards.js), so both show the same markup and words.
import { agentPagePath } from '../../shell/agent-address.js';
import { makeCarousel } from '../../components/carousel/carousel.js';

export function createChatActionButton({label,kind='neutral',run,title,disabled=false},{documentObject=globalThis.document,guard=fn=>fn}={}) {
  const button=documentObject.createElement('button');button.type='button';
  button.className='chat-action-action chat-action-'+kind;button.textContent=label;
  button.disabled=disabled;if(title)button.title=title;button.onclick=guard(run);return button;
}
// Raw code surface: a capped, internally scrolling <pre> with a Copy control pinned to its top-right corner.
// The control only reads text that is already rendered; it never changes what an action does.
export function createCodeBlock(text,{documentObject=globalThis.document}={}) {
  const wrap=documentObject.createElement('div');wrap.className='chat-action-code';
  const pre=documentObject.createElement('pre');pre.textContent=text;
  const copy=documentObject.createElement('button');copy.type='button';copy.className='chat-action-copy';
  const label=value=>{copy.textContent=value;copy.title=value==='Copy'?'Copy code':value;copy.setAttribute('aria-label',copy.title);};label('Copy');
  let reset=null;
  copy.onclick=async event=>{
    event?.preventDefault?.();event?.stopPropagation?.();
    let ok=true;try{await writeClipboard(pre.textContent,documentObject);}catch{ok=false;}
    label(ok?'Copied':'Copy failed');clearTimeout(reset);reset=setTimeout(()=>label('Copy'),1600);
  };
  wrap.append(pre,copy);return {wrap,pre,copy};
}
// Clipboard API first; the hidden-textarea fallback covers non-secure origins and older mobile browsers.
async function writeClipboard(text,documentObject) {
  const clipboard=globalThis.navigator?.clipboard;
  if(clipboard?.writeText&&globalThis.isSecureContext!==false){try{return await clipboard.writeText(text);}catch{}}
  const area=documentObject.createElement('textarea');area.value=text;area.setAttribute('readonly','');
  area.style.cssText='position:fixed;top:0;left:0;opacity:0;pointer-events:none';
  documentObject.body.append(area);area.select();let ok=false;
  try{ok=documentObject.execCommand('copy');}finally{area.remove();}
  if(!ok)throw Error('Copy failed');
}
// Render inert text and caller-owned detail content; callbacks retain their original authority checks.
export function createChatAction({title,message,details,body,actions=[],keepOrder=false,documentObject=globalThis.document,guard=fn=>fn}) {
  const node=documentObject.createElement('section');node.className='chat-action';
  node.setAttribute('role','group');node.setAttribute('aria-label',title);
  const heading=documentObject.createElement('div');heading.className='chat-action-heading';
  const label=documentObject.createElement('strong');label.textContent=title;heading.append(label);
  if(details)heading.append(details.toggle);node.append(heading);
  if(message!=null){const text=documentObject.createElement('p');text.className='chat-action-message';text.textContent=message;node.append(text);}
  if(details)node.append(details.body);if(body)node.append(body);
  // Every card's buttons sit on one row at the card's right edge, each its own width, the main act
  // (the approve-kind action) last so it is the right-most. A row wider than the card scrolls
  // sideways and starts scrolled to its end, so the main act shows first and the other choices are a
  // swipe away. `keepOrder` keeps the given order (a card whose main act must not sit where another
  // card's main act was).
  const lead=actions.length>1&&!keepOrder?actions.findIndex(item=>item.kind==='approve'):-1;
  const buttons=documentObject.createElement('div');buttons.className='chat-action-actions';
  const ordered=lead<0?actions:[...actions.filter((_,index)=>index!==lead),actions[lead]];
  ordered.forEach(item=>buttons.append(createChatActionButton(item,{documentObject,guard})));
  node.append(buttons);
  if(buttons.childElementCount&&typeof makeCarousel==='function'&&typeof globalThis.matchMedia==='function'&&buttons.ownerDocument===globalThis.document)makeCarousel(buttons);
  if(typeof globalThis.ResizeObserver==='function'){
    let moved=false;buttons.addEventListener?.('pointerdown',()=>{moved=true;},{passive:true});
    new globalThis.ResizeObserver(()=>{if(!moved&&buttons.scrollWidth>buttons.clientWidth)buttons.scrollLeft=buttons.scrollWidth;}).observe(buttons);
  }
  return node;
}
// The approval card for one pending tool call (docs/tool-policy.md sections 3 and 8). The app's
// composer panel and the public landing page both build it here, from the same approval fields:
// decide(decision, extra) and cancel are the caller's; the card itself sends nothing.
// connectionNames(agentId), when given, resolves to {connection id: name} for the MCP line.
export function buildApprovalCard({approval,run,active,agentId,expanded=new Set(),decide,cancel,guard=fn=>fn,connectionNames,documentObject=globalThis.document}) {
  const document=documentObject;
  const card=options=>createChatAction({...options,guard,documentObject});
  const locked=approval.can_decide===false;
  // The raw arguments use the shared capped code surface with its top-right Copy control. The server
  // leaves them out for people they are private from; then the card names the tool only.
  const input=approval.messaging_binding||approval.arguments;
  const details=createCodeBlock(JSON.stringify(input??{},null,2)).wrap;
  details.id='approval-details-'+approval.id;
  details.hidden=!expanded.has(approval.id);
  const toggle=document.createElement('button');
  toggle.type='button';
  toggle.className='chat-action-detail-toggle';
  toggle.textContent=approval.name;
  toggle.title='Show tool call details';
  toggle.setAttribute('aria-controls',details.id);
  toggle.setAttribute('aria-expanded',String(!details.hidden));
  // Keep the caller-owned expansion Set in sync with the disclosure control.
  toggle.onclick=()=>{
    details.hidden=!details.hidden;
    if(details.hidden)expanded.delete(approval.id);
    else expanded.add(approval.id);
    toggle.setAttribute('aria-expanded',String(!details.hidden));
  };
  // A request to enter Auto offers Auto or Ask with approvals kept on; leaving Plan carries the
  // agreed plan, shown here, and denying it keeps planning.
  const toAuto=approval.name==='set_execution_mode'&&approval.arguments?.mode==='auto'&&!approval.repeat_of;
  // The engine offers "Remember this approval" only where a saved approval may apply.
  const saved=!locked&&!toAuto&&approval.remember&&typeof approval.remember==='object'?rememberPicker(approval.id,approval.remember,agentId,document):null;
  // The guard's question may be kept with the answer as a training example, unless unticked.
  const example=!toAuto&&approval.guard?.can_save===true?examplePicker(document):null;
  const plan=toAuto&&approval.arguments?.plan&&typeof approval.arguments.plan==='object'?approval.arguments.plan:null;
  // While a decision is being sent the card is busy and its buttons are off, so a double tap sends one
  // request; a failure is shown on the card and the buttons come back for a retry.
  let node=null;
  const error=document.createElement('p');error.className='chat-action-message chat-action-error';error.setAttribute('role','alert');error.hidden=true;
  const pending=fn=>async()=>{
    if(node.dataset.pending)return;
    node.dataset.pending='true';node.setAttribute('aria-busy','true');error.hidden=true;
    // Buttons that are off for good (a greyed card's) stay off afterwards.
    const buttons=[...node.querySelectorAll('.chat-action-actions button')].filter(button=>!button.disabled);buttons.forEach(button=>{button.disabled=true;});
    try{await fn();}
    catch(failure){error.textContent=(failure?.message||'Your decision was not sent')+'. Try again.';error.hidden=false;}
    finally{delete node.dataset.pending;node.removeAttribute('aria-busy');buttons.forEach(button=>{button.disabled=false;});}
  };
  const actions=toAuto?[
    {label:'Authorize Auto and continue',kind:'approve',run:pending(()=>decide('approve'))},
    {label:'Continue in Ask mode',kind:'neutral',run:pending(()=>decide('approve',{alternate_mode:'ask'}))},
    {label:plan?'Keep planning':'Deny',kind:'deny',run:pending(()=>decide('deny'))}
  ]:[
    // Decision callbacks are supplied by the panel and perform the authenticated API action.
    {label:approval.repeat_of ? 'Approve repeat' : approval.new_intent_confirmation ? 'Approve additional action' : 'Approve',kind:'approve',run:pending(()=>decide('approve',{...(saved?.choice()?{remember:saved.choice()}:{}),...example?.choice()}))},
    {label:'Deny',kind:'deny',run:pending(()=>decide('deny',{...example?.choice()}))}
  ];
  if(locked)for(const item of actions){item.disabled=true;item.run=()=>{};}
  if(active?.id===run.id&&run.can_stop!==false)actions.push({label:'Cancel run',kind:'neutral',run:pending(cancel)});
  const named=input==null?' '+(approval.name||'a tool call'):'';
  node=card({title:plan?'Start this plan':toAuto?'Switch to Auto mode':Array.isArray(approval.automation_tools)?'Approve this automation':approval.messaging_binding?'Approve agent message':approval.repeat_of ? 'Run this again?' : approval.new_intent_confirmation ? 'Next action after '+approval.separate_from : approval.guard_hold ? 'Did you ask for this?' : 'Need approval:'+named,details:toAuto||input==null?undefined:{toggle,body:details},actions});
  // A staff member's request in somebody else's chat names who asks (the server's text).
  if(typeof approval.asked_by==='string'){const text=document.createElement('p');text.textContent=approval.asked_by;node.insertBefore(text,node.lastChild);}
  // The tool's repeat warning tells the user what approving may duplicate.
  if(approval.repeat_of&&typeof approval.repeat_warning==='string'){const text=document.createElement('p');text.textContent=approval.repeat_warning;node.insertBefore(text,node.lastChild);}
  // The agent's reason for repeating: required for high-risk repeats.
  if(approval.repeat_of&&typeof approval.repeat_reason==='string'&&approval.repeat_reason.trim()){const text=document.createElement('p');text.textContent='Reason: '+approval.repeat_reason;node.insertBefore(text,node.lastChild);}
  // The critical tool guard's verdict: which message it matched, or why it held the call.
  if(typeof approval.guard?.line==='string'){const text=document.createElement('p');text.textContent=approval.guard.line;node.insertBefore(text,node.lastChild);}
  if(approval.messaging_binding){const text=document.createElement('p');const b=approval.messaging_binding;text.textContent='From '+(b.source_title||b.source_session_id)+' to '+(b.target_title||b.target_session_id)+' · '+b.target_agent_id+' · '+b.delivery;node.insertBefore(text,node.lastChild);}
  // Only when the call's input was sent: a person it is private from sees just the tool's name.
  if(approval.name==='mcp_call_tool'&&input!=null)node.insertBefore(remoteCall(approval.arguments,agentId,connectionNames,document),node.lastChild);
  if(Array.isArray(approval.automation_tools))node.insertBefore(automationTools(approval.automation_tools,document),node.lastChild);
  if(saved)node.insertBefore(saved.node,node.lastChild);
  if(example)node.insertBefore(example.node,node.lastChild);
  if(plan)node.insertBefore(planSummary(plan,document),node.lastChild);
  node.insertBefore(error,node.lastChild);
  if(locked){
    node.className+=' is-waiting';
    const row=node.querySelector('.chat-action-actions');
    for(const button of row.querySelectorAll('button'))if(button.disabled)button.setAttribute('aria-disabled','true');
    const text=document.createElement('p');text.className='chat-action-waiting';text.textContent=approval.waiting_message||'Waiting for the chat owner to decide';
    node.append(text);
  }
  return node;
}
// A remote MCP call in plain view: the remote tool and the connection, by its name once known.
function remoteCall(args,agentId,connectionNames,document=globalThis.document){
  const box=document.createElement('p');box.className='chat-action-remote';
  const id=typeof args?.connection_id==='string'?args.connection_id:'';
  const strong=value=>{const el=document.createElement('strong');el.textContent=value;return el;};
  const connection=strong(id||'unknown');
  const words=value=>document.createTextNode(value);
  box.append(words('Remote tool '),strong(typeof args?.tool==='string'&&args.tool?args.tool:'unknown'),words(' on connection '),connection);
  if(id&&agentId&&typeof connectionNames==='function')Promise.resolve().then(()=>connectionNames(agentId)).then(names=>{
    const name=names?.[id];if(typeof name==='string'&&name&&name!==id)connection.textContent=name+' ('+id+')';
  }).catch(()=>{});
  return box;
}
// The critical tools an automation may use without asking again once this call is approved: each
// tool, what it is for, and the values it is limited to.
function automationTools(tools,document=globalThis.document){
  const box=document.createElement('div');box.className='chat-action-automation';
  const text=(tag,value)=>{const el=document.createElement(tag);el.textContent=value;return el;};
  box.append(text('p','Approving also lets this automation use these tools without asking, every time it runs, until it ends or changes:'));
  const list=document.createElement('ul');
  for(const entry of tools){
    if(typeof entry?.tool!=='string')continue;
    const item=document.createElement('li');item.append(text('strong',entry.tool));
    if(typeof entry.purpose==='string'&&entry.purpose)item.append(document.createTextNode(' – '+entry.purpose));
    const only=Object.entries(entry.only&&typeof entry.only==='object'?entry.only:{});
    item.append(text('small',only.length?'Only with '+only.map(([key,value])=>key+': '+(typeof value==='string'?value:JSON.stringify(value))).join(', '):'With any details'));
    list.append(item);
  }
  box.append(list);return box;
}
// "Save this check": ticked by default; the choice goes with either answer.
function examplePicker(document=globalThis.document){
  const node=document.createElement('div');node.className='chat-action-remember chat-action-example';
  const check=document.createElement('input');check.type='checkbox';check.checked=true;
  const label=document.createElement('label');label.className='chat-action-remember-toggle';label.append(check,document.createTextNode(' Save this check for training'));
  const about=document.createElement('small');about.textContent='Keeps your recent messages, this request and your answer to train the guard. Deleted with this chat.';
  node.append(label,about);
  return {node,choice:()=>({save_example:check.checked})};
}
// "Remember this approval": a checkbox, closed by default, that opens two pickers: Match (these
// values or any values) and Where (this chat, or this agent in all the owner's chats when the
// policy allows it). choice() is null while unticked.
function rememberPicker(id,offer,agentId,document=globalThis.document){
  const node=document.createElement('div');node.className='chat-action-remember';
  const check=document.createElement('input');check.type='checkbox';
  const label=document.createElement('label');label.className='chat-action-remember-toggle';label.append(check,document.createTextNode(' Remember this approval'));
  const pickers=document.createElement('div');pickers.className='chat-action-remember-pickers';pickers.hidden=true;
  const group=(title,name,options)=>{
    const set=document.createElement('fieldset');const legend=document.createElement('legend');legend.textContent=title;set.append(legend);
    options.forEach(([value,text],index)=>{const input=document.createElement('input');input.type='radio';input.name=name+'-'+id;input.value=value;input.checked=index===0;
      const option=document.createElement('label');option.append(input,document.createTextNode(' '+text));set.append(option);});
    return set;
  };
  const match=group('Match','remember-match',[['values','these values'],['any','any values']]);
  const reach=group('Where','remember-reach',offer.agent_wide===true?[['chat','this chat'],['agent','this agent, all my chats']]:[['chat','this chat']]);
  pickers.append(match,reach);
  // The agent's Permissions & Actions page lists, changes and revokes saved approvals.
  if(typeof agentId==='string'&&agentId){const manage=document.createElement('a');manage.className='chat-action-remember-manage';manage.textContent='Manage saved approvals →';
    manage.href=agentPagePath(agentId,'permissions-actions');pickers.append(manage);}
  node.append(label,pickers);
  check.onchange=()=>{pickers.hidden=!check.checked;};
  const picked=set=>set.querySelector('input:checked')?.value;
  return {node,choice:()=>check.checked?{match:picked(match),reach:picked(reach)}:null};
}
// The plan an agent hands over when leaving Plan mode: its title, goal and numbered steps, as text.
function planSummary(plan,document=globalThis.document){
  // Collapsed to its title; the summary row expands the goal, criteria, notes and steps.
  const box=document.createElement('details');box.className='chat-action-plan';
  const text=(tag,value)=>{const el=document.createElement(tag);el.textContent=String(value);return el;};
  // One line while closed: the title gives way (ellipsis) so "Show more" always shows; open, the
  // title wraps whole and the hint reads "Show less".
  const head=document.createElement('summary');const title=text('span',typeof plan.title==='string'&&plan.title?plan.title:'Plan');title.className='chat-action-plan-title';
  const more=text('span','Show more');more.className='chat-action-plan-more';head.append(title,more);box.append(head);
  box.addEventListener('toggle',()=>{more.textContent=box.open?'Show less':'Show more';});
  for(const [label,key] of [['Goal','goal'],['Done when','criteria'],['Notes','notes']])if(typeof plan[key]==='string'&&plan[key])box.append(text('p',label+': '+plan[key]));
  const steps=document.createElement('ol');
  for(const step of Array.isArray(plan.checklist)?plan.checklist.slice(0,32):[])if(typeof step?.label==='string')steps.append(text('li',step.label));
  if(steps.children.length)box.append(steps);
  return box;
}
