import {createSubpage,createSubpageList} from '../../../components/subpage-list/subpage-list.js';
import {mountActions} from '../../../components/actions/actions-list.js';
import {createConfigList,createSelectRow} from '../../../components/config-rows/config-rows.js';
import {accessState,renderAccess} from './access.js';
import {levelsState,renderLevels} from './levels.js';
import {limitsState,renderLimits} from './limits.js';
import {renderPeople} from './people.js';
import {renderChats} from './chats.js';
import {node} from './parts.js';

const GROUPS=[['access','Who can use this agent','door-open'],['chats','Help requests and chats','life-buoy'],
  ['people','People','users'],['levels','Member levels','layers'],
  ['limits','Limits','gauge'],['privacy','Conversation privacy','lock'],['actions','Actions','history']];
const PRIVACY=[['private','Private'],['operator_reviewable','Operator-reviewable']];

/** The Members and access page: who can use the agent, the people, their levels and the limits.
 *  Each group is one row showing its current state and opens its own page. */
export async function renderMembers(host,request,{agentId}) {
  const id=encodeURIComponent(agentId),identity='/models/agents/'+id+'/identity',widget='/agents/'+id+'/embed';
  const loading=node('p','Loading…','ac-hint');loading.setAttribute('role','status');host.replaceChildren(loading);
  let agent,embed;
  try{[agent,embed]=await Promise.all([request(identity),request(widget).catch(()=>null)]);}
  catch(error){loading.textContent='Members and access unavailable: '+error.message;return;}
  host.replaceChildren();
  const list=createSubpageList(host,{label:'Members and access',categories:GROUPS.map(([group,title,lucide])=>({id:group,title,lucide,hint:'Loading…'}))});
  list.shell.classList.add('members-access');
  const body=Object.fromEntries(GROUPS.map(([group,title])=>[group,createSubpage(list.stage,{id:group,title}).body]));

  // One save at a time, each on the newest revision. A change made meanwhile in another tab is read
  // again and kept; only the changed field is replaced.
  let queue=Promise.resolve();
  const serial=task=>{const run=queue.then(task);queue=run.catch(()=>{});return run;};
  const again=async(send,refresh)=>{try{return await send();}catch(error){if(error.status!==409)throw error;const before=refresh.revision();await refresh.read();
    if(refresh.revision()===before)throw error;return send();}};
  const readAgent={revision:()=>agent.revision,read:async()=>{agent=await request(identity);}};
  const saveAccess=change=>serial(async()=>{
    agent=await again(()=>request(identity,'PUT',{revision:agent.revision,member_access:{...agent.member_access,...change}}),readAgent);paint();
    // The people's automatic access and the Visitor fields follow the choice.
    if('visitor_access' in change){renderLevels(body.levels,context);renderLimits(body.limits,context);void renderPeople(body.people,context);}
  });
  const saveLevels=(change,{reassignments={},confirm_expansion=false}={})=>serial(async()=>{
    const send=()=>{const ladder=structuredClone(agent.capability_levels);change(ladder);
      return request('/agents/'+id+'/capability-ladder','PUT',{expected_revision:agent.capability_levels.revision,ladder,reassignments,confirm_expansion});};
    const names=levelsState(agent.capability_levels);
    await again(send,{revision:()=>agent.capability_levels.revision,read:readAgent.read});await readAgent.read();paint();
    renderLimits(body.limits,context);if(names!==levelsState(agent.capability_levels))void renderPeople(body.people,context);
  });
  const saveGuests=value=>serial(async()=>{
    embed=await again(()=>request(widget,'PUT',{expected_revision:embed.revision,config:{...embed.config,new_guests_per_day:value}}),
      {revision:()=>embed.revision,read:async()=>{embed=await request(widget);}});
    await readAgent.read();paint();
  });
  const context={agentId,request,agent:()=>agent,embed:()=>embed,saveAccess,saveLevels,saveGuests,setState:text=>list.describe('people',text)};
  const paint=()=>{list.describe('access',accessState(agent));list.describe('levels',levelsState(agent.capability_levels));list.describe('limits',limitsState(agent));
    list.describe('privacy','New conversations: '+PRIVACY.find(([value])=>value===agent.member_access.conversation_privacy)[1].toLowerCase());};

  renderAccess(body.access,context);
  renderLevels(body.levels,context);
  renderLimits(body.limits,context);
  createSelectRow(createConfigList(body.privacy,{label:'Conversation privacy setting'}),{title:'Conversation privacy',value:agent.member_access.conversation_privacy,disabled:!agent.can_manage,options:PRIVACY,
    hint:'For new conversations; existing ones keep theirs. Operators can join reviewable conversations at any time. They can open a private one only when its owner asks for help. People see a short line about this when they open a chat. While Request help is on, they can also read it there.',
    onSave:value=>saveAccess({conversation_privacy:value})});
  // Everyone's recorded actions, read-only: the chat's owner or an administrator settles them.
  const actions=node('div');
  body.actions.append(node('p','Recorded actions of everyone using this agent: publishing, pushing and other tool calls that must not happen twice. The chat\'s owner or an administrator marks an uncertain one done or failed.','members-notice'),actions);
  list.present();paint();window.lucide?.createIcons();
  void renderPeople(body.people,context);
  void renderChats(body.chats,{agentId,request,visible:()=>host.offsetParent!==null,setState:text=>list.describe('chats',text)});
  void mountActions(actions,request,'/agents/'+id+'/actions',{showSession:true,showUser:true}).then(found=>list.describe('actions',found.length?found.length+' recorded':'None recorded'));
}
