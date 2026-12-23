'use strict';
// Renders only a window of a session's messages around the reader's saved position or the latest message, loading and dropping rows as the reader scrolls.
/** Keeps the transcript DOM to a bounded slice of the session's messages. render(item) draws one row; paint() runs once after a batch. */
export function mountTranscriptWindow({scroller,inner,getProfile,render,paint,replaced=()=>[],storage=globalThis.localStorage}) {
  const abort=new AbortController();
  let id=null,all=[],start=0,end=0,busy=false,saveTimer=0,landing=null,landTimers=[],landOffset=0,readerAt=-Infinity,openedAt=0;
  // Older messages that wait on the server (a chat opened by its tail): has() whether any do,
  // load() the next page (oldest first). Without it the window holds the whole history.
  let older={has:()=>false,load:async()=>[]},loadingOlder=false;
  // Rows that arrive (for example from a queue refresh) before open() are merged into its window.
  let early=new Map();
  // How long after the reader's own wheel, touch, pointer or key input a scroll counts as theirs and moves the saved place.
  const READER_SCROLL_MS=2000;
  // At most this many older pages are fetched to reach a saved place; past that the chat stays at the end.
  const REACH_PAGES=50;
  /** Reads the live profile; a missing or disabled section renders every message as before. */
  const config=()=>{const value=getProfile()?.transcript_window||{};const n=(key,fallback)=>Number.isInteger(value[key])&&value[key]>0?value[key]:fallback;
    return {enabled:value.enabled!==false,above:n('messages_above',30),below:n('messages_below',20),step:n('load_more_step',20),threshold:n('load_threshold_px',600),remember:value.remember_position!==false};};
  const key=()=>'webagent.chat.position.'+id;
  /** Reads the saved place: the first visible message's seq and how many pixels of it were scrolled past ("seq" or "seq:offset"). */
  function readSaved(){try{const [seq,offset]=String(storage?.getItem(key())??'').split(':').map(Number);return Number.isFinite(seq)&&seq>0?{seq,offset:Number.isFinite(offset)&&offset>0?offset:0}:null;}catch{return null;}}
  function writeSaved(place){try{if(place)storage?.setItem(key(),place.offset?place.seq+':'+place.offset:String(place.seq));else storage?.removeItem(key());}catch{/* Position memory is optional. */}}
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
  /** Lands a restored row at the top, scrolled past by its saved offset, and re-lands it while late layout (images, activity groups) settles, until the reader scrolls. */
  function land(row){stopLanding();landing=row;const go=()=>{if(landing===row&&row.isConnected){row.scrollIntoView({block:'start'});if(landOffset)scroller.scrollTop+=landOffset;}};go();landTimers=[100,300,700,1200].map(ms=>setTimeout(go,ms));landTimers.push(setTimeout(stopLanding,1300));}
  /** Opens a session: draws the window around the saved position, or the newest messages. Returns the row to land on, if any. */
  function open(sessionId,messages){
    const merged=new Map([...early.values(),...messages].map(item=>[item.id,item]));early=new Map();
    id=sessionId;all=[...merged.values()].sort((a,b)=>a.seq-b.seq);const c=config();openedAt=Date.now();
    if(!c.enabled){start=0;end=all.length;draw(start,end);return null;}
    const place=c.remember?readSaved():null;
    // A saved place older than the loaded part opens at the end, then older pages load until it is reached.
    const below=Boolean(place)&&older.has()&&all.length>0&&place.seq<all[0].seq;
    const index=place&&!below?all.findIndex(item=>item.seq>=place.seq):-1;
    landOffset=index>=0?place.offset:0;
    if(index>=0){start=Math.max(0,index-c.above);end=Math.min(all.length,index+c.below+1);}
    else{end=all.length;start=Math.max(0,end-c.above);}
    draw(start,end);
    if(below)void reach(place,sessionId);
    // A saved place lands even near the end; otherwise the reopened chat follows the tail and the place is lost.
    return index>=0?rowFor(all[index])||null:null;
  }
  /** Loads older pages until the saved place is in memory, then redraws the window around it and lands there; stops if the reader moves or the session changes. */
  async function reach(place,session){
    if(loadingOlder)return;loadingOlder=true;
    const moved=()=>id!==session||readerAt>openedAt;
    try{
      for(let pages=0;pages<REACH_PAGES&&older.has()&&all.length&&place.seq<all[0].seq;pages++){
        const rows=await older.load();if(moved())return;
        if(!rows?.length)break;
        const known=new Set(all.map(item=>item.id));
        const added=rows.filter(item=>!known.has(item.id)&&item.seq<all[0].seq).sort((a,b)=>a.seq-b.seq);
        all=[...added,...all];start+=added.length;end+=added.length;
      }
      if(moved()||place.seq<all[0]?.seq&&older.has())return;
      const index=all.findIndex(item=>item.seq>=place.seq);if(index<0)return;
      const c=config();drop(start,end);start=Math.max(0,index-c.above);end=Math.min(all.length,index+c.below+1);draw(start,end);
      landOffset=place.offset;const row=rowFor(all[index]);if(row)land(row);
    }catch{/* The chat stays at the end; scrolling up still loads older pages. */}
    finally{loadingOlder=false;}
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
  /** Takes the messages with these ids out of memory, and their rows if drawn, keeping the first
   *  visible row in place (the server deleted them without replacing them: a resumed run's
   *  notice card). True when a drawn row went. */
  function remove(ids){
    const gone=new Set(ids);let drawn=false;
    keepOffset(()=>{for(let at=all.length-1;at>=0;at--){
      if(!gone.has(all[at].id))continue;
      if(at<start){start--;end--;}else if(at<end){rowFor(all[at])?.remove();end--;drawn=true;}
      all.splice(at,1);
    }});
    if(drawn)paint();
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
  /** Saves the first visible message and how far into it the reader is, or clears the position at the latest message. */
  function save(){
    saveTimer=0;
    if(!id||landing||!config().remember)return;
    const atTail=end===all.length&&scroller.scrollHeight-scroller.clientHeight-scroller.scrollTop<=config().threshold/4;
    if(atTail){writeSaved(null);return;}
    const top=scroller.getBoundingClientRect().top;
    const row=[...inner.querySelectorAll('[data-public-id][data-seq]')].find(node=>node.getBoundingClientRect().bottom>top);
    // No drawn row (the transcript is being replaced) keeps the place saved before.
    if(row)writeSaved({seq:Number(row.dataset.seq),offset:Math.max(0,Math.round(top-row.getBoundingClientRect().top))});
  }
  /** Writes a pending save now, before the rows go (a session switch) or the page is hidden. */
  function flush(){if(!saveTimer)return;clearTimeout(saveTimer);save();}
  const reader=()=>{readerAt=Date.now();stopLanding();};
  for(const type of ['wheel','touchstart','touchmove','pointerdown','keydown'])scroller.addEventListener(type,reader,{passive:true,signal:abort.signal});
  scroller.addEventListener('scroll',()=>{update();
    // Only the reader's own scrolling (and its glide while a save is pending) moves the saved place; the chat's automatic scrolls do not.
    if(!saveTimer&&Date.now()-readerAt>READER_SCROLL_MS)return;
    clearTimeout(saveTimer);saveTimer=setTimeout(save,250);},{passive:true,signal:abort.signal});
  globalThis.addEventListener?.('pagehide',flush,{signal:abort.signal});
  globalThis.document?.addEventListener?.('visibilitychange',()=>{if(globalThis.document.visibilityState==='hidden')flush();},{signal:abort.signal});
  return {open,accept,remove,update,land,flush,
    /** Whether older messages exist above the drawn window, in memory or on the server. */
    hasEarlier:()=>start>0||older.has(),
    /** Where older messages come from when the history is only partly loaded (see `older`). */
    setOlder(source){older=source&&typeof source.has==='function'&&typeof source.load==='function'?source:{has:()=>false,load:async()=>[]};},
    /** The reader sent a message and moves to the end: drops the saved place so the session reopens at the latest message. */
    forget(){clearTimeout(saveTimer);saveTimer=0;if(id)writeSaved(null);},
    /** Forgets the session; the next open starts a fresh window. */
    reset(){flush();stopLanding();id=null;all=[];early=new Map();start=end=0;clearTimeout(saveTimer);saveTimer=0;},
    destroy(){stopLanding();clearTimeout(saveTimer);abort.abort();}};
}
