'use strict';
// V2 chat-ui/session-load landing: live rects, exact tail shortfall, local settle.
// Keeps new user turns visible while respecting reader scroll intent Config: config/web/chat/chat-scroll.json -> user_turn_anchor.
/** Coordinates user-turn landing, tail following, and directional settle snaps for a transcript. Call destroy when its panel is unmounted. */
export function mountTranscriptAnchor({scroller,inner,header,composer,layer,getProfile,userSelector='.chat-bubble.user[data-public-id]'}) {
  const abort=new AbortController();
  let focusedId=null,landedAt=null,deadline=0,active=false,following=true,intentUntil=0,snapTimer=0,snapFallback=0,snapping=false,frame=0;
  // The running send flight: the view gliding and the message copy travelling from the composer.
  let flight=null;
  /** Accepts only finite nonnegative pixel values, otherwise using the configured fallback. */
  const px=(value,fallback)=>Number.isFinite(Number(value))&&Number(value)>=0?Number(value):fallback;
  /** Reads the live user-turn anchor profile on each decision. */
  const config=()=>getProfile()?.user_turn_anchor||{};
  // Durable row IDs keep the cooldown across transcript reprojections. Only
  // reader movement rearms a consumed anchor; layout and smooth snaps cannot.
  const consumed={up:new Set(),down:new Set()};
  // A landing owns one shared exclusion zone. Neighboring bubbles cannot take
  // turns pulling the reader around until a reader scroll leaves this zone.
  let neighborhoodLanding=null;
  /** Resolves one non-directional profile setting through the shared pixel validator. */
  const setting=(name,fallback)=>px(config()[name],fallback);
  // Up approaches a pin from below (larger scrollTop); down from above.
  /** Resolves a directional override, falling back to the shared setting. */
  const directionSetting=(direction,name,fallback)=>px(config()[direction]?.[name],setting(name,fallback));
  /** Returns transcript rows that are eligible for user-turn anchoring. */
  const users=()=>Array.from(inner.querySelectorAll(userSelector));
  /** Computes the larger of configured landing gap and measured header clearance. */
  const pad=()=>Math.max(px(config().landing_gap_px,62),header.getBoundingClientRect().bottom-scroller.getBoundingClientRect().top+setting('header_clearance_px',8));
  /** Converts a row's live rectangle to the scroll position that clears the header. */
  const target=row=>Math.max(0,scroller.scrollTop+row.getBoundingClientRect().top-scroller.getBoundingClientRect().top-pad());
  /** Adds tail space when the desired row alignment exceeds the current scroll range. */
  function reachable(top){const shortfall=top-Math.max(0,scroller.scrollHeight-scroller.clientHeight);if(shortfall>0){const extra=parseFloat(inner.style.getPropertyValue('--v3-anchor-extra'))||0;inner.style.setProperty('--v3-anchor-extra',(extra+shortfall)+'px');void inner.offsetHeight;}}
  /** Reads the send flight's settings, defaulting to a 350ms ease-out glide. */
  const sendAnimation=()=>config().send_animation||{};
  /** Parses a CSS easing keyword or cubic-bezier() into a 0-1 progress curve, defaulting to ease-out. */
  function curve(text) {
    const name=String(text??'').trim();
    const named={linear:[0,0,1,1],ease:[.25,.1,.25,1],'ease-in':[.42,0,1,1],'ease-out':[0,0,.58,1],'ease-in-out':[.42,0,.58,1]}[name];
    const match=/^cubic-bezier\(([^)]*)\)$/.exec(name);
    const numbers=match?match[1].split(',').map(Number):named;
    const [x1,y1,x2,y2]=numbers&&numbers.length===4&&numbers.every(Number.isFinite)?numbers:[0,0,.58,1];
    const bezier=(a,b,t)=>3*(1-t)*(1-t)*t*a+3*(1-t)*t*t*b+t*t*t;
    return p=>{let low=0,high=1,t=p;for(let i=0;i<24;i++){if(bezier(x1,x2,t)<p)low=t;else high=t;t=(low+high)/2;}return bezier(y1,y2,t);};
  }
  /** Stops the send flight, removes the floating copy and shows the real bubble again. */
  function endFlight() {
    const run=flight;flight=null;
    if(!run)return;
    cancelAnimationFrame(run.raf);
    run.overlay?.remove();
    if(run.bubble){run.bubble.style.visibility='';run.bubble.style.opacity='';}
  }
  /** Draws one frame of the send flight: the view glides and the floating copy follows it. */
  function flightFrame(now) {
    const run=flight;
    if(!run)return;
    const row=users().find(candidate=>candidate.dataset.publicId===run.id);
    if(!row){endFlight();return;}
    const progress=Math.min(1,Math.max(0,(now-run.start)/run.duration)),eased=run.curve(progress);
    const first=target(row);reachable(first);
    // The target is measured on every frame so a keyboard resize or newly drawn rows re-aim the glide.
    const destination=target(row);
    scroller.scrollTop=run.from+(destination-run.from)*eased;
    if(run.overlay){
      const box=run.layer.getBoundingClientRect(),end=run.slot.getBoundingClientRect();
      const y=run.startRect.top+(end.top-run.startRect.top)*eased;
      // Keep the bubble's final horizontal position and size; only lift it up from the composer.
      run.ghost.style.transform=`translate(${end.left-box.left}px,${y-box.top}px)`;
      run.ghost.style.width=`${end.width}px`;
    }else if(run.bubble)run.bubble.style.opacity=String(eased);
    if(progress>=1){finishFlight(row);return;}
    run.raf=requestAnimationFrame(flightFrame);
  }
  /** Ends the flight on its last frame: the exact landing position, then the usual following resumes. */
  function finishFlight(row) {
    const run=flight;
    endFlight();
    if(row&&focusedId===run.id)land();
    changed();
  }
  /** Starts the send flight for a row; false when a setting, reduced motion or the layout forbids it. */
  function startFlight(row) {
    const anim=sendAnimation();
    if(anim.enabled===false||matchMedia('(prefers-reduced-motion: reduce)').matches)return false;
    const duration=px(anim.duration_ms,350);
    if(!(duration>0))return false;
    topSpace();
    const destination=target(row);
    reachable(destination);
    // A reader far above the newest message is moved near it at once, then sees only the last stretch glide.
    const glide=px(anim.max_glide_px,600);
    const before=scroller.scrollTop;
    if(glide>0&&Math.abs(destination-before)>glide)scroller.scrollTop=destination-Math.sign(destination-before)*glide;
    const bubble=row.querySelector('.bubble')||row;
    const field=composer?.querySelector('textarea,input,[contenteditable]')||composer;
    const startRect=field?.getBoundingClientRect?.();
    let overlay=null,ghost=null,host=null;
    if(startRect&&startRect.height>0&&typeof bubble.cloneNode==='function'&&document.createElement){
      host=layer||scroller.parentElement||null;
      if(host){
        if(getComputedStyle(host).position==='static')host.style.position='relative';
        overlay=document.createElement('div');
        overlay.setAttribute('aria-hidden','true');
        overlay.style.cssText='position:absolute;inset:0;pointer-events:none;overflow:hidden;z-index:20;';
        ghost=bubble.cloneNode(true);
        ghost.removeAttribute('id');
        ghost.setAttribute('inert','');
        Object.assign(ghost.style,{position:'absolute',left:'0',top:'0',margin:'0',pointerEvents:'none'});
        overlay.append(ghost);
        host.append(overlay);
        bubble.style.visibility='hidden';
      }
    }
    flight={id:row.dataset.publicId,start:performance.now(),duration,curve:curve(anim.easing),from:scroller.scrollTop,
      overlay,ghost,bubble,startRect,layer:host,slot:bubble,raf:0};
    flight.raf=requestAnimationFrame(flightFrame);
    return true;
  }
  /** Ends the animated snap and clears its fallback timer. */
  function finishSnap(){snapping=false;clearTimeout(snapFallback);snapFallback=0;}
  /** Marks reader scroll intent and cancels anchoring without changing tail following. */
  function intent(){endFlight();focusedId=null;clearTimeout(snapTimer);finishSnap();scroller.scrollTo({top:scroller.scrollTop,behavior:'instant'});intentUntil=performance.now()+setting('scroll_intent_ms',2000);}
  /** Cancels anchoring after reader input and holds a short intent window against recapture. */
  function release(){intent();following=false;}
  /** Lands the focused row while its hold window or active run remains valid. */
  function land(){if(!focusedId||config().enabled===false)return;if(flight)return;const row=users().find(row=>row.dataset.publicId===focusedId);if(!row)return;if(!active&&performance.now()>deadline){focusedId=null;return;}const top=target(row);reachable(top);scroller.scrollTop=top;landedAt=scroller.scrollTop;neighborhoodLanding=top;consumed.up.add(row.dataset.publicId);consumed.down.add(row.dataset.publicId);}
  /** Recomputes the landing or tail position on the next animation frame after layout changes. */
  // Sizes the spacer above the first message so it rests at the same anchor point a sent message lands on.
  function topSpace(){const style=getComputedStyle(inner),before=parseFloat(inner.style.getPropertyValue('--v3-anchor-top'))||0;const first=inner.firstElementChild;const offset=first?first.getBoundingClientRect().top-scroller.getBoundingClientRect().top+scroller.scrollTop-before:inner.getBoundingClientRect().top-scroller.getBoundingClientRect().top+scroller.scrollTop+(parseFloat(style.paddingTop)||0)+(parseFloat(style.rowGap)||0);const next=Math.max(0,Math.round(pad()-offset));if(next!==before)inner.style.setProperty('--v3-anchor-top',next+'px');}
  function changed(){cancelAnimationFrame(frame);frame=requestAnimationFrame(()=>{topSpace();if(focusedId)land();else if(following)scroller.scrollTop=scroller.scrollHeight;});}
  /** Focuses a user row for a bounded interval, or restores tail following if none is eligible. */
  function focus(row=users().at(-1), animate=false){if(!row||config().enabled===false){following=true;changed();return;}endFlight();focusedId=row.dataset.publicId;deadline=performance.now()+setting('focus_hold_ms',6000);following=false;if(animate&&startFlight(row))return;changed();}
  /** Clears focus, snap cooldowns, injected tail padding, and active-run state. */
  function reset(){release();neighborhoodLanding=null;consumed.up.clear();consumed.down.clear();inner.style.removeProperty('--v3-anchor-extra');following=true;active=false;intentUntil=0;}
  /** Rearms each directional snap only after reader movement crosses its own configured boundary. */
  function rearm() {
    const current=scroller.scrollTop,max=Math.max(0,scroller.scrollHeight-scroller.clientHeight);
    if(neighborhoodLanding!==null) {
      const offset=current-neighborhoodLanding;
      const direction=offset>=0?'up':'down';
      const distance=Math.max(directionSetting(direction,'snap_rearm_distance_px',100),directionSetting(direction,'snap_distance_px',20));
      if(Math.abs(offset)>=distance)neighborhoodLanding=null;
    }
    // Keep the rearm boundary outside the capture margin even with overlapping
    // settings, so leaving the landing by a few pixels never recaptures it.
    for(const row of users()) {
      const offset=current-Math.min(max,target(row));
      for(const direction of ['up','down']) {
        const distance=Math.max(directionSetting(direction,'snap_rearm_distance_px',100),directionSetting(direction,'snap_distance_px',20));
        // Each side must leave its own boundary. Crossing the opposite side
        // neither consumes nor rearms this direction's cooldown.
        if((direction==='up'?offset:-offset)>=distance)consumed[direction].delete(row.dataset.publicId);
      }
    }
  }
  /** Snaps to the nearest eligible row inside its directional threshold, respecting reduced motion. */
  function settle() {
    if(config().enabled===false||config().snap_enabled===false||snapping||neighborhoodLanding!==null)return;
    const current=scroller.scrollTop,max=Math.max(0,scroller.scrollHeight-scroller.clientHeight);
    // Resting at either end is the reader's choice, and the rubber band may still be settling there.
    if(current<=1.5||current>=max-1.5)return;
    let nearest=null;
    for(const row of users()) {
      const id=row.dataset.publicId;
      const top=Math.min(max,target(row)),distance=Math.abs(top-current);
      const direction=current>=top?'up':'down';
      if(consumed[direction].has(id)||config()[direction]?.snap_enabled===false)continue;
      if(distance<=directionSetting(direction,'snap_distance_px',20)&&(!nearest||distance<nearest.distance))nearest={top,distance,id,direction};
    }
    if(!nearest)return;
    neighborhoodLanding=nearest.top;
    consumed[nearest.direction].add(nearest.id);
    if(nearest.distance<=directionSetting(nearest.direction,'snap_tolerance_px',2))return;
    snapping=true;
    scroller.scrollTo({top:nearest.top,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});
    snapFallback=setTimeout(finishSnap,directionSetting(nearest.direction,'snap_complete_fallback_ms',1000));
  }
  for(const type of ['wheel','touchstart','pointerdown'])scroller.addEventListener(type,release,{passive:true,signal:abort.signal});
  scroller.addEventListener('keydown',event=>{
    if(event.defaultPrevented||event.isComposing||event.target.closest('input,textarea,select,[contenteditable]:not([contenteditable=false])'))return;
    if(event.key==='End'&&!event.shiftKey&&!event.altKey&&!event.metaKey){
      event.preventDefault();
      release();neighborhoodLanding=null;following=true;intentUntil=0;
      scroller.scrollTo({top:scroller.scrollHeight,behavior:'instant'});
    }else if(['ArrowUp','ArrowDown','PageUp','PageDown','Home','End',' '].includes(event.key))release();
  },{signal:abort.signal});
  // Any scroll away from the landed position (scrollbar drag, momentum, find-in-page) is the
  // reader's, so it ends the landing instead of being pulled back on the next tick.
  scroller.addEventListener('scroll',()=>{if(flight)return;if(focusedId&&!snapping&&landedAt!==null&&Math.abs(scroller.scrollTop-landedAt)>2){landedAt=null;release();}},{passive:true,signal:abort.signal});
  scroller.addEventListener('scroll',()=>{if(flight||snapping||performance.now()>intentUntil)return;rearm();following=scroller.scrollHeight-scroller.clientHeight-scroller.scrollTop<=setting('tail_follow_distance_px',12);clearTimeout(snapTimer);snapTimer=setTimeout(settle,px(config().snap_settle_ms,120));},{passive:true,signal:abort.signal});
  scroller.addEventListener('scrollend',finishSnap,{signal:abort.signal});
  // A scroller-only resize (mobile keyboard, browser chrome) keeps rows fixed under the
  // header, so the composer moves over the transcript; only content changes follow the tail.
  // A composer resize only refits the room under the last message (fitBottom), so a reader scrolled up stays put.
  const observer=new ResizeObserver(entries=>{if(entries.some(entry=>entry.target===composer))fitBottom();if(focusedId||entries.some(entry=>entry.target!==scroller&&entry.target!==composer))changed();});observer.observe(inner);observer.observe(header);observer.observe(scroller);
  if(composer&&composer!==scroller)observer.observe(composer);
  // Polling rechecks focused landings; land honors an active run or the original focus deadline.
  // Until when a user row that arrives counts as the one this composer just sent.
  let armedUntil=0;
  // The id of the user message last landed on, so the same message delivered again does not land twice.
  let lastPublished=null;
  const tick=setInterval(()=>{if(focusedId)land();},300);
  // Space below the last message, measured from the composer's top edge (chat-messages.json padding_bottom_px); null until set.
  let bottomGap=null;
  /** Keeps the room under the last message at the composer's height plus the gap; a reader at the end stays at the end, anyone else keeps their place. */
  function fitBottom(){
    if(bottomGap===null)return;
    const atEnd=!focusedId&&!flight&&scroller.scrollHeight-scroller.clientHeight-scroller.scrollTop<=setting('tail_follow_distance_px',12);
    const height=composer&&composer!==scroller?composer.offsetHeight:0;
    inner.style.paddingBottom=(height+bottomGap)+'px';
    if(atEnd)scroller.scrollTop=scroller.scrollHeight;
  }
  return {reset,focus,changed,intent,release,
    /** Sets the gap (px) between the last message and the composer's top edge and applies it now. */
    setBottomGap(px){bottomGap=px;fitBottom();},
    /** Marks that this composer just sent a message, so the next user row to arrive flies in (within 15 s). */
    armSend(){armedUntil=performance.now()+15000;},
    /** Lands on the user row that just arrived when this composer sent it or the reader is following the end; a message from elsewhere (another tab, the API, a delegation) leaves a reader scrolled up in place, as do a repeat delivery and a row not drawn. Only a row this composer just sent animates. */
    published(item){
      if(item.role!=='user'){changed();return;}
      if(item.id&&item.id===lastPublished){changed();return;}
      if(!(performance.now()<armedUntil)&&!following){changed();return;}
      const row=item.id?users().find(candidate=>candidate.dataset.publicId===item.id):users().at(-1);
      if(!row){changed();return;}
      lastPublished=item.id;
      const animate=performance.now()<armedUntil;armedUntil=0;focus(row,animate);
    },
    /** Tracks active run statuses and extends the current focus deadline while work is underway. */
    updateRuns(items){active=items.some(run=>['queued','running','waiting_approval','waiting_gate'].includes(run.status));if(active&&focusedId)deadline=performance.now()+setting('focus_hold_ms',6000);},
    /** Resets state and disconnects listeners, observers, timers, and queued animation frames. */
    destroy(){reset();abort.abort();observer.disconnect();clearInterval(tick);cancelAnimationFrame(frame);}};
}
