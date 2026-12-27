import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createSubpage} from '../../../components/subpage-list/subpage-list.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {createChoiceRow,createConfigList,createSelectRow,createToggleRow} from '../../../components/config-rows/config-rows.js';
const node=(tag,text='',cls='')=>{const el=document.createElement(tag);el.textContent=text;el.className=cls;return el;};
const select=(label,options,value)=>{const input=node('select','','ac-input');input.setAttribute('aria-label',label);for(const [id,text]of options){const option=node('option',text);option.value=id;input.append(option);}input.value=value;return input;};
const button=(label,action)=>{const el=node('button',label,'ac-btn');el.type='button';el.style.webkitTapHighlightColor='transparent';el.onclick=event=>{requestTouchVibration(event);action();};return el;};

/** Agent joining, privacy and ladder structure; Abilities owns capability editing. */
export function renderMemberAccess(host,agent,persist,request,{agentId,reload}) {
  const {body}=createSubpage(host,{id:'member-access',title:'Member access'});
  const status=node('p','','ac-hint');status.setAttribute('role','status');
  const settings=structuredClone(agent.member_access);
  body.append(node('p','App accounts provide login. This agent controls membership and capabilities.','ac-hint'));
  // V2 access policy as one choice over the two stored switches.
  const modes=[['anonymous','Anonymous','Anyone with the link can chat as a Visitor. Registered users join as Members.',true,true],
    ['registered','Registered','Users need an app account. Registered users join as Members; no visitor access.',false,true],
    ['authorized','Authorized','Users need an app account and an Operator\'s approval. They can request access from the agent.',false,false],
    ['visitors','Visitors only','Anyone can chat as a Visitor. Operators appoint Members.',true,false]];
  const current=()=>modes.find(mode=>mode[3]===settings.visitor_access&&mode[4]===settings.app_login_members)[0];
  // Policy and privacy save as soon as they change; a failed save puts the choice back.
  const save1=async change=>{const before={...settings};Object.assign(settings,change);try{await persist({member_access:settings});}catch(error){Object.assign(settings,before);throw error;}};
  createChoiceRow(createConfigList(body,{label:'Access policy setting'}),{title:'Access policy',value:current(),disabled:!agent.can_manage,
    options:modes.map(([value,title,hint])=>({value,title,hint})),
    onSave:value=>{const [,,,visitor,members]=modes.find(mode=>mode[0]===value);return save1({visitor_access:visitor,app_login_members:members});}});
  // Share a WebAgent link: off by default, so visitors reach this agent only through its widget's site.
  const shareList=createConfigList(body,{label:'Share a WebAgent link setting'});
  let link='';
  const linkHint=()=>'Lets signed-out visitors chat through '+link+' when the policy allows visitors. Members and Operators can always use the link.';
  const setLink=name=>{link=window.location.origin+'/app#/chat/'+encodeURIComponent(name||agentId);};
  setLink(agent.short_name);
  const share=createToggleRow(shareList,{title:'Share a WebAgent link',value:Boolean(settings.share_link),disabled:!agent.can_manage,
    hint:linkHint(),
    onSave:value=>save1({share_link:value})});
  body.append(button('Copy link',()=>{void navigator.clipboard?.writeText(link).then(()=>{status.textContent='Link copied.';},()=>{status.textContent=link;});}));
  body.append(node('p','Operators can always appoint or block individual users on the Members page. Removing an assignment restores the policy\'s automatic access.','ac-hint'));
  // People this agent serves: the owner's plan sets the most; the owner may set lower numbers.
  const plan=agent.owner_limits||{};
  if(plan.public_visitors===false)body.append(node('p','The owner\'s plan does not include signed-out visitors without a widget.','ac-hint'));
  const people=node('div','','member-level-limits'),peopleInputs={};
  for(const [key,planKey,label] of [['max_users','agent_users','People in the last 30 days'],['max_users_at_once','agent_users_at_once','People at once']]){
    const field=node('label',label,'ac-label'),input=node('input','','ac-input');input.type='number';input.min='1';input.step='1';
    input.placeholder=plan[planKey]!=null?'Plan limit: '+plan[planKey]:'No limit';input.value=settings[key]??'';input.disabled=!agent.can_manage;
    input.setAttribute('aria-label',label);field.append(input);people.append(field);peopleInputs[key]=input;
  }
  if(agent.can_manage)people.append(button('Save user limits',()=>{const change={};
    for(const [key,input] of Object.entries(peopleInputs)){const value=input.value.trim();
      if(value&&!(Number.isInteger(Number(value))&&Number(value)>=1)){status.textContent='Limits must be whole numbers of at least 1, or empty for the plan\'s limit.';return;}
      change[key]=value?Number(value):undefined;}
    status.textContent='Saving…';save1(change).then(()=>{status.textContent='Saved.';},error=>{status.textContent=error.message;});}));
  body.append(node('h4','User limits'),node('p','People in the last 30 days: new people are refused at this limit; people already using the agent keep working.','ac-hint'),
    node('p','People at once: when this many people have replies going, anyone else waits in line and their reply starts when a place frees, so they feel it as a delayed reply. Waiting messages never expire. Higher plans allow more people at once, so waits are shorter.','ac-hint'),
    node('p','A number above the owner\'s plan counts as the plan\'s limit.','ac-hint'),people);
  // Visitors and guests: the agent's guest rules and the last day's count (managers only; counts, no visitor detail).
  const guests=agent.new_guests;
  if(guests){
    const visitorTurns=[agent.capability_levels?.levels?.visitor?.daily_turns,plan.visitor_daily_turns].filter(n=>n!=null);
    const capSource=guests.plan_limit!=null&&guests.own_limit!=null?'the lower of the owner\'s plan ('+guests.plan_limit+') and this agent\'s own number ('+guests.own_limit+')'
      :guests.plan_limit!=null?'the owner\'s plan; this agent sets no lower number'
      :guests.own_limit!=null?'this agent\'s own number; the owner\'s plan sets no limit'
      :'the app\'s default; neither the owner\'s plan nor this agent sets a number';
    const facts=node('div','','member-new-guests');
    for(const text of ['New guests per day: '+guests.per_day+' ('+capSource+').','New guests in the last 24 hours: '+guests.last_24_hours+'.',
      'Messages per visitor per 24 hours: '+(visitorTurns.length?Math.min(...visitorTurns)+' (the Visitor level below'+(plan.visitor_daily_turns!=null?', capped by the owner\'s plan at '+plan.visitor_daily_turns:'')+')':'no limit from this agent (set one on the Visitor level below)')+'.',
      'Guest chats are kept '+guests.retention_days+' days after their last use ('+(plan.guest_retention_days!=null?'the owner\'s plan':'the app\'s default')+'), then '
        +(guests.archive_days>0?'kept for the owner '+guests.archive_days+' more days in the Guest archive, then deleted.':'deleted.')])facts.append(node('p',text));
    body.append(node('h4','Visitors and guests'),facts,node('p','Signed-out visitors become guests with their first message, through the app link and the website widget together; the Access policy above allows or refuses them. When the day\'s new guests are used up, new visitors see "This agent is busy, try later" until the last 24 hours\' count drops. Set the agent\'s own number under Website chat widget; the owner\'s plan caps it.','ac-hint'));
  }
  createSelectRow(createConfigList(body,{label:'Conversation privacy setting'}),{title:'Conversation privacy',value:settings.conversation_privacy,disabled:!agent.can_manage,
    hint:'Applies to new conversations. Existing conversations keep their privacy mode. Reviewable conversations disclose that Operators can read and join.',
    options:[['private','Private'],['operator_reviewable','Operator-reviewable']],onSave:value=>save1({conversation_privacy:value})});
  body.append(node('h4','Agent member levels'),node('p','Highest to lowest. Each level gets no more than the level above it: turning something off for a level turns it off for the levels below, and turning it back on brings them back unless tool.json sets them a different default. Giving a level more than the level above it is refused. Configure abilities on the Abilities page. Message limits count each user\'s messages to this agent over the last 24 hours, 7 days and 30 days; runs at once is capped by the owner\'s plan.','ac-hint'));
  const levels=agent.capability_levels;
  const save=async(next,reassignments={},confirm_expansion=false)=>{
    status.textContent='Saving…';try{await request('/agents/'+encodeURIComponent(agentId)+'/capability-ladder','PUT',{expected_revision:levels.revision,ladder:next,reassignments,confirm_expansion});await reload();}catch(error){status.textContent=error.message;}
  };
  for(const [index,id]of levels.order.entries()) {
    const level=levels.levels[id],row=node('div','','ac-row');row.style.padding='10px';row.append(node('strong',level.name));
    if(id!=='operator'){
      // Rolling-window message caps per user for this agent; Operators are never limited.
      const limits=node('div','','member-level-limits'),inputs={};
      for(const [key,label] of [['daily_turns','Messages per 24 hours'],['weekly_turns','Messages per 7 days'],['monthly_turns','Messages per 30 days'],['runs_at_once','Runs at once']]){
        const field=node('label',label,'ac-label'),input=node('input','','ac-input');input.type='number';input.min='1';input.step='1';input.placeholder='No limit';
        input.value=level[key]??'';input.disabled=!agent.can_manage;input.setAttribute('aria-label',level.name+' '+label.toLowerCase());field.append(input);limits.append(field);inputs[key]=input;
      }
      if(agent.can_manage)limits.append(button('Save limits',()=>{const next=structuredClone(levels);
        for(const [key,input] of Object.entries(inputs)){const value=input.value.trim();
          if(value&&!(Number.isInteger(Number(value))&&Number(value)>=1)){status.textContent='Limits must be whole numbers of at least 1, or empty for no limit.';return;}
          if(value)next.levels[id][key]=Number(value);else delete next.levels[id][key];}
        void save(next);}));
      row.append(limits);
    }
    if(!['operator','member','visitor'].includes(id)&&agent.can_manage){
      const name=node('input','','ac-input');name.value=level.name;name.maxLength=100;name.setAttribute('aria-label','Level name');row.append(name);
      row.append(button('Rename',()=>{const next=structuredClone(levels);next.levels[id].name=name.value.trim();void save(next);}));
      for(const [label,direction]of [['Move up',-1],['Move down',1]]) {
        const move=button(label,async()=>{const next=structuredClone(levels);[next.order[index],next.order[index+direction]]=[next.order[index+direction],next.order[index]];
          if(await confirmDialog({title:'Change the level order?',text:'New order: '+next.order.map(key=>next.levels[key].name).join(' → ')+'.\n\nIt saves only if each level still gets no more than the level above it.',approveLabel:'Change order'}))void save(next,{},true);});
        move.disabled=index+direction<=0||index+direction>=levels.order.length-1;row.append(move);
      }
      row.append(button('Delete level',()=>{
        const deletion=node('div');const replacement=select('Replacement level',levels.order.filter(key=>key!==id&&key!=='operator').map(key=>[key,levels.levels[key].name]),'member');
        deletion.append(node('p','Reassign existing members to:'),replacement,button('Confirm deletion',()=>{const next=structuredClone(levels);delete next.levels[id];next.order=next.order.filter(key=>key!==id);void save(next,{[id]:replacement.value},true);}),button('Cancel',()=>deletion.remove()));row.append(deletion);
      }));
    }
    body.append(row);
  }
  if(agent.can_manage){
    const form=node('form');const name=node('input','','ac-input');name.placeholder='New member level name';name.required=true;name.maxLength=100;name.setAttribute('aria-label','New member level name');
    const before=select('Insert new level above',levels.order.filter(id=>id!=='operator').map(id=>[id,'Above '+levels.levels[id].name]),'member');
    const add=node('button','Add new member level','ac-btn');add.type='submit';
    form.append(name,before,add);form.onsubmit=event=>{event.preventDefault();const next=structuredClone(levels),id='level_'+crypto.randomUUID().replaceAll('-','');
      next.levels[id]={...structuredClone(next.levels[before.value]),id,name:name.value.trim(),revision:1};next.order.splice(next.order.indexOf(before.value),0,id);void save(next);};body.append(form);
    const link=node('a','Manage members');link.href='/app?tab=agents&agent='+encodeURIComponent(agentId)+'&agentView=members';body.append(link);
  }
  body.append(status);
  /** The shared link follows a new short name (Profile). */
  return {rename(name){setLink(name);share.row.querySelector('.ac-ability-desc').textContent=linkHint();}};
}
