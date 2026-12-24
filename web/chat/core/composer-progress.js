// Locates the composer activity summary and current-run tool details. Placement: wherever chat-footer.json places the progress control; web/chat/session/progress.js moves `host` into it.
'use strict';
// V2 centered progress control adapted to V3 snapshots. Never publishes chat.
import {activityRows,watchActivity} from './activity.js';
import {createTranscriptRow,patchTranscriptRow} from '../elements/mini-transcript/rows.js';
import {isLive,PHASE} from '../controls/session-dropdown/row.js';
// A queued run waits its turn (the agent's people or runs at once are in use); the reader is told it will start.
const WAITING='Waiting for the agent - your reply will start soon';
// Past this place the note says "more than" (the server sends one more than it), so the number never measures an owner's traffic.
const LINE_SHOWN=20;
/** English ordinal of a place: 1st, 2nd, 3rd, 4th, 11th-13th, 21st, 22nd... */
export function ordinal(n){const tens=n%100,last=n%10;return n+(tens>=11&&tens<=13?'th':last===1?'st':last===2?'nd':last===3?'rd':'th');}
/** The queued note for a place in the agent's people-at-once line (null: today's sentence). */
export function queuedText(place){
  if(!Number.isInteger(place)||place<1)return WAITING;
  if(place>LINE_SHOWN)return 'More than '+LINE_SHOWN+' people are ahead of you - your reply will start soon';
  return place===1?'You are next in line - your reply will start soon':'You are '+ordinal(place)+' in line - your reply will start soon';
}
// Mount the profile-positioned progress control; its activity details are read-only.
export function mountComposerProgress({host,isAdmin}) {
  const wrap=document.createElement('div');wrap.className='chat-activity-wrapper';wrap.dataset.presentation='progress-note';
  const panel=document.createElement('div');panel.id='chat-activity-panel';panel.className='chat-activity-panel';panel.hidden=true;panel.setAttribute('role','region');panel.setAttribute('aria-label','Tool calls this run');
  const bar=document.createElement('button');bar.type='button';bar.id='chat-activity-bar';bar.className='chat-activity-bar';bar.setAttribute('aria-controls',panel.id);bar.setAttribute('aria-expanded','false');
  const text=document.createElement('span');text.className='chat-activity-text';text.setAttribute('aria-live','polite');text.setAttribute('aria-atomic','true');
  const chevron=document.createElement('span');chevron.className='chat-activity-chevron';chevron.textContent='›';chevron.setAttribute('aria-hidden','true');bar.append(text,chevron);wrap.append(panel,bar);host.prepend(wrap);
  const css=document.createElement('link');css.rel='stylesheet';css.href=new URL('./composer-progress.css',import.meta.url).href;document.head.append(css);
  let session='',run=null,label='',started=0,stop=null,events=[],disposed=false,optimistic='',generation=0,held=null,watched=null,retry=null,linePlace=null;
  // Close the details panel and remove expanded styling.
  function close(){panel.hidden=true;bar.setAttribute('aria-expanded','false');host.classList.remove('expanded');}
  // Toggle only when there are tool rows to display.
  bar.onclick=()=>{if(!panel.childElementCount)return;panel.hidden=!panel.hidden;bar.setAttribute('aria-expanded',String(!panel.hidden));host.classList.toggle('expanded',!panel.hidden);};
  // Re-read placement when profile/footer mode changes and update elapsed progress presentation.
  function render(){
    if(disposed)return;
    // Each value is written only when it changed, so the per-second tick leaves an unchanged control untouched.
    if(wrap.hidden!==!label)wrap.hidden=!label;
    host.classList.toggle('visible',!!label);bar.classList.toggle('ambient',!!label&&!run);
    const seconds=started?Math.floor((performance.now()-started)/1000):0;
    // A queued retry counts down to its next attempt ("Retrying connection in 1:42") instead
    // of only saying that it waits; the target comes from the run's server clock, so a slow
    // page tick or a reload never skips the count.
    let shown=label;
    if(label&&retry){
      const left=Math.max(0,retry.at-Math.floor(Date.now()/1000));
      shown=left>0?label+' in '+(Math.floor(left/60)+':'+String(left%60).padStart(2,'0')):'Retrying…';
    } else if(label&&!held&&seconds>=1) shown=label+' · '+seconds+'s';
    if(text.textContent!==shown)text.textContent=shown;
    // A held stop notice may carry extra lines (broker tasks still building).
    text.classList.toggle('multiline',!!held&&label.includes('\n'));
    // The waiting note wraps on a phone rather than losing its end to the ellipsis.
    text.classList.toggle('wrap',label===WAITING||label.startsWith('You are ')||label.startsWith('More than '));
    host.classList.toggle('thinking',!!run);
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
    // A queued run with a scheduled attempt counts down to it: `provider_retry_at` is the
    // server's next-attempt time, and the phrase follows what the run is waiting for. A
    // viewer without the run's error (another user's run) has no phrase and keeps the plain
    // queued note; they never saw the failure either.
    const at=typeof run?.provider_retry_at==='number'?run.provider_retry_at:0;
    const phrase=last?.offline?'Waiting for a paired client'
      :last?.retry?(last.autoResume?'Resuming run':/database/.test(run?.error||'')?'App database busy; retrying':'Retrying connection')
      :run?.error?(/database/.test(run.error)?'App database busy; retrying':'Retrying'):null;
    retry=run?.status==='queued'&&phrase&&at>Math.floor(Date.now()/1000)-5
      ?{at,phrase}
      :null;
    // Everyone else has no run log: a queued run carrying an error is waiting to retry its model call.
    const retrying=run?.status!=='queued'?'':retry?retry.phrase:last?.retry?(last.autoResume?'Recovering…':/database/.test(run.error||'')?'The app\'s database is busy; retrying…':'Retrying connection…'):/database/.test(run.error||'')?'The app\'s database is busy; retrying…':run.error?'The model is unreachable; retrying…':'';
    const compacting=compaction?compaction.events.length===1:run?.phase==='compacting';
    setLabel(held?.label||optimistic||(run?(retrying||run.status!=='running'?retrying||(run.status==='queued'?queuedText(linePlace):PHASE[run.status]):compacting?'Compacting…':pending?'Calling '+pending.events[0].payload.tool+'…':'Working…'):''));
  }
  // Invalidate stale callbacks, stop the prior watch, and clear session-specific progress state.
  function reset(id=''){++generation;stop?.();stop=null;watched=null;session=id;run=null;events=[];optimistic='';held=null;retry=null;linePlace=null;panel.replaceChildren();close();setLabel('');}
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
  return {open,update,
    // The reader's place in the agent's people-at-once line while their run waits there (null: none).
    line(place){const next=Number.isInteger(place)&&place>0?place:null;if(next!==linePlace){linePlace=next;details();}},
    // Surface an optimistic action label until the next run update or reset.
    note(value){optimistic=value;setLabel(value);},reset,
    // Freeze progress on a stopped note until a run other than `runId` starts.
    hold(value,runId){held={label:value,run:runId};run=null;optimistic='';close();details();},
    // Stop mount-owned timers/watchers and remove its DOM and stylesheet.
    destroy(){reset();disposed=true;clearInterval(timer);bar.onclick=null;wrap.remove();css.remove();}};
}
