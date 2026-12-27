import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
/* The owner's Guest archive page (docs/guest-accounts.md, "Guest archive"): this agent's expired guest
   chats, grouped by guest, to open, download or delete. Guest text is untrusted, so every message is
   shown with textContent, never as HTML or rendered Markdown. The server reads only the caller's own
   archives. Desktop: a table per guest; phone: the rows stack as cards (guest-archive.css). */
const node=(tag,text='',cls='')=>{const el=document.createElement(tag);el.textContent=text;el.className=cls;return el;};
const day=seconds=>new Date(seconds*1000).toLocaleDateString(undefined,{year:'numeric',month:'short',day:'numeric'});
const when=seconds=>new Date(seconds*1000).toLocaleString(undefined,{year:'numeric',month:'short',day:'numeric',hour:'2-digit',minute:'2-digit'});
const size=bytes=>bytes>=1048576?(bytes/1048576).toFixed(1)+' MB':(bytes>0?Math.max(1,Math.round(bytes/1024)):0)+' KB';
const button=(label,cls='btn')=>{const el=node('button',label,cls);el.type='button';el.addEventListener('pointerdown',()=>requestTouchVibration());return el;};
/** A delete button that asks once more: the first press arms it for four seconds. */
function confirmButton(label,run){const el=button(label,'btn btn-danger ga-delete');let armed=0;
  el.onclick=async()=>{if(!armed){armed=setTimeout(()=>{armed=0;el.textContent=label;},4000);el.textContent='Press again to delete';return;}
    clearTimeout(armed);armed=0;el.disabled=true;try{await run();}finally{el.disabled=false;el.textContent=label;}};return el;}

export async function renderGuestArchive(host,request,{agentId}) {
  const generation=(host._archiveGeneration||0)+1;host._archiveGeneration=generation;
  host.replaceChildren(node('h2','Guest archive'));
  const status=node('p','Loading…','ac-hint');status.setAttribute('role','status');host.append(status);
  let data;
  try{data=await request('/guest-archives?agent_id='+encodeURIComponent(agentId));}
  catch(error){status.textContent=error.message;return;}
  if(host._archiveGeneration!==generation)return;
  status.textContent='';
  const reload=()=>renderGuestArchive(host,request,{agentId});
  const remove=async ids=>{try{await request('/guest-archives/delete','POST',{ids});await reload();}catch(error){status.textContent=error.message;}};
  host.append(node('p',data.keep_days>0
    ?'When a guest\'s chats expire, a copy is kept here for '+data.keep_days+' days, then deleted for good. Only you can open them.'
    :'Guest archiving is switched off: expired guest chats are deleted.','ac-hint'));
  host.append(node('p','Archives use '+size(data.used_bytes)+(data.space_bytes!=null?' of your '+size(data.space_bytes)+' archive space.':'.'),'ac-hint ga-usage'));
  if(data.skipped)host.append(node('p','Archive space full: '+data.skipped.chats+' expired guest chat'+(data.skipped.chats===1?' was':'s were')+' deleted without a copy since '+day(data.skipped.since)+'.','ga-warning'));
  if(!data.archives.length){host.append(node('div','No archived guest chats yet.','members-empty'));return;}
  const groups=new Map();
  for(const item of data.archives){if(!groups.has(item.guest))groups.set(item.guest,[]);groups.get(item.guest).push(item);}
  for(const [guest,items] of groups){
    const section=node('section','','members-section ga-group'),header=node('div','','members-section-header');
    const ends=Math.min(...items.map(item=>item.delete_after));
    header.append(node('span',guest,'members-section-title'),node('span',items.length+' chat'+(items.length===1?'':'s')+' · deleted for good on '+day(ends),'members-section-count'),
      confirmButton('Delete all',()=>remove(items.map(item=>item.id))));
    const wrap=node('div','','members-table-wrap'),table=node('table','','members-table ga-table'),head=node('tr'),body=node('tbody');
    for(const label of ['Chat','Messages','Size','Last message',''])head.append(node('th',label));
    table.append(node('thead'),body);table.tHead.append(head);wrap.append(table);
    for(const item of items){
      const row=node('tr'),actions=node('td','','ga-actions'),open=button('Open'),download=node('a','Download','btn');
      download.href='/api/v3/guest-archives/'+encodeURIComponent(item.id)+'/download';download.setAttribute('download','');
      open.onclick=()=>openArchive(host,request,item,reload);
      actions.append(open,download,confirmButton('Delete',()=>remove([item.id])));
      const cell=(label,text)=>{const td=node('td',text);td.dataset.label=label;return td;};
      row.append(cell('Chat',item.title||'Untitled chat'),cell('Messages',String(item.messages)),cell('Size',size(item.bytes)),
        cell('Last message',item.last_at?when(item.last_at):'—'),actions);
      body.append(row);
    }
    section.append(header,wrap);host.append(section);
  }
}

/** One archived chat, read-only and as plain text, a page of messages at a time. */
async function openArchive(host,request,item,back) {
  const view=node('div','','ga-open'),top=node('div','','ga-open-top'),list=node('div','','ga-messages'),more=button('Show more');
  const close=button('Back');close.onclick=back;
  top.append(close,node('h2',item.title||'Untitled chat'));
  const facts=node('p',item.guest+' · archived '+day(item.archived_at)+' · deleted for good on '+day(item.delete_after),'ac-hint');
  const status=node('p','Loading…','ac-hint');status.setAttribute('role','status');
  view.append(top,facts,status,list,more);more.hidden=true;host.replaceChildren(view);
  let offset=0;
  const load=async()=>{
    more.disabled=true;
    try{
      const page=await request('/guest-archives/'+encodeURIComponent(item.id)+'?offset='+offset);
      status.textContent=page.omitted>0?page.omitted+' older messages did not fit in the archive and were not kept.':'';
      for(const message of page.messages){
        const row=node('div','','ga-message ga-'+(message.role==='user'?'guest':message.role==='assistant'?'agent':'notice'));
        row.append(node('div',(message.role==='user'?'Guest':message.role==='assistant'?'Agent':'Notice')+' · '+when(message.at),'ga-who'),node('p',message.text,'ga-text'));
        for(const file of message.attachments||[])row.append(node('p','Attachment not kept: '+file.name+(file.type?' ('+file.type+', '+size(file.size)+')':''),'ga-file'));
        list.append(row);
      }
      offset+=page.messages.length;more.hidden=offset>=page.total;
    }catch(error){status.textContent=error.message;}
    finally{more.disabled=false;}
  };
  more.onclick=load;await load();
}
