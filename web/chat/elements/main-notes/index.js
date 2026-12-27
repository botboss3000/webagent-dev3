// Durable private notes live outside transcript rendering and session compaction.
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import {createExpandList} from '../../../components/expand-list/expand-list.js';
import { wearLook } from '../../../components/appearance/panel-look.js';
const states=['open','waiting','blocked','scheduled','in_progress','done','cancelled'];
/** Build text-only DOM content so note text cannot become executable markup. */
const node=(tag,text,cls='')=>{const n=document.createElement(tag);n.className=cls;if(text!==undefined)n.textContent=text;return n;};
/** Own the private Notes chip, body-mounted card, authenticated refresh stream and teardown boundary.
 * `host` and `onChange`: as in controls/artifacts-chip.js, for the new chat's details popover. */
export function createMainNotes({request,agentId=null,EventSourceClass=EventSource,enabled=()=>true,host=null,onChange=()=>{}}) {
  const styleId='chat-element-style-main-notes';if(!document.getElementById(styleId)){const link=node('link');link.id=styleId;link.rel='stylesheet';link.href=new URL('./style.css',import.meta.url).href;document.head.append(link);}
  // The chip joins the session-tabs row beside Spawns and Broker; its panel is a body-mounted
  // card that reuses the shared chip-menu/broker-card skins instead of a header disclosure row.
  const element=node('button',undefined,'sub-chip chip-notes');element.type='button';element.id='chat-main-notes-chip';element.hidden=true;
  element.setAttribute('aria-haspopup','dialog');element.setAttribute('aria-expanded','false');element.setAttribute('aria-controls','main-notes-card');
  const glyph=node('span',undefined,'chip-status');glyph.innerHTML='<i data-lucide="book-open"></i>';
  const label=node('span','Main Notes','main-notes-chip-label'),meta=node('span','','main-notes-chip-meta'),badge=node('span','','main-notes-chip-badge');badge.hidden=true;
  element.append(glyph,label,meta,badge);
  const card=node('div',undefined,'sub-chip-menu broker-card main-notes-card wa-scroll-gutter');card.id='main-notes-card';card.tabIndex=-1;card.setAttribute('role','dialog');card.setAttribute('aria-label','Main Notes');
  const body=node('div',undefined,'main-notes-body');const notice=node('p','','main-notes-notice');notice.setAttribute('role','status');card.append(notice,body);
  let state=null,disposed=false,epoch=0,loading=false,again=false,editing=false,writing=false,shown=false,opened=false,source=null,sourceId=null,paused=false;
  const endpoint=()=>'/models/agents/'+encodeURIComponent(agentId)+'/main-notes';
  const receipts=new Map(),abort=new AbortController();
  /** The session-tabs row shared with Spawns and Broker; the chip lives in its scroller. */
  const tabs=()=>document.getElementById('chat-sub-header');
  /** Closes on any press outside the card and its chip. */
  function outside(event){if(card.contains(event.target)||element.contains(event.target))return;close();}
  /** Dismisses the card without discarding unsaved panel content. */
  function close(){if(!opened)return;opened=false;document.removeEventListener('pointerdown',outside,true);const inside=card.contains(document.activeElement);card.remove();element.setAttribute('aria-expanded','false');if(inside)element.focus({preventScroll:true});}
  /** Opens the card under the chip; phone widths get the full-width chip-menu panel. */
  function open(){if(host){if(element.hidden)return;opened=true;host.replaceChildren(card);window.lucide?.createIcons();return;}if(opened||element.hidden)return;opened=true;wearLook(card,element,'popup');document.body.append(card);element.setAttribute('aria-expanded','true');
    const box=element.getBoundingClientRect();card.style.top=(box.bottom+4)+'px';
    if(!matchMedia('(max-width: 600px)').matches)card.style.left=Math.max(4,Math.min(box.left,innerWidth-card.offsetWidth-8))+'px';
    document.addEventListener('pointerdown',outside,true);card.focus({preventScroll:true});window.lucide?.createIcons();}
  /** Applies agent, access and configured visibility; keeps the tab row visible with the chip. */
  function sync(){const show=shown&&!!agentId&&enabled()!==false;element.hidden=!show;onChange();tabs()?.toggleAttribute('data-notes',show);
    if(!show)return close();
    const scroll=tabs()?.querySelector('#chat-sub-scroll-wrap');if(scroll&&element.parentNode!==scroll)scroll.append(element);window.lucide?.createIcons();}
  /** Bind a non-submitting action using the shared chat control style. */
  function button(text,fn){const b=node('button',text,'btn btn-sm');b.type='button';b.addEventListener('click',fn);return b;}
  /** Release the private event stream and its bound session ID. */
  function closeStream(){source?.close();source=null;sourceId=null;}
  /** Subscribe once to Main Chat revisions (not while the chat is idle-paused); identity epochs reject stale callbacks. */
  function watch(){const id=state?.session_id;if(paused||!id||!state.settings.enabled){closeStream();return;}if(sourceId===id)return;closeStream();sourceId=id;const generation=epoch;source=new EventSourceClass('/api/v3/sessions/'+encodeURIComponent(id)+'/events');source.addEventListener('open',()=>{if(!disposed&&generation===epoch)void refresh();});source.addEventListener('session_updated',event=>{if(disposed||generation!==epoch)return;try{const data=JSON.parse(event.data);if(data.main_notes_revision!==undefined&&data.main_notes_revision!==state?.revision)void refresh();}catch{void refresh();}});source.addEventListener('error',()=>{if(!disposed&&generation===epoch){notice.textContent='Checking access after a live update interruption…';void refresh();}});}
  /** Coalesce reads, preserve dirty edits and clear private content on access failure. */
  async function refresh(){if(disposed||!agentId)return;if(loading){again=true;return;}loading=true;const generation=epoch;try{const data=await request(endpoint());if(disposed||generation!==epoch)return;if(data.agent_id!==agentId)throw Error('Notes agent mismatch');const changed=state&&state.revision!==data.revision;state=data;shown=true;const topics=Object.values(data.topics).length,pending=Object.values(data.proposals).filter(p=>p.status==='pending').length;
      label.textContent=data.settings.notes_name;meta.textContent=topics?topics+' topic'+(topics===1?'':'s'):'';badge.hidden=!pending;badge.textContent=pending?String(pending):'';
      const description=data.settings.notes_name+(topics?' · '+topics+' topic'+(topics===1?'':'s'):'')+(pending?' · '+pending+' awaiting approval':'');element.title=description;element.setAttribute('aria-label',description);sync();watch();if(!editing&&!writing){if(painted!==JSON.stringify(data))paint();}else if(changed&&editing)notice.textContent='Notes changed. Your edit keeps its original revision; reload if saving reports a conflict.';}catch(error){if(!disposed&&generation===epoch){closeStream();state=null;editing=false;shown=true;label.textContent='Main Notes';meta.textContent='';badge.hidden=true;element.title='Main Notes unavailable';element.setAttribute('aria-label','Main Notes unavailable');painted='';body.replaceChildren();notice.textContent='Main Notes unavailable: '+error.message;body.append(button('Retry loading',()=>void refresh()));sync();}}finally{if(generation===epoch){loading=false;if(again){again=false;void refresh();}}}}
  /** Retry the exact original body; saving notes never invokes an action or scheduler. */
  async function commit(path,payload){if(writing||disposed||!agentId||!state?.can_manage)return false;const generation=epoch,signature=JSON.stringify([path,payload]);let bodyValue=receipts.get(signature);if(!bodyValue){bodyValue={...payload,request_id:crypto.randomUUID()};receipts.set(signature,bodyValue);}writing=true;body.querySelectorAll('button').forEach(b=>b.disabled=true);notice.textContent='Saving notes…';try{await request(path,'POST',bodyValue);if(disposed||generation!==epoch)return false;receipts.delete(signature);editing=false;notice.textContent='Notes saved. Action execution still follows its own permissions.';await refresh();return true;}catch(error){if(!disposed&&generation===epoch)notice.textContent='Save not confirmed: '+error.message+'. Retry the same change, or reload to reconcile.';return false;}finally{if(generation===epoch)writing=false;if(!disposed&&generation===epoch){body.querySelectorAll('button').forEach(b=>b.disabled=false);if(!editing&&state)paint();}}}
  /** Display an optional labelled value as text rather than HTML. */
  function text(label,value,host){if(value===undefined||value===null||value==='')return;const p=node('p');p.append(node('strong',label+': '),document.createTextNode(String(value)));host.append(p);}
  /** Display saved intent, requested timing, progress and safe source references. */
  function entryView(entry,host){text('Action',entry.text,host);text('State',entry.state,host);text('Subtopic',entry.subtopic,host);text('Condition',entry.condition,host);if(entry.timing){const t=entry.timing;const label=t.kind==='once'?new Date(t.at_ms).toLocaleString():t.kind==='cron'?t.expression+' ('+t.timezone+')':t.kind==='delay'?'Requested delay: '+t.delay_ms+' ms':JSON.stringify(t);text('Requested timing',label,host);}text('Progress',entry.progress,host);text('Outcome',entry.outcome,host);if(entry.sources?.length){const refs=node('ul');for(const ref of entry.sources){const li=node('li');let url=null;if(/^https?:\/\//i.test(ref))url=ref;else if(/^session:[a-zA-Z0-9_-]+$/.test(ref))url='/app?session_id='+encodeURIComponent(ref.slice(8));if(url){const a=node('a',ref);a.href=url;a.rel='noopener noreferrer';li.append(a);}else li.textContent=ref;refs.append(li);}host.append(node('strong','Sources'),refs);}}
  /** An entry's state as an expand-list status: its icon and pill; the exact state shows in its details. */
  const ENTRY_STATUS={in_progress:'in-progress',blocked:'need-help',done:'completed',cancelled:'cancelled'};
  let list=null;
  // The notes the body shows ('' while it shows anything else): a refresh that brings the same ones leaves the
  // buttons in place, so it cannot swallow a press that is under way (#556).
  let painted='';
  /** Rebuild proposals and topics as expand-list rows; the list keeps which rows are open. */
  function paint(){if(!state||disposed)return;painted=JSON.stringify(state);list??=createExpandList({label:'Main Notes',defaultOpen:()=>false});body.replaceChildren();const toolbar=node('div',undefined,'main-notes-toolbar');toolbar.append(button('Refresh',()=>{editing=false;receipts.clear();void refresh();}));if(state.session_id){const link=node('a','Open '+state.settings.chat_name,'btn btn-sm');link.href='/app?session_id='+encodeURIComponent(state.session_id);toolbar.append(link);}if(state.can_manage)toolbar.append(button('Add topic',()=>edit(null,null)));body.append(toolbar);if(!state.settings.enabled)body.append(node('p','Coordination is disabled. Your notes are retained. Enable Main Chat on Identity.'));else if(state.review_status==='automation_unavailable')body.append(node('p','Automation is unavailable; notes are saved, but reviews are not running.'));else if(state.review_status==='paused')body.append(node('p','Review subscription is paused. Review its Automation approval and controls.'));
    const rows=[],revision=state.revision;
    for(const proposal of Object.values(state.proposals).filter(p=>p.status==='pending')){const c=proposal.contribution;rows.push({id:'proposal:'+proposal.id,title:c.title,status:'need-help',icon:'FilePen',pill:'Proposed',description:c.entry.text,content:host=>{text('Topic scope',c.scope,host);text('Groups',(c.groups||[]).join(', '),host);text('Source session',proposal.origin_session_id,host);const current=state.topics[c.topic_id]?.entries?.[c.entry.id];if(current){const before=node('details');before.append(node('summary','Current entry'));entryView(current,before);host.append(before);}entryView(c.entry,host);host.append(node('p','Approval saves this exact note and topic scope. It does not authorize actions.'));for(const [label,approve]of (state.can_manage?[['Approve note',true],['Reject note',false]]:[]))host.append(button(label,()=>void commit(endpoint()+'/proposals/'+encodeURIComponent(proposal.id),{expected_revision:revision,approve})));}});}
    for(const topic of Object.values(state.topics)){const entries=Object.values(topic.entries);rows.push({id:'topic:'+topic.id,title:topic.title,status:'pending',icon:'BookOpen',pill:false,badges:[entries.length+' entr'+(entries.length===1?'y':'ies')],content:host=>{text('Scope',topic.scope,host);text('Approved scope',topic.approved_scope,host);text('Groups',(topic.groups||[]).join(', '),host);if(state.can_manage)host.append(button('Add entry',()=>edit(topic,null)),button('Delete topic',async()=>{if(await confirmDialog({title:'Delete the topic “'+topic.title+'” and all its entries?',text:'This cannot be undone.',approveLabel:'Delete',danger:true,from:card}))void commit(endpoint()+'/topics/'+encodeURIComponent(topic.id)+'/delete',{expected_revision:state.revision});}));},
      subtasks:entries.map(entry=>({id:entry.id,title:entry.text,status:ENTRY_STATUS[entry.state]||'pending',content:host=>{const card=node('div',undefined,'main-notes-entry');card.dataset.entryId=entry.id;entryView({...entry,text:undefined},card);if(state.can_manage)card.append(button('Edit entry',()=>edit(topic,entry)));host.append(card);}}))});}
    list.update(rows);if(rows.length)body.append(list.element);
    if(!Object.keys(state.topics).length)body.append(node('p','No topics yet. Keep temporary plans local; add goals, decisions, blockers and actions that matter across chats.'));
  }
  /** Capture edit-time revisions and preserve untouched intent/timing fields exactly. */
  function edit(topic,entry){if(!state||writing)return;editing=true;const revision=state.revision;const topicId=topic?.id||crypto.randomUUID(),entryId=entry?.id||crypto.randomUUID();painted='';body.replaceChildren();const form=node('form',undefined,'main-notes-editor');body.append(form);form.append(node('h4',entry?'Edit entry':topic?'Add entry':'Add topic'));const fields={};
    /** Register a labelled editor control and retain its original value for updates. */
    function field(key,label,value='',kind='text',choices=null){const wrap=node('label',label);const input=node(choices?'select':kind==='textarea'?'textarea':'input');if(choices){for(const value of choices){const o=node('option',value.label??value);o.value=value.value??value;input.append(o);}}else if(kind!=='textarea')input.type=kind;input.className='ac-input';input.setAttribute('aria-label',label);input.value=value??'';input.name=key;wrap.append(input);form.append(wrap);fields[key]=input;return input;}
    field('title','Topic',topic?.title).required=true;field('scope','Topic scope',topic?.scope,'textarea').required=true;field('groups','Related topic groups (comma separated)',topic?.groups?.join(', '));field('text','Action or decision',entry?.text,'textarea').required=true;field('state','State',entry?.state||'open','text',states);field('subtopic','Subtopic (optional)',entry?.subtopic);field('condition','Requested condition (optional)',entry?.condition,'textarea');field('timing','Requested timing (optional)',entry?.timing?.kind||'','text',[{value:'',label:'No requested time'},{value:'once',label:'One requested date and time'},{value:'cron',label:'Requested recurring schedule'},...(entry?.timing?.kind==='delay'?[{value:'delay',label:'Retain existing relative timing'}]:[])]);
    const originalAt=entry?.timing?.kind==='once'?Number(entry.timing.at_ms):NaN;const date=new Date(originalAt);const local=Number.isFinite(date.getTime())?new Date(originalAt-date.getTimezoneOffset()*60000).toISOString().slice(0,23):'';field('at','Requested date and time',local,'datetime-local').step='0.001';const initialAt=fields.at.value;field('expression','Requested cron expression',entry?.timing?.expression);field('timezone','Schedule timezone',entry?.timing?.timezone||'');field('sources','Source references (one per line)',entry?.sources?.join('\n'),'textarea');field('progress','Progress',entry?.progress,'textarea');field('outcome','Outcome',entry?.outcome,'textarea');
    // Compare against the captured inputs so unchanged fields remain byte-preserving.
    const initialInputs=Object.fromEntries(Object.entries(fields).map(([key,input])=>[key,input.value]));const unchanged=key=>fields[key].value===initialInputs[key];
    /** Show timing-specific inputs without synthesizing a requested time or timezone. */
    function timingFields(){for(const key of ['at','expression','timezone'])fields[key].parentElement.hidden=key==='at'?fields.timing.value!=='once':fields.timing.value!=='cron';}fields.timing.addEventListener('change',timingFields);timingFields();
    form.append(node('p','Only enter timing or conditions the user requested. Saving this note does not schedule or execute it.'));const save=node('button','Save note','btn btn-sm');save.type='submit';form.append(save,button('Cancel / reload',()=>{editing=false;receipts.clear();void refresh();}));
    form.addEventListener('submit',async event=>{event.preventDefault();if(writing)return;let timing=null;const kind=fields.timing.value;if(kind==='once'){const at=Date.parse(fields.at.value);if(!Number.isFinite(at)){notice.textContent='Enter the requested date and time.';return;}timing=entry?.timing?.kind===kind&&fields.at.value===initialAt?entry.timing:{kind,at_ms:at};}else if(kind==='cron'){if(!fields.expression.value.trim()||!fields.timezone.value.trim()){notice.textContent='Enter the requested cron expression and timezone.';return;}timing=entry?.timing?.kind===kind&&fields.expression.value.trim()===entry.timing.expression&&fields.timezone.value.trim()===entry.timing.timezone?entry.timing:{kind,expression:fields.expression.value.trim(),timezone:fields.timezone.value.trim()};}else if(kind==='delay')timing=entry.timing;
      // Preserve untouched nullable content; trim only fields the user actually edited.
      const optional=key=>unchanged(key)?entry?.[key]??null:fields[key].value.trim()||null;const contribution={topic_id:topicId,title:fields.title.value.trim(),scope:topic&&unchanged('scope')?topic.scope:fields.scope.value.trim(),groups:topic&&unchanged('groups')?topic.groups||[]:fields.groups.value.split(',').map(v=>v.trim()).filter(Boolean),entry:{id:entryId,text:entry&&unchanged('text')?entry.text:fields.text.value.trim(),state:fields.state.value,subtopic:optional('subtopic'),condition:optional('condition'),timing,sources:entry&&unchanged('sources')?entry.sources||[]:fields.sources.value.split('\n').map(v=>v.trim()).filter(Boolean),progress:optional('progress'),outcome:optional('outcome')}};await commit(endpoint(),{expected_revision:revision,contribution});
    });
  }
  document.addEventListener('v3:main-chat-changed',()=>void refresh(),{signal:abort.signal});
  // A live chat configuration change re-evaluates configured visibility and the tab row.
  document.addEventListener('v3:chat-config-applied',()=>sync(),{signal:abort.signal});
  element.addEventListener('click',()=>{opened?close():open();});
  // Escape dismisses the card; focus returns to the chip through close().
  document.addEventListener('keydown',event=>{if(event.key==='Escape'&&opened){event.preventDefault();close();}},{signal:abort.signal});
  function setAgent(id){epoch++;loading=false;again=false;agentId=id||null;closeStream();state=null;editing=false;writing=false;receipts.clear();shown=false;label.textContent='Main Notes';meta.textContent='';badge.hidden=true;element.title='Main Notes';element.setAttribute('aria-label','Main Notes');notice.textContent='';painted='';body.replaceChildren();close();sync();if(agentId)void refresh();}
  window.addEventListener('v3-identity-changed',()=>setAgent(null),{signal:abort.signal});
  void refresh();
  // destroy aborts listeners, invalidates asynchronous callbacks and removes private content.
  // The chat's idle pause (chat/core/idle-pause.js) closes this stream with its own; resume catches up.
  function pause(){paused=true;closeStream();}
  function resume(){if(!paused)return;paused=false;void refresh();}
  return {element,refresh,setAgent,pause,resume,
    /** Draws the notes card into `host`; the heading's count is the topic count. */
    panel:open,summary:()=>meta.textContent,shown:()=>!element.hidden,
    destroy(){disposed=true;epoch++;abort.abort();closeStream();receipts.clear();close();painted='';body.replaceChildren();element.remove();card.remove();tabs()?.removeAttribute('data-notes');}};
}
