// Coordinates chat elements and authorized private activity.
import {activityRows} from '../core/activity.js';
import {createMiniTranscript} from './mini-transcript/index.js';
import {createActivityGroup,paintActivityHead} from './activity-group/index.js';
import {createTypingEllipsis} from './typing-ellipsis/index.js';
import {readActivity,saveActivity,forgetActivity} from '../core/conversation-cache.js';

// UI preview captures: `/app?session_id=<id>&ui_sample=activity` replaces the session's activity with one
// fixed sample group after its first message, so screenshots never depend on live work. Static text only;
// no journal is read. A made-up chat (data-chat-preview: the chat configurator's, a Components page example) uses the
// same sample; the real chats beside it never do.
const sampleUrl=new URLSearchParams(location.search).get('ui_sample')==='activity';
const ok=output=>JSON.stringify({status:'success',output});
const failed=output=>JSON.stringify({status:'error',output});
const SAMPLE_EVENTS=[
  ['agent_step_end',{asst_id:'s1',content:'This is a thinking update: the agent says what it is about to do.'}],
  ['tool_call',{tool:'file_read',tool_call_id:'c1'}],['tool_result',{tool:'file_read',tool_call_id:'c1',output:ok('read 120 lines')}],
  ['tool_call',{tool:'file_list',tool_call_id:'c2'}],['tool_result',{tool:'file_list',tool_call_id:'c2',output:ok('12 files')}],
  ['tool_call',{tool:'file_write',tool_call_id:'c3'}],['tool_result',{tool:'file_write',tool_call_id:'c3',output:failed('Path is outside the session workspace')}],
  ['tool_call',{tool:'file_write',tool_call_id:'c4'}],['tool_result',{tool:'file_write',tool_call_id:'c4',output:ok('saved')}],
  ['agent_step_end',{asst_id:'s2',content:'A second update, after the failed write was retried.'}],
  ['tool_call',{tool:'web_search',tool_call_id:'c5'}],['tool_result',{tool:'web_search',tool_call_id:'c5',output:ok('5 results')}],
  ['tool_call',{tool:'browser_read',tool_call_id:'c6'}],['tool_result',{tool:'browser_read',tool_call_id:'c6',output:failed('site not allowed')}],
  ['tool_call',{tool:'request_site',tool_call_id:'c7'}],['tool_result',{tool:'request_site',tool_call_id:'c7',output:ok({state:'requested'})}],
  ['tool_call',{tool:'browser_input',tool_call_id:'c8'}],['tool_result',{tool:'browser_input',tool_call_id:'c8',output:ok('clicked')}],
  ['tool_call',{tool:'shell_exec',tool_call_id:'c9'}],['tool_result',{tool:'shell_exec',tool_call_id:'c9',output:ok('exit 0')}],
  ['saved_approval',{tool:'shell_exec',match:'these values',reach:'this chat'}],
  ['mode_change',{from:'ask',to:'auto'}],
  ['tool_call',{tool:'ask_user_form',tool_call_id:'c10'}],['tool_result',{tool:'ask_user_form',tool_call_id:'c10',output:ok('shown')}],
  ['tool_call',{tool:'message_session',tool_call_id:'c11'}],['tool_result',{tool:'message_session',tool_call_id:'c11',output:ok('queued')}],
  ['tool_call',{tool:'build_work',tool_call_id:'c12'}],['tool_result',{tool:'build_work',tool_call_id:'c12',output:ok('release queued')}],
  ['tool_call',{tool:'host_admin',tool_call_id:'c13'}],['tool_result',{tool:'host_admin',tool_call_id:'c13',output:ok({state:'pending'})}],
  ['compaction_call',{reason:'automatic',model:'sample-model',input_bytes:182000}],['compaction_result',{summary:'Earlier messages folded into a summary.'}],
  ['retry_scheduled',{backup:true,from_model:'main-model',to_model:'backup-model',reason:'quota_exhausted',wait_seconds:0}],
  ['model_unreachable',{model:'main-model',reason:'timeout'}],
  ['agent_step_end',{asst_id:'s3',content:'A last update before the reply.'}],
  ['tool_call',{tool:'file_read',tool_call_id:'c14'}],
  ['response',{content:'This is a response row: the reply this run sent.'}],
].map(([kind,payload],index)=>({session_id:'sample',run_id:'sample',event_id:'sample-'+(index+1),seq:index+1,kind,payload}));
let sampleShown='';
async function sampleGet(url) {
  // Once per session (the sample's first message), so a remounted preview shows it again.
  const session=decodeURIComponent(new URL(url,location.origin).pathname.split('/')[4]||'');
  if(url.includes('/logs?'))return {events:SAMPLE_EVENTS,cursor:SAMPLE_EVENTS.length,has_more:false};
  const first=new URL(url,location.origin).searchParams.get('boundaries')?.split(',')[0];
  if(!first || sampleShown===session+'|'+first)return {segments:[],cursor:0};
  sampleShown=session+'|'+first;
  return {segments:[{id:'sample',run_id:'sample',boundary_item_id:first,first_seq:1,last_seq:SAMPLE_EVENTS.length,
    closed:true,latest:false,last_of_run:true,counts:{tools:14,updates:3,responses:1,modes:1,compactions:1}}],cursor:0};
}
// Own session-scoped chat elements and a separately authorized private activity view.
// Group summaries (counts, flags) load only for drawn messages; a group's events load only
// when it is expanded, so the private journal is never downloaded wholesale.
// cacheUser names the signed-in user for the browser activity cache; '' disables it.
export function createChatElements({app,isAdmin,chatUiFlag,cacheUser=()=>''}) {
let session=null, publicState=null, container=null, error='', enabled=false;
let summaries=new Map(), requested=new Set(), cursor=null, timer=0, busy=false, pending=false, generation=0;
let lastSeq=null, nextAllowed=0, runSignature=null, savedSignature='';
const nodes=new Map(), clusters=new Map();
const sample=()=>sampleUrl||Boolean(container?.closest('[data-chat-preview]'));
let ellipsis=null;
// Load each element-owned stylesheet once across session changes.
function styles() {
  for(const name of ['activity-group','mini-transcript','typing-ellipsis']) {
    const id='chat-element-style-'+name;
    if(document.getElementById(id))continue;
    const link=document.createElement('link');link.id=id;link.rel='stylesheet';
    link.href=new URL('./'+name+'/style.css',import.meta.url).href;document.head.append(link);
  }
  if(!document.getElementById('markdown-list-style')){
    const link=document.createElement('link');link.id='markdown-list-style';link.rel='stylesheet';
    link.href=new URL('../../shared-assets/shared/css/markdown.css',import.meta.url).href;document.head.append(link);
  }
}
const base=id=>'/api/v3/sessions/'+encodeURIComponent(id);
const get=(url,signal)=>sample()?sampleGet(url):fetch(url,{credentials:'same-origin',cache:'no-store',signal}).then(response=>{
  if(response.ok)return response.json();
  const failure=new Error('Activity unavailable ('+response.status+')');failure.status=response.status;throw failure;});
// Derives display state from the server's segment flags and the matching run snapshot.
function displayed(summary,runs) {
  const run=runs.find(r=>r.id===summary.run_id);
  const finalOutcome=summary.last_of_run && ['completed','failed','cancelled'].includes(run?.state);
  // A stop is superseded once the conversation resumes in any later segment.
  const resumed=run?.state==='cancelled' && !summary.latest;
  // A run folding context (its compacting phase) labels its group Compacting….
  return {...summary,kind:run?.kind||(run?.phase==='compacting'?'compaction':undefined),rows:summary.rows||[],events:summary.events||[],
    loading:summary.events?'':summary.loadFailed?'failed':'loading',
    state:resumed || (summary.closed && !finalOutcome)?'finished':run?.state || 'queued'};
}
// Folds summary segments in; a newer latest segment closes the others, and a later segment of the same run ends `last_of_run`.
function merge(segments) {
  for(const segment of segments) {
    for(const other of summaries.values()) {
      if(other.id===segment.id)continue;
      if(segment.latest){other.latest=false;other.closed=true;}
      if(segment.last_of_run && other.run_id===segment.run_id)other.last_of_run=false;
    }
    const old=summaries.get(segment.id);
    summaries.set(segment.id,{...segment,events:old?.events,rows:old?.rows});
    if(old && nodes.get(segment.id)?.element.open && old.last_seq!==segment.last_seq)void loadEvents(segment.id);
  }
}
// Loads one group's events from its run log, bounded to the group's sequence range. Events already
// held stay and only later ones are fetched, so a live group grows at its end; one load runs per group.
const loadingIds=new Set(),reloadIds=new Set();
async function loadEvents(id) {
  const summary=summaries.get(id), epoch=generation;
  if(!summary)return;
  if(loadingIds.has(id)){reloadIds.add(id);return;}
  loadingIds.add(id);
  try {
    const events=[...summary.events||[]];let after=events.at(-1)?.seq??summary.first_seq-1;
    for(;;) {
      const page=await get(base(session)+'/runs/'+encodeURIComponent(summary.run_id)+'/logs?after='+after);
      if(epoch!==generation)return;
      events.push(...page.events.filter(event=>event.seq<=summary.last_seq));
      if(!page.has_more || page.cursor>=summary.last_seq || page.cursor===after)break;
      after=page.cursor;
    }
    const current=summaries.get(id);
    if(current){current.events=events;current.rows=activityRows(events);current.loadFailed=false;}
  } catch(failure) {
    if(epoch!==generation)return;
    error='Activity details unavailable';const current=summaries.get(id);if(current)current.loadFailed=true;
  } finally {if(epoch===generation){loadingIds.delete(id);}}
  if(epoch!==generation)return;
  paint();
  if(reloadIds.delete(id))void loadEvents(id);
}
// Fetches summaries for newly drawn messages, then groups that changed since the cursor.
async function refresh() {
  if(!session)return;
  // A refresh asked for while one runs follows it, so no push or newly drawn message is lost.
  if(busy){pending=true;return;}
  busy=true;const epoch=generation,id=session,before=error;let changed=false;
  try {
    const drawn=[...container?.children||[]].map(node=>node.dataset.publicId).filter(value=>value && !requested.has(value));
    // Direct calls of an outside agent belong to no message: the newest of them are asked for.
    if(cursor===null && container?.dataset.direct){const page=await get(base(id)+'/activity?view=summary&boundaries=');if(epoch!==generation)return;cursor=Math.max(0,page.cursor-DIRECT_STEPS);}
    // An empty window still needs a cursor for live changes.
    if(cursor===null && !drawn.length){const page=await get(base(id)+'/activity?view=summary&boundaries=');if(epoch!==generation)return;cursor=page.cursor;}
    for(let index=0;index<drawn.length;index+=100) {
      const batch=drawn.slice(index,index+100);
      const page=await get(base(id)+'/activity?view=summary&boundaries='+encodeURIComponent(batch.join(',')));
      if(epoch!==generation)return;
      batch.forEach(value=>requested.add(value));merge(page.segments);changed=true;
      // Groups drawn now are current as of this page; later polls only need newer changes.
      if(cursor===null)cursor=page.cursor;
    }
    if(cursor!==null) {
      const page=await get(base(id)+'/activity?view=summary&after='+cursor);
      if(epoch!==generation)return;
      merge(page.segments);cursor=page.cursor;changed||=page.segments.length>0;
    }
    error='';
  } catch(failure) {
    if(epoch!==generation)return;
    if([401,403,404].includes(failure.status)){void forgetActivity(cacheUser(),id).catch(()=>{});disconnectActivity();return;}
    error='Loading…';clearTimeout(timer);timer=setTimeout(poke,RETRY_MS);
  } finally {if(epoch===generation)busy=false;}
  if(epoch!==generation)return;
  if(changed)persist(id);
  if(pending){pending=false;void refresh();}
  // A refresh with no new summaries, messages or error leaves the DOM untouched.
  if(changed || error!==before)paint();
  // Share the newest group's counts so the session dropdown shows them without its own request.
  const latest=changed&&[...summaries.values()].find(summary=>summary.latest);
  if(latest)document.dispatchEvent(new CustomEvent('v3:activity-latest',{detail:{session_id:id,run_id:latest.run_id,counts:latest.counts}}));
}
// New activity is pushed, not polled: the session stream's session_updated carries the newest
// activity seq (v3:activity-seq from the chat client). A changed seq, a reconnect, a run starting or
// ending, or the tab becoming visible asks for the groups after the cursor, at most once per
// PUSH_MIN_MS per tab and never while the tab is hidden. A failed read retries after RETRY_MS.
// Journal steps back from the newest that a direct chat reads when it opens.
const DIRECT_STEPS=2000;
const PUSH_MIN_MS=2000,RETRY_MS=5000,ENDED=new Set(['completed','failed','cancelled']);
function poke() {
  clearTimeout(timer);timer=0;
  if(!enabled || document.hidden)return;
  const wait=nextAllowed-Date.now();
  if(wait>0){timer=setTimeout(poke,wait);return;}
  nextAllowed=Date.now()+PUSH_MIN_MS;void refresh();
}
document.addEventListener('v3:activity-seq',event=>{
  const detail=event.detail||{};
  if(!enabled || detail.session_id!==session)return;
  if(!detail.reconnect){if(detail.seq===lastSeq)return;lastSeq=detail.seq;}
  poke();
});
document.addEventListener('visibilitychange',()=>{if(enabled && !document.hidden)poke();});
// Saves finished groups (counts and seq ranges, never events) for the next open. Groups of a run that
// may still change stay out and the saved cursor stops before them, so the next open re-reads them.
function persist(id) {
  const user=cacheUser();
  if(!user || sample() || cursor===null)return;
  const runs=publicState?.runs||[],saved=[];let through=cursor;
  for(const summary of summaries.values()) {
    const run=runs.find(r=>r.id===summary.run_id);
    if(run?ENDED.has(run.status||run.state):summary.closed && !summary.latest){const {events,rows,...rest}=summary;saved.push(rest);}
    else through=Math.min(through,summary.first_seq-1);
  }
  const signature=through+':'+saved.length+':'+saved.reduce((most,summary)=>Math.max(most,summary.last_seq),0);
  if(signature===savedSignature)return;
  savedSignature=signature;
  void saveActivity(user,id,{cursor:through,requested:[...requested],segments:saved}).catch(()=>{});
}
// Draws cached finished groups at once, then asks the server only for what follows their cursor.
async function start() {
  const epoch=generation,id=session,user=cacheUser();
  if(user && !sample()) {
    busy=true;
    const cached=await readActivity(user,id).catch(()=>null);
    if(epoch!==generation)return;
    if(cached){merge(cached.segments);cursor=cached.cursor;for(const value of cached.requested)requested.add(value);paint();}
    busy=false;pending=false;
  }
  await refresh();
}
// Opened groups far from the reading point hold nothing (user direction 12-02): one more than
// FAR_MARGIN from the transcript's visible part is closed, its drawn rows and downloaded steps
// dropped; opening it again downloads its steps. Closed groups never hold steps.
const FAR_MARGIN='200% 0px';
let far=null;
/** Drops a group's downloaded steps; its counts stay for the head. */
function forget(id){const summary=summaries.get(id);if(summary){summary.events=undefined;summary.rows=undefined;summary.loadFailed=false;}}
/** Runs `change` with the first visible message kept at the same pixel: a group released above
 *  the reading point shrinks, and browsers without scroll anchoring (iOS Safari) would jump. */
function keepPlace(change) {
  const scroller=container?.closest('#chat-messages');
  if(!scroller){change();return;}
  const top=scroller.getBoundingClientRect().top;
  const ref=[...container.children].find(node=>node.dataset.publicId && node.getBoundingClientRect().bottom>top);
  const before=ref?.getBoundingClientRect().top;
  change();
  if(ref?.isConnected)scroller.scrollTop+=ref.getBoundingClientRect().top-before;
}
/** Closes and empties an opened group or folded cluster that scrolled far away, keeping the
 *  reader's place. Closing runs the group's toggle handler, whose history release pops one
 *  identical back marker (web/shell/history-back.js), so no navigation happens. */
function releaseFar(element) {keepPlace(()=>releaseNow(element));}
function releaseNow(element) {
  if(element.classList.contains('v3-activity-cluster')) {
    element.open=false;element._transcript?.release();
    for(const id of element._memberIds||[])forget(id);
    return;
  }
  for(const [id,entry] of nodes) if(entry.element===element) {entry.release();forget(id);return;}
}
/** Watches a group or cluster while it is open; the transcript scroller is the frame. */
function watchOpening(element) {
  element.addEventListener('toggle',()=>{
    if(!element.open){far?.unobserve(element);return;}
    if(typeof IntersectionObserver!=='function')return;
    const root=container?.closest('#chat-messages')||null;
    if(!far || far.root!==root) {
      far?.disconnect();
      far=new IntersectionObserver(entries=>{for(const seen of entries)if(!seen.isIntersecting && seen.target.open)releaseFar(seen.target);},{root,rootMargin:FAR_MARGIN});
    }
    far.observe(element);
  });
}
// The glimmer follows the session's live state, set by chat.js from isLive (the session list's signal).
document.addEventListener('chat:session-live',()=>paint());
// Place groups after matching public-message anchors and refresh labels from summary state.
function paint() {
  if(!enabled || !publicState || !container || session!==app.currentSessionId) return;
  const progressActive=!!container.closest('.session-live');
  document.querySelector('#session-dropdown-icon')?.classList.toggle('activity-running',progressActive);
  const rows=new Map([...container.children].map(n=>[n.dataset.publicId,n]));
  const ordered=[...summaries.values()].sort((a,b)=>a.first_seq-b.first_seq);
  const lastGroup=ordered.at(-1), keep=new Set(), tails=new Map(), shown=new Map();
  for(const summary of ordered) {
    const direct=container.dataset.direct&&!rows.has(summary.boundary_item_id);
    // Its message is outside the drawn window, or there is none: a direct call stands after what the
    // person had typed by then, or first of all.
    const boundary=direct?typedBefore(summary):rows.get(summary.boundary_item_id);
    if(!boundary && !direct) continue;
    const place=direct?boundary:summary.boundary_item_id;
    keep.add(summary.id);
    let entry=nodes.get(summary.id);
    if(!entry) {
      const transcript=createMiniTranscript(),id=summary.id;
      // Expanding is the only path that downloads a group's events.
      entry=createActivityGroup({transcript:{...transcript,open(){const held=summaries.get(id);if(held){held.loadFailed=false;}transcript.open();if(!held?.events){paint();void loadEvents(id);}}}});
      watchOpening(entry.element);
      nodes.set(id,entry);
    }
    const node=entry.element,group=displayed(direct?{...summary,boundary_quality:'recorded'}:summary,publicState.runs||[]);
    entry.update(group,{error:summary===lastGroup?error:'',active:progressActive && summary===lastGroup});shown.set(node,group);
    const anchor=tails.get(place) || boundary;
    // Moving a node out and back resets every scroller inside it, so leave placed nodes alone;
    // a folded cluster drawn between the message and its first group does not count as a gap.
    const next=anchor?anchor.nextSibling:container.firstChild;
    const placed=next===node || (next?.classList?.contains('v3-activity-cluster') && next.nextSibling===node);
    if(!placed) container.insertBefore(node,next);
    tails.set(place,node);
  }
  // A group whose message left the drawn window goes, and so do the steps it downloaded.
  for(const [id,entry] of nodes) if(!keep.has(id)) {far?.unobserve(entry.element);entry.dispose();nodes.delete(id);forget(id);}
  cluster(shown,progressActive,nodes.get(lastGroup?.id)?.element);
  if(ellipsis && container.lastElementChild!==ellipsis.element)container.append(ellipsis.element);
  app._reLandAnchor?.();
  // Newly drawn messages (window scroll, live replies) fetch their summaries right away.
  if([...rows.keys()].some(value=>value && !requested.has(value)))void refresh();
}
/** The last message the person had typed when this direct call began, or null. */
function typedBefore(summary) {
  const began=Number(publicState.runs?.find(run=>run.id===summary.run_id)?.created_at)||0;
  return [...container.children].filter(node=>node.dataset.publicId&&Number(node.dataset.created)<=began).at(-1)||null;
}
// Folds each unbroken run of activity groups and background notice rows (until the agent's next
// visible message) under one summary; members stay in place and show when it is expanded.
function cluster(shown,active,lastNode) {
  const used=new Set();let span=[];
  const build=members=>{
    const key=members[0].dataset.publicId||members[0].dataset.activityGroupId;used.add(key);
    let element=clusters.get(key);
    if(!element){
      const transcript=createMiniTranscript();
      // One disclosure and one scroller: members render inside this transcript, never beside it.
      element=createActivityGroup({transcript:{...transcript,
        open(){transcript.open();for(const id of element._memberIds||[]){const held=summaries.get(id);if(held)held.loadFailed=false;if(!held?.events)void loadEvents(id);}}}}).element;
      element.classList.add('v3-activity-cluster');element._transcript=transcript;watchOpening(element);
      element.addEventListener('toggle',paint);clusters.set(key,element);
    }
    if(members[0].previousSibling!==element)container.insertBefore(element,members[0]);
    const groups=members.filter(node=>shown.has(node)).map(node=>shown.get(node)),counts={};
    for(const group of groups)for(const [kind,count] of Object.entries(group.counts||{}))counts[kind]=(counts[kind]||0)+count;
    const cache={input:0,cached:0,output:0,limits:null};
    for(const group of groups){cache.input+=group.cache?.input||0;cache.cached+=group.cache?.cached||0;
      cache.output+=group.cache?.output||0;cache.limits=group.cache?.limits||cache.limits;}
    // Background notice rows count by kind: sub-agents, builds and background calls.
    const kinds={};
    for(const node of members){
      let parsed={};try{parsed=JSON.parse(node.dataset.noticeKinds||'{}');}catch{}
      if(!node.dataset.noticeKinds&&node.dataset.subagentNotices)parsed={'sub-agent':Number(node.dataset.subagentNotices)};
      for(const [kind,count] of Object.entries(parsed))kinds[kind]=(kinds[kind]||0)+count;
    }
    // Spawn calls already count their sub agents; notice rows report the same ones.
    const reported=kinds['sub-agent']||0;delete kinds['sub-agent'];
    counts.subagents=counts.subagents||reported;
    paintActivityHead(element.firstElementChild,{...(groups.at(-1)||{state:'completed'}),counts,cache},
      {error:members.includes(lastNode)?error:'',extra:Object.entries(kinds).map(([kind,count])=>count+' '+kind+(count===1?'':'s'))});
    element.setAttribute('aria-label','Activity group');
    element.classList.toggle('v2-activity-group-glimmer',active && members.some(node=>node.classList.contains('v2-activity-group-glimmer')));
    // Merge every member's rows, or its build and background notice lines, in document order.
    const entries=[],events=[];
    for(const node of members){
      const group=shown.get(node);
      if(group){
        for(const row of group.rows)entries.push({id:(node.dataset.activityGroupId||'')+':'+row.id,row});
        events.push(...group.events);
      } else {
        [...node.children].forEach((child,index)=>entries.push({id:node.dataset.publicId+':'+index,node:child,signature:child.textContent}));
      }
    }
    element._memberIds=members.filter(node=>shown.has(node)).map(node=>node.dataset.activityGroupId);
    const loading=groups.some(group=>group.loading==='loading')?'loading':groups.length && groups.every(group=>group.loading==='failed')?'failed':'';
    element._transcript.render(entries,events,loading);
    // Members stay in place as anchors and counts; this transcript is their only visible surface.
    for(const node of members)node.classList.add('v3-cluster-member','v3-cluster-hidden');
  };
  const flush=()=>{
    const groups=span.filter(node=>shown.has(node)).length;
    if(span.length>1 && (groups>1 || span.some(node=>node.dataset.subagentNotices)))build(span);
    else for(const node of span)node.classList.remove('v3-cluster-member','v3-cluster-hidden');
    span=[];
  };
  for(const node of [...container.children]) {
    if(node.classList.contains('v3-activity-cluster'))continue;
    if(shown.has(node) || node.dataset.subagentNotices)span.push(node);else flush();
  }
  flush();
  for(const [key,element] of clusters) if(!used.has(key)){element._transcript?.dispose();element.remove();clusters.delete(key);}
}
// Stop polling and drop every private summary and group, for a policy change or a new session.
function stopActivity() {
  ++generation;enabled=false;busy=false;pending=false;clearTimeout(timer);timer=0;
  lastSeq=null;nextAllowed=0;runSignature=null;savedSignature='';
  summaries=new Map();requested=new Set();cursor=null;sampleShown='';far?.disconnect();far=null;
  for(const entry of nodes.values())entry.dispose();nodes.clear();
  for(const element of clusters.values()){element._transcript?.dispose();element.remove();}clusters.clear();
  for(const node of container?.querySelectorAll('.v3-cluster-member')||[])node.classList.remove('v3-cluster-member','v3-cluster-hidden');
  document.querySelector('#session-dropdown-icon')?.classList.remove('activity-running');
}
// Stop the current watch and dispose rendered groups before changing session or policy.
function disconnectActivity() {
  stopActivity();
  ellipsis?.dispose();ellipsis=null;
  session=null;publicState=null;container=null;error='';
}
// Enforce revocation, feature-flag, and administrator gates before watching this session.
function renderActivity(state,target) {
  if(state.revoked) {
    disconnectActivity();return;
  }
  if(session!==state.sessionId) {
    disconnectActivity();session=state.sessionId;styles();
  }
  container=target;publicState=state;
  const config=chatUiFlag('chat_elements',{});
  if(!ellipsis){ellipsis=createTypingEllipsis();container.append(ellipsis.element);}
  ellipsis.update((state.runs||[]).filter(run=>!run.session_id||run.session_id===session),{enabled:config?.typing_ellipsis?.enabled!==false});
  // Preserve the tail position as public messages and activity groups arrive.
  if(container.lastElementChild!==ellipsis.element)container.append(ellipsis.element);
  // The sample (chat configurator preview) shows its group to anyone: it holds no private journal.
  if(!chatUiFlag('show_activity_groups',false) || config?.activity_group?.enabled===false || (!isAdmin() && !sample())) {
    stopActivity();return;
  }
  // A run starting or ending changes group flags and counts without new activity rows.
  const runs=(state.runs||[]).filter(run=>!run.session_id||run.session_id===session).map(run=>run.id+':'+(run.status||run.state)).join(',');
  if(!enabled){enabled=true;runSignature=runs;void start();}
  else if(runs!==runSignature){runSignature=runs;poke();}
  paint();
}
// The panel owns render/disconnect and calls disconnect on session change or teardown.
return {render:renderActivity,disconnect:disconnectActivity};
}
