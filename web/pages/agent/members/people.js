// "People": everyone with an entry on this agent, and adding by username.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {_fmtTime} from '../../sessions/js/adapter.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {node} from './parts.js';

/** What everyone gets without being added, by who can use the agent. */
const automatic=agent=>agent.private?'Nobody gets in without being added here.'
  :agent.member_access.visitor_access?'Everyone with an account is a Member, and visitors get the Visitor level, without being added here.'
  :'Everyone with an account is a Member without being added here. Visitors can\'t use this agent, unless you gave one a level above Visitor.';

/** Draws the group; `setState(text)` reports its state for the row in the list. */
export async function renderPeople(body,{agentId,agent,request,setState}) {
  const load=body._load=Symbol('people'),path='/agents/'+encodeURIComponent(agentId)+'/members';
  const reload=()=>renderPeople(body,{agentId,agent,request,setState});
  const status=node('p','','ac-hint');status.setAttribute('role','status');const statusText=message=>{status.textContent=message;};
  const skeleton=node('div','','members-skeleton');skeleton.setAttribute('aria-hidden','true');
  skeleton.innerHTML=['64px','78%','66%','84%','70%'].map((width,index)=>'<div class="mem-sk-row"><span class="mem-sk sk-shimmer'+(index?'':' mem-sk-head')+'" style="width:'+width+'"></span></div>').join('');
  body.replaceChildren(status,skeleton);
  try {
    const data=await request(path);if(body._load!==load)return;skeleton.remove();
    const levels=data.capability_levels;
    const choices=(current)=>{const select=node('select','','ac-input');select.setAttribute('aria-label','Agent member level');
      for(const id of levels.order){const option=node('option',levels.levels[id].name);option.value=id;select.append(option);}select.value=current;return select;};
    const update=async(body)=>{try{await request(path,'PUT',body);await reload();}catch(error){statusText(error.message);}};
    const form=node('form','','member-add'),username=node('input','','ac-input'),level=choices('member'),add=node('button','Add member','btn');
    username.placeholder='Exact app username';username.setAttribute('aria-label','Exact app username');username.required=true;add.type='submit';form.append(username,level,add);body.append(form);
    form.onsubmit=async event=>{event.preventDefault();if(level.value==='operator'&&!await confirmDialog({title:'Appoint '+username.value.trim()+' as an Agent Operator?',text:'Operators can configure this agent and manage its members; only the owner appoints Operators.',approveLabel:'Appoint'}))return;add.disabled=true;
      try{const result=await request(path+'?username='+encodeURIComponent(username.value.trim()));await update({user_id:result.user.user_id,level_id:level.value,blocked:false,expected_revision:0});}catch(error){statusText(error.message);}finally{add.disabled=false;}};
    body.append(node('p',automatic(agent())+' Removing someone\'s entry gives them back this automatic access; blocking keeps them out whatever is chosen. Counts are for this agent only.','members-notice'));
    const section=node('div','','members-section'),header=node('div','','members-section-header'),count=node('span','0','members-section-count');
    // Removed assignments and disabled accounts stay hidden unless asked for.
    let showInactive=false;const inactiveToggle=node('button','','btn btn-sm');inactiveToggle.type='button';inactiveToggle.style.webkitTapHighlightColor='transparent';inactiveToggle.style.marginLeft='auto';
    header.append(node('span','All members','members-section-title'),count,inactiveToggle);section.append(header);body.append(section);
    const wrap=node('div','','members-table-wrap'),table=node('table','','members-table'),tbody=node('tbody');
    const head=node('tr');for(const [label,cls] of [['User'],['Level'],['Access'],['Channel'],['Sessions','members-num'],['Messages','members-num'],['Last message'],['']])head.append(node('th',label,cls||''));
    table.append(node('thead'),tbody);table.tHead.append(head);wrap.append(table);section.append(wrap);
    const empty=node('div','Nobody has been added to this agent yet.','members-empty');section.append(empty);
    const blockedOf=member=>member.relationship==='revoked';
    // Owner, Operators, other access, then Blocked: the order the former sections used.
    const rank=member=>blockedOf(member)?3:member.user_id===data.owner_id?0:member.agent_operator===true?1:2;
    const access=member=>{const blocked=blockedOf(member),owner=member.user_id===data.owner_id;
      if(blocked)return ['Blocked','blocked'];if(owner)return ['Owner · Operator','ok'];if(member.agent_operator===true)return ['Operator','ok'];
      return member.access_origin==='app_login'?['App login','ok']:member.access_origin==='visitor'?['Visitor','pending']:member.access_origin==='none'?['No access','pending']:['Assigned','ok'];};
    const append=member=>{
      const blocked=blockedOf(member),owner=member.user_id===data.owner_id,operator=member.agent_operator===true,name=member.username||member.user_id,shown=member.display_name||name;
      const row=node('tr');row.dataset.inactive=String(!blocked&&!owner&&(member.access_origin==='none'||['disabled','suspended'].includes(member.account_status)));row.hidden=row.dataset.inactive==='true'&&!showInactive;
      const user=node('td'),levelCell=node('td'),accessCell=node('td'),actions=node('td','','members-actions');
      user.append(node('div',shown,'members-user-name'));if(name!==shown)user.append(node('div',name,'members-user-sub'));
      const select=choices(member.effective_level_id||member.capability_level_id);select.disabled=owner||blocked;select.style.width='auto';levelCell.append(select);
      select.onchange=async()=>{if((select.value==='operator'||operator)&&!await confirmDialog(select.value==='operator'?{title:'Appoint '+name+' as an Agent Operator?',text:'Operators can configure this agent and manage its members.',approveLabel:'Appoint'}:{title:'End the Operator appointment of '+name+'?',text:'They can no longer configure this agent or manage its members.',approveLabel:'End appointment',danger:true})){select.value=member.capability_level_id;return;}
        void update({user_id:member.user_id,level_id:select.value,blocked:false,expected_revision:member.revision});};
      const [label,tone]=access(member);accessCell.append(node('span',label,'members-status '+tone));
      const action=(text,level_id,block,tone,effect)=>{const button=node('button',text,'btn btn-sm '+tone);button.type='button';button.disabled=owner;button.style.webkitTapHighlightColor='transparent';button.onclick=async event=>{requestTouchVibration(event);if(await confirmDialog({title:text+' '+name+'?',text:effect,approveLabel:text,danger:!blocked}))void update({user_id:member.user_id,level_id,blocked:block,expected_revision:member.revision});};actions.append(button);};
      if(blocked)action('Unblock',null,false,'btn-primary','They get back the access this agent gives everyone automatically.');else{action('Remove',null,false,'','This ends their assignment. They keep the Member or Visitor access this agent gives everyone automatically.');action('Block',null,true,'btn-danger','They cannot use this agent until unblocked.');}
      row.append(user,levelCell,accessCell,node('td',(member.source_channel||'web').replace(/_/g,' ')),node('td',String(member.session_count??'—'),'members-num'),node('td',String(member.message_count??'—'),'members-num'),node('td',_fmtTime(member.last_message_at)),actions);tbody.append(row);
    };
    const show=(members,more)=>{for(const member of [...members].sort((a,b)=>rank(a)-rank(b)))append(member);paintInactive(more);};
    const paintInactive=more=>{const rows=[...tbody.rows],inactive=rows.filter(row=>row.dataset.inactive==='true').length,shown=rows.filter(row=>!row.hidden).length;
      count.textContent=(rows.length-inactive)+(more?'+':'');inactiveToggle.hidden=!inactive;inactiveToggle.textContent=showInactive?'Hide inactive':'Show inactive ('+inactive+')';
      empty.hidden=shown>0;wrap.hidden=!shown;};
    inactiveToggle.onclick=event=>{requestTouchVibration(event);showInactive=!showInactive;for(const row of tbody.rows)row.hidden=row.dataset.inactive==='true'&&!showInactive;paintInactive(count.textContent.endsWith('+'));};
    // The state line counts the people shown, not removed or refused ones.
    show(data.members||[],data.next_offset!=null);
    if(data.next_offset!=null){const more=node('button','Load more members','btn');more.type='button';let offset=data.next_offset;more.onclick=async()=>{more.disabled=true;try{const next=await request(path+'?offset='+offset);if(body._load!==load)return;offset=next.next_offset;show(next.members||[],offset!=null);more.hidden=offset==null;}catch(error){statusText(error.message);}finally{more.disabled=false;}};body.append(more);}
    const people=count.textContent;
    setState(people+(people==='1'?' person':' people'));
  }catch(error){skeleton.remove();statusText('People unavailable: '+error.message);setState('Unavailable');}
}
