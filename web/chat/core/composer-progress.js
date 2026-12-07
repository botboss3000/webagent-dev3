// Locates the composer activity summary and current-run tool details. Placement: the profile's active_footer/idle_footer above_pill rows, which web/chat/session/progress.js sets in code.
'use strict';
// V2 centered progress control adapted to V3 snapshots. Never publishes chat.
import {activityRows,watchActivity} from './activity.js';
import {createTranscriptRow,patchTranscriptRow} from '../elements/mini-transcript/rows.js';
import {isLive} from '../controls/session-dropdown/row.js';
// Mount the profile-positioned progress control; its activity details are read-only.
export function mountComposerProgress({root,getProfile,isAdmin}) {
  const host=root.querySelector('#chat-above-pill');
  const wrap=document.createElement('div');wrap.className='chat-activity-wrapper';
  const panel=document.createElement('div');panel.id='chat-activity-panel';panel.className='chat-activity-panel';panel.hidden=true;panel.setAttribute('role','region');panel.setAttribute('aria-label','Tool calls this run');
  const bar=document.createElement('button');bar.type='button';bar.id='chat-activity-bar';bar.className='chat-activity-bar';bar.setAttribute('aria-controls',panel.id);bar.setAttribute('aria-expanded','false');
  const text=document.createElement('span');text.className='chat-activity-text';text.setAttribute('aria-live','polite');text.setAttribute('aria-atomic','true');
  const chevron=document.createElement('span');chevron.className='chat-activity-chevron';chevron.textContent='›';chevron.setAttribute('aria-hidden','true');bar.append(text,chevron);wrap.append(panel,bar);host.prepend(wrap);
  const css=document.createElement('link');css.rel='stylesheet';css.href=new URL('./composer-progress.css',import.meta.url).href;document.head.append(css);
  let session='',run=null,label='',started=0,stop=null,events=[],disposed=false,optimistic='',generation=0,held=null,watched=null;
  // Close the details panel and remove expanded styling.
  function close(){panel.hidden=true;bar.setAttribute('aria-expanded','false');host.classList.remove('expanded');}
  // Toggle only when there are tool rows to display.
  bar.onclick=()=>{if(!panel.childElementCount)return;panel.hidden=!panel.hidden;bar.setAttribute('aria-expanded',String(!panel.hidden));host.classList.toggle('expanded',!panel.hidden);};
  // Re-read placement when profile/footer mode changes and update elapsed progress presentation.
  function render(){
    if(disposed)return;
    const profile=getProfile()||{},footer=profile[root.querySelector('#chat-input-area').classList.contains('footer-mode-active')?'active_footer':'idle_footer'];
    const cfg=footer?.above_pill;
    // Resolve the first profile row/zone that assigns the activity control.
    const placement=(cfg?.rows||[]).flatMap((row,index)=>['left','center','right'].filter(zone=>row[zone]?.includes('activity')).map(zone=>({index,zone})))[0];
    const control=cfg?.controls?.activity||{};
    const placed=cfg?.enabled!==false && !!placement && control.enabled!==false;
    // Each value is written only when it changed, so the per-second tick leaves an unchanged control untouched.
    const data={headerControl:'activity',controlsRow:String(placement?.index??0),zone:placement?.zone||'center',presentation:control.presentation||'progress-note'};
    for(const [key,value] of Object.entries(data))if(wrap.dataset[key]!==value)wrap.dataset[key]=value;
    const align=({left:'flex-start',center:'center',right:'flex-end'})[data.zone];
    if(wrap.style.alignItems!==align)wrap.style.alignItems=align;
    const hidden=!label||!placed;if(wrap.hidden!==hidden)wrap.hidden=hidden;
    host.classList.toggle('visible',!!label&&placed);bar.classList.toggle('ambient',!!label&&!run);
    const seconds=started?Math.floor((performance.now()-started)/1000):0;
    // A stopped note is final state, not progress, so it shows no elapsed time.
    const shown=label+(label&&!held&&seconds>=1?' · '+seconds+'s':'');
    if(text.textContent!==shown)text.textContent=shown;
    // A held stop notice may carry extra lines (broker tasks still building).
    text.classList.toggle('multiline',!!held&&label.includes('\n'));
    root.querySelector('#chat-input-row').classList.toggle('thinking',!!run);
  }
  // Reset the elapsed-time origin only when the visible label changes.
  function setLabel(value){if(value!==label){label=value;started=value?performance.now():0;}render();}
  // Reconcile current-run tool rows and choose optimistic or run-derived progress text.
  function details(){
    // Restrict displayed tool calls to this run; the broader journal can include prior runs.
    const rows=activityRows(events.filter(e=>e.run_id===run?.id)).filter(r=>r.category==='tools');
    const existing=new Map([...panel.children].map(node=>[node.dataset.rowId,node]));
    const wanted=[];for(const row of rows){const node=existing.get(row.id)||createTranscriptRow(row);node.dataset.rowId=row.id;patchTranscriptRow(node,row);wanted.push(node);}
    for(const node of [...panel.children])if(!wanted.includes(node))node.remove();
    for(const node of wanted)panel.append(node);
    bar.classList.toggle('has-tools',rows.length>0);if(!rows.length)close();
    // A call without its result is the current tool represented by the progress label.
    const pending=rows.find(r=>!r.events.some(e=>e.kind==='tool_result'));
    // The call row and the compacting phase are saved together, so the run log (polled faster) can show it first.
    const runRows=activityRows(events.filter(e=>e.run_id===run?.id));
    const compaction=runRows.filter(r=>r.compaction).at(-1);
    // A queued run whose latest row is a scheduled retry is reconnecting, not waiting its turn.
    const last=runRows.at(-1);
    const retrying=run?.status==='queued'&&last?.retry?(last.autoResume?'Recovering…':'Retrying connection…'):'';
    const compacting=compaction?compaction.events.length===1:run?.phase==='compacting';
    const phase={queued:'Queued…',waiting_approval:'Waiting for approval…',waiting_gate:'Checking response…',waiting_external:'Waiting for build…',running:'Working…',recovery:'Recovering…',ready:'Starting…',resuming:'Resuming…'};
    setLabel(held?.label||optimistic||(run?(retrying||run.status!=='running'?retrying||phase[run.status]:compacting?'Compacting…':pending?'Calling '+pending.events[0].payload.tool+'…':'Working…'):''));
  }
  // Invalidate stale callbacks, stop the prior watch, and clear session-specific progress state.
  function reset(id=''){++generation;stop?.();stop=null;watched=null;session=id;run=null;events=[];optimistic='';held=null;panel.replaceChildren();close();setLabel('');}
  // Start a fresh session; private activity is watched only for an active run.
  function open(id){reset(id);setLabel('Assessing…');}
  // Watches only the active run's log (administrators only), so no earlier history is downloaded; stops when no run is active.
  function watchRun(rid){
    if(rid===watched)return;
    stop?.();stop=null;watched=rid;events=[];
    const id=session,epoch=generation;
    if(rid&&id&&isAdmin())stop=watchActivity({sessionId:id,
      // Read this run's activity pages with cancellation tied to this watch.
      request:(cursor,signal)=>fetch('/api/v3/sessions/'+encodeURIComponent(id)+'/runs/'+encodeURIComponent(rid)+'/logs?after='+cursor,{credentials:'same-origin',cache:'no-store',signal}),
      // Discard late pages after switching sessions; accepted pages refresh the detail rows.
      onChange:value=>{if(session!==id||epoch!==generation)return;events=value.events;details();},
      // Authorization or session loss clears private details; transient errors are retried by the watcher.
      onError:error=>{if(epoch!==generation)return;if([401,403,404].includes(error.status)){events=[];panel.replaceChildren();close();details();}}
    });
  }
  // Select this session's live run (isLive, the session list's signal) and refresh details from its latest snapshot.
  function update(runs){const next=runs.filter(r=>!r.session_id||r.session_id===session).find(r=>!r.parked&&isLive({run_status:r.status}));
    // A stopped note stays until a different run starts; the stopped run's late snapshots are ignored.
    if(held&&(!next||next.id===held.run)){run=null;optimistic='';close();details();return;}
    held=null;if(next?.id!==run?.id)close();run=next||null;optimistic='';watchRun(run?.id||null);details();}
  // Tick the elapsed seconds only while a label is showing; a hidden control needs no repaint.
  const timer=setInterval(()=>{if(label)render();},1000);
  const observer=new MutationObserver(render);observer.observe(root.querySelector('#chat-input-area'),{attributes:true,attributeFilter:['class']});
  return {open,update,
    // Surface an optimistic action label until the next run update or reset.
    note(value){optimistic=value;setLabel(value);},reset,
    // Freeze progress on a stopped note until a run other than `runId` starts.
    hold(value,runId){held={label:value,run:runId};run=null;optimistic='';close();details();},
    // Stop mount-owned timers/watchers and remove its DOM and stylesheet.
    destroy(){reset();disposed=true;clearInterval(timer);observer.disconnect();bar.onclick=null;wrap.remove();css.remove();}};
}
