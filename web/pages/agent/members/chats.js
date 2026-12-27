// "Help requests and chats": the people waiting for someone from the team, and the chats staff may join.
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {openInChat} from '../../../shell/open-chat.js';
import {_fmtTime} from '../../sessions/js/adapter.js';
import {node} from './parts.js';

const REFRESH_MS=60000;

/** Draws the group and reads it again every minute while the page is on screen. `visible()` is
 *  whether the Members page shows; `setState(text)` reports the group's state for its row. */
export function renderChats(body,{agentId,request,visible,setState}) {
  const path='/agents/'+encodeURIComponent(agentId)+'/shared-sessions';
  let data=null,extended=false,busy=false,ticks=[];
  const status=node('p','','ac-hint staff-chats-status');status.setAttribute('role','status');
  const section=(title,hint)=>{
    const root=node('section','','members-section'),head=node('div','','members-section-header'),count=node('span','','members-section-count');
    const list=node('ul','','staff-chats'),empty=node('div','','members-empty');
    head.append(node('span',title,'members-section-title'),count);root.append(head,node('p',hint,'staff-chats-hint'),list,empty);
    list.setAttribute('aria-label',title);count.hidden=empty.hidden=true;
    return {root,count,list,empty};
  };
  const help=section('Help requests','People waiting for someone from the team.');
  const chats=section('Chats','Chats you can join. Everyone in a chat sees when you join.');
  const more=node('button','Show more','btn btn-ghost staff-chats-more');more.type='button';more.hidden=true;chats.root.append(more);
  body.replaceChildren(status,help.root,chats.root);

  /** One action at a time; the minute's refresh waits for it. */
  const act=async(event,task)=>{
    const button=event.currentTarget;requestTouchVibration(event);
    if(busy)return;
    busy=button.disabled=true;status.textContent='';
    try{await task();}catch(error){status.textContent=error.message;}finally{busy=button.disabled=false;}
  };
  const open=(event,item)=>act(event,async()=>{
    if(!item.in_chat){
      try{await request('/sessions/'+encodeURIComponent(item.session_id)+'/join','POST',{});}
      catch(error){
        // The request ended or the chat was closed to the team since the list was read.
        if(error.status!==404)throw error;
        await refresh();throw Error('This chat can\'t be joined any more.');
      }
      await refresh().catch(()=>{});
    }
    await openInChat(item.session_id);
  });
  const row=(item,about,tone,reason)=>{
    const li=node('li','','staff-chat'),text=node('div','','staff-chat-text'),when=node('span','','staff-chat-when');
    const button=node('button',item.in_chat?'Open chat':'Join chat','btn '+tone);button.type='button';
    const person=item.person||'Someone';
    button.setAttribute('aria-label',button.textContent+' with '+person);
    button.onclick=event=>void open(event,item);
    const tick=()=>{when.textContent=about(item);};tick();ticks.push(tick);
    text.append(node('strong',person),when);
    if(reason)text.append(node('span','Reason: '+reason,'staff-chat-reason'));
    if(item.in_chat)text.append(node('span','You\'re in this chat','staff-chat-in'));
    li.append(text,button);return li;
  };
  function draw() {
    ticks=[];
    help.list.replaceChildren(...data.requests.map(item=>row(item,({request:asked})=>'asked '+_fmtTime(asked.requested_at),'btn-primary',item.request.reason)));
    chats.list.replaceChildren(...data.chats.map(item=>row(item,({started_at,last_active_at})=>
      'started '+new Date(started_at*1000).toLocaleDateString([],{dateStyle:'medium'})+', last active '+_fmtTime(last_active_at),'btn-ghost')));
    help.count.textContent=String(data.requests.length);help.count.hidden=!data.requests.length;
    help.empty.textContent='Nobody is waiting.';help.empty.hidden=data.requests.length>0;
    chats.empty.textContent='No chats you can join. Private chats appear here only while someone asks for help.';
    chats.empty.hidden=data.chats.length>0||data.next!=null;
    more.hidden=data.next==null;
    const waiting=data.requests.length;
    setState(waiting?waiting+(waiting===1?' person is':' people are')+' waiting for help':'Nobody is waiting');
  }
  /** Reads the newest page again. Older chats already shown stay; those the page covers follow it. */
  async function refresh() {
    const fresh=await request(path),oldest=fresh.chats.at(-1)?.started_at;
    extended&&=fresh.next!=null;
    if(extended){
      const ids=new Set(fresh.chats.map(chat=>chat.session_id));
      fresh.chats.push(...data.chats.filter(chat=>!ids.has(chat.session_id)&&(oldest===undefined||chat.started_at<=oldest)));
      fresh.next=data.next;
    }
    if(JSON.stringify(fresh)===JSON.stringify(data)){for(const tick of ticks)tick();return;}
    data=fresh;draw();
  }
  more.onclick=event=>void act(event,async()=>{
    const next=await request(path+'?before='+encodeURIComponent(data.next)),ids=new Set(data.chats.map(chat=>chat.session_id));
    data.chats.push(...next.chats.filter(chat=>!ids.has(chat.session_id)));data.next=next.next;extended=true;draw();
  });

  const read=async()=>{
    if(busy)return;
    busy=true;
    try{await refresh();status.textContent='';}
    catch(error){status.textContent='Help requests and chats unavailable: '+error.message;if(!data)setState('Unavailable');}
    finally{busy=false;}
  };
  const timer=setInterval(()=>{
    if(!body.isConnected)clearInterval(timer);
    else if(!document.hidden&&visible())void read();
  },REFRESH_MS);
  status.textContent='Loading…';
  return read();
}
