// "Member levels": names, order and message limits. What each level may do is set on Abilities.
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {createActionRow,createConfigList,createTextRow} from '../../../components/config-rows/config-rows.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {levelRefusal} from '../visitor-level.js';
import {createLimitRow,node} from './parts.js';

const LIMITS=[['daily_turns','Messages per 24 hours'],['weekly_turns','Messages per 7 days'],['monthly_turns','Messages per 30 days'],['runs_at_once','Runs at once']];
const select=(label,options,value)=>{const input=node('select','','ac-input');input.setAttribute('aria-label',label);
  for(const [id,text] of options)input.add(new Option(text,id));input.value=value;return input;};

export const levelsState=levels=>levels.order.map(id=>levels.levels[id].name).join(', ');

/** `save(change, extra)` runs `change` on a copy of the saved levels and stores it. */
export function renderLevels(body,{agentId,agent,saveLevels}) {
  const redraw=()=>renderLevels(body,{agentId,agent,saveLevels});
  const {capability_levels:levels,can_manage:manage,visitor_messages:messages,owner_limits:plan}=agent();
  const start=messages?.paying?plan?.visitor_daily_turns:null;
  body.replaceChildren(node('p','Highest to lowest. No level gets more than the level above it. Message limits count each person\'s messages to this agent; the owner\'s plan also limits runs at once. What a level may do is set on the Abilities page.','ac-hint'));
  const structural=async(change,extra)=>{await saveLevels(change,extra);redraw();};
  for(const [index,id] of levels.order.entries()){
    const level=levels.levels[id],custom=!['operator','member','visitor'].includes(id);
    const group=node('section','','member-level');group.dataset.level=id;
    group.append(node('h4',level.name,'ac-subheading'));body.append(group);
    if(id==='operator'){group.append(node('p','Operators set up this agent and manage its members. They have no message limits.','ac-hint'));continue;}
    const greyed=levelRefusal(agentId,agent(),id,level.name);
    if(greyed)group.append(node('p',greyed.text,'ac-hint member-level-closed'));
    const list=createConfigList(group,{label:level.name+' level'});
    if(greyed)list.setAttribute('aria-disabled','true');
    if(custom)createTextRow(list,{title:'Name',value:level.name,maxLength:100,disabled:!manage,onSave:async text=>{
      const name=text.trim();if(!name)throw Error('A level needs a name.');
      await structural(next=>{next.levels[id].name=name;});}});
    for(const [key,title] of LIMITS){
      // A paying owner's plan gives this one number a starting value; for anyone else it is a cap (Limits says so).
      const starts=id==='visitor'&&key==='daily_turns'&&start!=null;
      createLimitRow(list,{title,label:level.name+' '+title.toLowerCase(),value:level[key],placeholder:starts?String(start):'No limit',empty:starts?start+' a day':'no limit',disabled:!manage||!!greyed,
      ...(starts?{hint:'Starts at '+start+' with your plan. You can raise it.'}:{}),
      save:value=>saveLevels(next=>{if(value)next.levels[id][key]=value;else delete next.levels[id][key];})});
    }
    if(!custom||!manage)continue;
    const move=(label,step)=>({label,onClick:async()=>{
      const swap=next=>{const at=next.order.indexOf(id);[next.order[at],next.order[at+step]]=[next.order[at+step],next.order[at]];};
      const preview=structuredClone(levels);swap(preview);
      if(await confirmDialog({title:'Change the level order?',text:'New order: '+levelsState(preview)+'.\n\nIt saves only if each level still gets no more than the level above it.',approveLabel:'Change order'}))await structural(swap,{confirm_expansion:true});}});
    const steps=[...(index>1?[move('Move up',-1)]:[]),...(index<levels.order.length-2?[move('Move down',1)]:[])];
    const row=createActionRow(list,{title:'Order and removal',actions:[...steps,{label:'Delete level',kind:'danger',onClick:()=>askReplacement(row.row,id)}]});
  }
  if(!manage)return;
  const add=createConfigList(body,{label:'Add a member level'}),form=node('form','','member-level-add'),name=node('input','','ac-input');
  name.placeholder='New level name';name.required=true;name.maxLength=100;name.setAttribute('aria-label','New level name');
  const above=select('Place the new level above',levels.order.filter(id=>id!=='operator').map(id=>[id,'Above '+levels.levels[id].name]),'member');
  const submit=node('button','Add level','btn btn-primary'),error=node('p','','cfr-error');submit.type='submit';error.setAttribute('role','alert');
  form.append(name,above,submit,error);add.append(form);
  form.onsubmit=async event=>{event.preventDefault();requestTouchVibration(event);submit.disabled=true;error.textContent='';
    try{const id='level_'+crypto.randomUUID().replaceAll('-','');
      await structural(next=>{next.levels[id]={...structuredClone(next.levels[above.value]),id,name:name.value.trim(),revision:1};next.order.splice(next.order.indexOf(above.value),0,id);});}
    catch(failure){error.textContent=failure.message;submit.disabled=false;}};

  // People who have the level need another one, so deleting asks which.
  function askReplacement(row,id) {
    row.querySelector('.member-level-delete')?.remove();
    const box=node('div','','member-level-delete'),error=node('p','','cfr-error');error.setAttribute('role','alert');
    const to=select('Level for its members',levels.order.filter(key=>key!==id&&key!=='operator').map(key=>[key,levels.levels[key].name]),'member');
    const confirm=node('button','Delete','btn btn-danger'),cancel=node('button','Cancel','btn');confirm.type=cancel.type='button';
    cancel.onclick=event=>{requestTouchVibration(event);box.remove();};
    confirm.onclick=async event=>{requestTouchVibration(event);confirm.disabled=true;error.textContent='';
      try{await structural(next=>{delete next.levels[id];next.order=next.order.filter(key=>key!==id);},{reassignments:{[id]:to.value},confirm_expansion:true});}
      catch(failure){error.textContent=failure.message;confirm.disabled=false;}};
    box.append(node('span','Move its members to'),to,confirm,cancel,error);row.append(box);
  }
}
