'use strict';
// Renders only a window of a session's messages around the reader's saved position or the latest message, loading and dropping rows as the reader scrolls.
/** Keeps the transcript DOM to a bounded slice of the session's messages. render(item) draws one row; paint() runs once after a batch. */
export function mountTranscriptWindow({scroller,inner,getProfile,render,paint,replaced=()=>[],storage=globalThis.localStorage}) {
  const abort=new AbortController();
  let id=null,all=[],start=0,end=0,busy=false,saveTimer=0,landing=null,landTimers=[];
  // Older messages that wait on the server (a chat opened by its tail): has() whether any do,
  // load() the next page (oldest first). Without it the window holds the whole history.
  let older={has:()=>false,load:async()=>[]},loadingOlder=false;
  // Rows that arrive (for example from a queue refresh) before open() are merged into its window.
  let early=new Map();
  /** Reads the live profile; a missing or disabled section renders every message as before. */
  const config=()=>{const value=getProfile()?.transcript_window||{};const n=(key,fallback)=>Number.isInteger(value[key])&&value[key]>0?value[key]:fallback;
    return {enabled:value.enabled!==false,above:n('messages_above',30),below:n('messages_below',20),step:n('load_more_step',20),threshold:n('load_threshold_px',600),remember:value.remember_position!==false};};
  const key=()=>'webagent.chat.position.'+id;
  function readSaved(){try{const seq=Number(storage?.getItem(key()));return Number.isFinite(seq)&&seq>0?seq:0;}catch{return 0;}}
  function writeSaved(seq){try{if(seq)storage?.setItem(key(),String(seq));else storage?.removeItem(key());}catch{/* Position memory is optional. */}}
  const rowFor=item=>[...inner.children].find(row=>row.dataset.publicId===item.id);
  /** Draws all[from,to) without per-row activity repaints, then repaints once. */
  function draw(from,to){for(let i=from;i<to;i++)render(all[i]);paint();}
  /** Removes all[from,to) rows; paint() then drops their orphaned activity groups. */
  function drop(from,to){for(let i=from;i<to;i++)rowFor(all[i])?.remove();}
  /** Keeps the first visible row in place while rows above it change; correct whether or not the browser's own scroll anchoring already adjusted. */
  function keepOffset(change){const top=scroller.getBoundingClientRect().top,ref=[...inner.querySelectorAll('[data-public-id][data-seq]')].find(node=>node.getBoundingClientRect().bottom>top),before=ref?.getBoundingClientRect().top;
    change();if(ref?.isConnected)scroller.scrollTop+=ref.getBoundingClientRect().top-before;}
  /** Stops re-landing a restored position once the reader moves. */
  function stopLanding(){landing=null;landTimers.forEach(clearTimeout);landTimers=[];}
  /** Opens a session: draws the window around the saved position, or the newest messages. Returns the row to land on, if any. */
  function open(sessionId,messages){
    const merged=new Map([...early.values(),...messages].map(item=>[item.id,item]));early=new Map();
    id=sessionId;all=[...merged.values()].sort((a,b)=>a.seq-b.seq);const c=config();
    if(!c.enabled){start=0;end=all.length;draw(start,end);return null;}
    // A saved place older than the loaded part opens at the end, as if it were there.
    const below=older.has()&&all.length&&readSaved()<all[0].seq;
    const saved=c.remember&&!below?readSaved():0,index=saved?all.findIndex(item=>item.seq>=saved):-1;
    if(index>=0){start=Math.max(0,index-c.above);end=Math.min(all.length,index+c.below+1);}
    else{end=all.length;start=Math.max(0,end-c.above);}
    draw(start,end);
    // A saved place lands even near the end; otherwise the reopened chat follows the tail and the place is lost.
    return index>=0?rowFor(all[index])||null:null;
  }
  /** Drops the messages past the window's size from the bottom of the drawn rows, after rows were added at the top. */
  function trimBelow(c){const to=start+c.above+c.below+2*c.step;if(end>to){drop(to,end);end=to;paint();}}
  /** Takes the messages `item` replaced on the server (replaced(all,item) names them) out of memory,
   *  and their rows if drawn; true when a drawn row went. */
  function supersede(item){
    let drawn=false;
    for(const old of replaced(all,item)){
      const at=all.indexOf(old);if(at<0)continue;
      if(at<start){start--;end--;}else if(at<end){rowFor(old)?.remove();end--;drawn=true;}
      all.splice(at,1);
    }
    return drawn;
  }
  /** Admits a live or recovered message; returns whether it belongs in the drawn window. */
  function accept(item){
    if(!id){early.set(item.id,item);return false;}
    const at=all.findIndex(row=>row.id===item.id);
    if(at>=0){all[at]=item;return at>=start&&at<end;}
    const removed=supersede(item);
    let index=all.length;while(index>0&&all[index-1].seq>item.seq)index--;
    const atTail=end===all.length;all.splice(index,0,item);
    if(index<start){start++;end++;return false;}
    if(index<end||atTail){end++;return true;}
    if(removed)paint();
    return false;
  }
  /** Reached the oldest loaded row with older ones on the server: fetch pages until one adds
   *  rows (or none are left), put them in front, and draw toward the reader with the first
   *  visible row kept in place. One request at a time. */
  async function loadOlder(){
    if(loadingOlder||!id)return;loadingOlder=true;const session=id;
    try{
      let added=[];
      while(!added.length&&older.has()){
        const rows=await older.load();if(id!==session)return;
        const known=new Set(all.map(item=>item.id));
        added=(rows||[]).filter(item=>!known.has(item.id)&&(!all.length||item.seq<all[0].seq)).sort((a,b)=>a.seq-b.seq);
        if(!rows?.length)break;
      }
      if(!added.length)return;
      all=[...added,...all];start+=added.length;end+=added.length;
      const c=config();
      if(!c.enabled){keepOffset(()=>draw(0,start));start=0;return;}
      const from=Math.max(0,start-c.step);keepOffset(()=>draw(from,start));start=from;trimBelow(c);
    }catch{/* The next scroll asks again; a rewritten history reopens the chat. */}
    finally{loadingOlder=false;}
  }
  /** Extends the window toward the reader and trims the far side to its configured size. */
  function update(){
    if(!id||busy)return;const c=config();
    if(scroller.scrollTop<c.threshold&&start===0&&older.has()){void loadOlder();return;}
    if(!c.enabled)return;
    const limit=c.above+c.below+2*c.step;busy=true;
    try{
      if(scroller.scrollTop<c.threshold&&start>0){
        const from=Math.max(0,start-c.step);keepOffset(()=>draw(from,start));start=from;
        trimBelow(c);
      }else if(scroller.scrollHeight-scroller.clientHeight-scroller.scrollTop<c.threshold&&end<all.length){
        const to=Math.min(all.length,end+c.step);draw(end,to);end=to;
        if(end-start>limit){const from=end-limit;keepOffset(()=>{drop(start,from);paint();});start=from;}
      }
    }finally{busy=false;}
  }
  /** Saves the first visible message, or clears the position when the reader is at the latest message. */
  function save(){
    if(!id||landing||!config().remember)return;
    const atTail=end===all.length&&scroller.scrollHeight-scroller.clientHeight-scroller.scrollTop<=config().threshold/4;
    if(atTail){writeSaved(0);return;}
    const top=scroller.getBoundingClientRect().top;
    const row=[...inner.querySelectorAll('[data-public-id][data-seq]')].find(node=>node.getBoundingClientRect().bottom>top);
    writeSaved(row?Number(row.dataset.seq):0);
  }
  for(const type of ['wheel','touchstart','pointerdown','keydown'])scroller.addEventListener(type,stopLanding,{passive:true,signal:abort.signal});
  scroller.addEventListener('scroll',()=>{update();clearTimeout(saveTimer);saveTimer=setTimeout(save,250);},{passive:true,signal:abort.signal});
  return {open,accept,update,
    /** Whether older messages exist above the drawn window, in memory or on the server. */
    hasEarlier:()=>start>0||older.has(),
    /** Where older messages come from when the history is only partly loaded (see `older`). */
    setOlder(source){older=source&&typeof source.has==='function'&&typeof source.load==='function'?source:{has:()=>false,load:async()=>[]};},
    /** Lands a restored row at the top and re-lands it while late layout (images, activity groups) settles, until the reader scrolls. */
    land(row){stopLanding();landing=row;const go=()=>{if(landing===row&&row.isConnected)row.scrollIntoView({block:'start'});};go();landTimers=[100,300,700,1200].map(ms=>setTimeout(go,ms));landTimers.push(setTimeout(stopLanding,1300));},
    /** Forgets the session; the next open starts a fresh window. */
    reset(){stopLanding();id=null;all=[];early=new Map();start=end=0;clearTimeout(saveTimer);},
    destroy(){stopLanding();clearTimeout(saveTimer);abort.abort();}};
}
