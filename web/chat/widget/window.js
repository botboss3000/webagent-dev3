// Connects the native chat surface, floating window, and launcher.
import {BUTTON_ICONS, artElement,avatarElement, drawIcon, fontFamily, followPointer, paintButton, pictureUrl, playNews, surfaceStyle} from './launcher-look.js';
// Purpose: Use fallback geometry whenever a configured or saved value is non-finite.
// null, '' and a missing value are unset (the config's own null): Number(null) is 0, which must not win.
/** How long a first open waits for the chat's look before showing anyway. */
export const LOOK_WAIT_MS=4000;
const finite=(v,d)=>v===null||v===undefined||v===''||typeof v==='boolean'?d:Number.isFinite(Number(v))?Number(v):d;
/** A configured size in px: `cfg[key]` itself, or that share (5 to 100) of `whole` when `cfg[key+'_unit']` is '%'. */
const sizeOf=(cfg,key,whole,fallback)=>{const value=finite(cfg[key],null);return value===null?fallback:cfg[key+'_unit']==='%'?Math.round(whole*Math.min(100,Math.max(5,value))/100):value};
/** Clamps widget dimensions and position to the viewport using profile min/default sizes; narrow viewports use the full width inside a wider margin and at most 80% of the height, so the page stays visible around it. */
export function clampGeometry(value,profile={},viewport={width:innerWidth,height:innerHeight}){
 const narrow=viewport.width<480;
 const cfg=profile.window||{}, margin=narrow?16:8, maxW=Math.max(1,viewport.width-margin*2),maxH=Math.max(1,narrow?Math.round(viewport.height*0.8):viewport.height-margin*2);
 const width=narrow?maxW:Math.min(maxW,Math.max(Math.min(maxW,finite(cfg.min_width,300)),finite(value.width,sizeOf(cfg,'width',viewport.width,440))));
 const height=Math.min(maxH,Math.max(Math.min(maxH,finite(cfg.min_height,320)),finite(value.height,sizeOf(cfg,'height',viewport.height,620))));
 return {width,height,x:narrow?margin:Math.max(margin,Math.min(viewport.width-width-margin,finite(value.x,viewport.width-width-20))),y:Math.max(margin,Math.min(viewport.height-height-margin,finite(value.y,viewport.height-height-20)))};
}
// Room of the page a covering side panel always leaves in view.
const PANEL_EDGE=48;
const OPEN_MOTIONS=['pop','rise','bounce','spin','unfold','stamp','blur','wipe'];
/** Whether the screen has room for a side panel; a phone (either way up) keeps the floating window. */
export const fitsPanel=()=>innerWidth>=600&&!(innerHeight<480&&matchMedia('(pointer: coarse)').matches);
/** Where a side panel sits: its side, its width (`own`, the one the visitor dragged, else the owner's) and whether it pushes the page over. It covers the page instead when the owner chose that, or when the owner's width would leave the page under panel.page_min_width px. */
export function panelBox(profile={},own=null,viewportWidth=innerWidth){
 const cfg=profile.panel||{},pageMin=finite(cfg.page_min_width,700),widest=Math.max(1,viewportWidth-PANEL_EDGE),min=Math.min(widest,finite(cfg.min_width,300));
 const set=Math.max(min,Math.min(widest,sizeOf(cfg,'width',viewportWidth,400))),pushes=cfg.make_room!=='over'&&viewportWidth-set>=pageMin;
 return {side:cfg.side==='left'?'left':'right',width:Math.round(Math.max(min,Math.min(pushes?viewportWidth-pageMin:widest,finite(own,set)))),pushes};
}
const ROOM_STYLES=['box-sizing','width','min-width','margin-left','margin-right'];
let pageBefore=null,roomNow='',roomTimer=0;
/** Narrows the whole page beside an open side panel (`room`: {side, width}); null puts it back as it was. The page's own styles can follow with `--webagent-panel-width` and `[data-webagent-panel]` on <html>, for what a narrower page does not move by itself (menus fixed to the screen edge, full-width banners). */
export function makeRoom(room){
 const page=document.documentElement,key=room?room.side+room.width:'';
 if(key===roomNow)return;
 roomNow=key;
 if(room){
  pageBefore??=ROOM_STYLES.map(name=>[name,page.style.getPropertyValue(name),page.style.getPropertyPriority(name)]);
  const set=(name,value)=>page.style.setProperty(name,value,'important'),px=room.width+'px';
  set('box-sizing','border-box');set('width',`calc(100% - ${px})`);set('min-width','0');
  set('margin-left',room.side==='left'?px:'0');set('margin-right',room.side==='left'?'0':px);
  page.style.setProperty('--webagent-panel-width',px);page.dataset.webagentPanel=room.side;
 }else{
  for(const [name,value,priority] of pageBefore||[])value?page.style.setProperty(name,value,priority):page.style.removeProperty(name);
  pageBefore=null;page.style.removeProperty('--webagent-panel-width');delete page.dataset.webagentPanel;
 }
 // Sliders, maps and charts measure themselves on a window resize, which a narrower page does not cause.
 clearTimeout(roomTimer);roomTimer=setTimeout(()=>window.dispatchEvent(new Event('resize')),150);
}
/** The chat's files with a close button at the end of the header's first row, unless its header has one: a side panel always shows one. */
export function withPanelClose(files){
 const header=files?.['chat-header.json'],rows=header?.rows;
 if(!Array.isArray(rows)||rows.some(row=>['left','center','right'].some(cell=>row?.[cell]?.includes('window-close'))))return files;
 const [first={},...rest]=rows;
 return {...files,'chat-header.json':{...header,rows:[{...first,right:[...(first.right||[]),'window-close']},...rest]}};
}
/** Applies window.radius (px) and window.background (CSS colour) to the shell; invalid or unset values keep the stylesheet defaults. */
export function applyWindowStyle(shell,profile={}){
 const cfg=profile.window||{},unset=cfg.radius===null||cfg.radius===undefined||cfg.radius==='',radius=Number(cfg.radius),background=typeof cfg.background==='string'?cfg.background.trim():'';
 // A chat card's own corners (action look) win over window.radius.
 if(shell.dataset?.look!=='true')shell.style.borderRadius=!unset&&Number.isFinite(radius)?Math.max(0,Math.min(64,radius))+'px':'';
 const colour=background&&globalThis.CSS?.supports?.('color',background)?background:'';
 for(const token of ['--bg-1','--bg-elev'])colour?shell.style.setProperty(token,colour):shell.style.removeProperty(token);
}
/** Wraps the chat panel in a movable, resizable window with open/minimize/close/dock states. The visitor's own geometry is restored and saved under storageKey, viewport changes reclamp it, and destroy removes listeners and shell nodes. With sidePanel the same shell is drawn as a full-height panel at the edge of the page wherever the screen has room (fitsPanel, panelBox); onLayout hears {open, panel, side, width, pushes} on each change, so the caller can make room on the page. The optional synchronous feedback callback is registered on the shell; destroy releases that registration. */
export function createFloatingChat({panel,profile={},storageKey='webagent.widget.geometry',onMinimize=()=>{},onClose=()=>{},onDock=()=>{},onLayout=()=>{},sidePanel=false,embedded=false,container=document.body,feedback}){
 const anchor=document.createComment('chat dock position');panel.before(anchor);
 const shell=document.createElement('section');shell.className='wa-chat-window';shell.hidden=true;shell.setAttribute('aria-label','Chat window');
 // No bar of its own: the chat header carries move, minimize and close (its window buttons, or its
 // right-click session menu), sent here as chat:window events.
 const disposeFeedback=mountControlFeedback(shell,{vibrate:feedback});shell.tabIndex=-1;
 const content=document.createElement('div');content.className='wa-chat-window-content';shell.append(content);container.append(shell);
 // Reparenting a live iframe reloads its document and loses in-memory authentication.
 if(embedded)content.append(panel);
 let mode='closed',geometry={},savedFocus=null,disposed=false,extra=0;
 // `sized` and `panelWidth` are set only by the visitor's own resizing, so the owner's sizes apply until then.
 let sized=false,panelWidth=null,look=null,reported='';
 const handles={},asPanel=()=>sidePanel&&fitsPanel();
 // The first open stays invisible until the chat reports its card look (corners, shadow), so the
 // window never shows the default design first; LOOK_WAIT_MS bounds the wait if no look comes.
 let looked=false,lookTimer=0;
 const reveal=()=>{looked=true;clearTimeout(lookTimer);shell.style.visibility='';arrive()};
 // How the window arrives (window.open_motion), from the corner the button sits in; a side panel and a hidden first open do not move.
 const arrive=()=>{const motion=profile.window?.open_motion;delete shell.dataset.motion;if(shell.hidden||shell.style.visibility==='hidden'||shell.dataset.panel||!OPEN_MOTIONS.includes(motion))return;
  const place=String(profile.launcher?.position||'');shell.style.transformOrigin=(place.endsWith('left')?'left ':'right ')+(place.startsWith('top')?'top':'bottom');void shell.offsetWidth;shell.dataset.motion=motion};
 shell.addEventListener('animationend',event=>{if(event.target===shell)delete shell.dataset.motion});
 try{const saved=JSON.parse(localStorage.getItem(storageKey)||'{}');if(saved&&typeof saved==='object'){sized=saved.sized===true;panelWidth=finite(saved.panel_width,null);geometry={x:saved.x,y:saved.y,...(sized?{width:saved.width,height:saved.height}:{})}}}catch{}
 if(!Number.isFinite(geometry.x)&&profile.launcher?.position?.endsWith('left'))geometry.x=20;
 if(!Number.isFinite(geometry.y)&&profile.launcher?.position?.startsWith('top'))geometry.y=20;
 // Purpose: Store current window geometry while ignoring unavailable browser storage.
 const save=()=>{try{localStorage.setItem(storageKey,JSON.stringify({...geometry,...(sized?{sized}:{}),...(panelWidth===null?{}:{panel_width:panelWidth})}))}catch{}};
 // Purpose: Clamp to profile and viewport bounds before applying and persisting geometry.
 // A reader pane widens the window leftward while it is open, when the viewport has room; the saved geometry keeps the chat's own size.
 // Only the person's own moves and resizes commit a size; a viewport change (a phone keyboard
 // opening, or the shell reapplying the profile as it does) only fits the drawn window, so the
 // chosen size returns when the viewport grows back.
 // The visible area is the visual viewport: an iPhone keyboard shrinks only that, and scrolls it
 // (offsetTop) under the fixed window. A pinch-zoom (scale not 1) keeps the layout viewport.
 const visible=()=>{const v=globalThis.visualViewport;return v&&Math.abs(v.scale-1)<0.01?{width:innerWidth,height:Math.min(innerHeight,v.height),top:v.offsetTop}:{width:innerWidth,height:innerHeight,top:0}};
 const layout=(commit=true)=>{const view=visible(),box=asPanel()?panelBox(profile,panelWidth):null;
  drawPanel(box,view);
  if(box){if(commit){if(panelWidth!==null)panelWidth=box.width;save()}report(box);return}
  const fitted=clampGeometry(geometry,profile,view);if(commit){geometry=sized?fitted:{x:fitted.x,y:fitted.y};save()}const roomy=fitted.width+extra<=innerWidth-16,shown=extra&&roomy?clampGeometry({...fitted,width:fitted.width+extra,x:fitted.x-extra},profile,view):fitted;Object.assign(shell.style,{left:shown.x+'px',right:'auto',top:shown.y+view.top+'px',width:shown.width+'px',height:shown.height+'px'});report(null)};
 const fit=()=>layout(false);
 // Draws the shell as a side panel (box) or marks it a floating window again (null). The panel's inner edge is its divider: the mouse, a finger or the arrow keys move it.
 function drawPanel(box,view){
  const was=shell.dataset.panel;
  if(box){shell.dataset.panel=box.side;shell.dataset.room=box.pushes?'push':'over';Object.assign(shell.style,{left:box.side==='left'?'0':'auto',right:box.side==='left'?'auto':'0',top:view.top+'px',width:box.width+'px',height:view.height+'px'})}
  else if(was){delete shell.dataset.panel;delete shell.dataset.room}
  if(!box&&!was)return;
  paintLook();
  for(const edge of ['e','w']){const h=handles[edge],on=box&&edge===(box.side==='left'?'e':'w');
   if(!h)continue;
   if(on)for(const [name,value] of [['role','separator'],['tabindex','0'],['aria-orientation','vertical'],['aria-label','Resize chat panel'],['aria-valuenow',box.width]])h.setAttribute(name,value);
   else for(const name of ['role','tabindex','aria-orientation','aria-label','aria-valuenow'])h.removeAttribute(name);
   if(on)h.removeAttribute('aria-hidden');else h.setAttribute('aria-hidden','true')}
 }
 const report=box=>{const state={open:mode==='open',panel:Boolean(box),...box},key=JSON.stringify(state);if(key!==reported){reported=key;onLayout(state)}};
 // The chat card's corners and outer shadow, or without a usable look the profile's; a side panel is square and flat.
 function paintLook(){
  const inPanel=Boolean(shell.dataset.panel),ok=!inPanel&&look?.ok===true;
  if(look)shell.dataset.look=String(ok);
  if(ok){shell.style.borderRadius=look.radius;shell.style.boxShadow=look.shadow;return}
  applyWindowStyle(shell,profile);shell.style.boxShadow='';if(inPanel)shell.style.borderRadius='';
 }
 // Window lifecycle API preserves focus and restores the panel at its dock anchor.
 /** Methods: open displays and focuses the window; minimize/close hide it and restore prior focus; dock restores the panel; setProfile reclamps; setExtraWidth widens it for a side pane (0 restores; a side panel never widens); isOpen/isPanel/pushes/state expose how it stands; destroy removes the window. */
 const api={open({focus=true}={}){if(disposed)return;if(mode!=='open')savedFocus=document.activeElement;if(panel.parentNode!==content)content.append(panel);const opening=shell.hidden;shell.hidden=false;mode='open';fit();if(opening)arrive();if(!looked&&!asPanel()){shell.style.visibility='hidden';clearTimeout(lookTimer);lookTimer=setTimeout(reveal,LOOK_WAIT_MS)}if(focus)shell.focus({preventScroll:true})},
 minimize(){if(asPanel())return api.close();shell.hidden=true;mode='minimized';fit();onMinimize();savedFocus?.focus?.({preventScroll:true})},
 close(){shell.hidden=true;mode='closed';fit();onClose();savedFocus?.focus?.({preventScroll:true})},
 dock(){anchor.parentNode?.insertBefore(panel,anchor.nextSibling);shell.hidden=true;mode='docked';fit();onDock()},
 setProfile(next){profile=next||{};shell.dataset.resizable=String(profile.window?.resizable!==false);applyWindowStyle(shell,profile);fit()},
 setExtraWidth(px){extra=Math.max(0,Math.min(640,Math.round(Number(px))||0));fit()},
 isOpen(){return mode==='open'},isPanel(){return asPanel()},pushes(){return asPanel()&&panelBox(profile,panelWidth).pushes},get state(){return mode},
 destroy(){if(disposed)return;disposeFeedback();api.dock();disposed=true;window.removeEventListener('resize',fit);globalThis.visualViewport?.removeEventListener('resize',fit);globalThis.visualViewport?.removeEventListener('scroll',fit);shell.remove();anchor.remove()}};
 // The chat header's window buttons and menu rows (chat/controls/window) arrive as chat:window
 // events, from the panel here or forwarded by a website's loader.
 let moveStart=null;
 api.handle=(detail={})=>{const action=detail.action;
  // The chat card's corners and outer shadow (appearance.js announceLook): the window clips to the
  // card's corners and casts its shadow; without a usable look the stylesheet defaults stay.
  if(action==='look'){const radius=String(detail.radius||''),shadow=String(detail.shadow||'');look={ok:/^\d+(\.\d+)?px( \d+(\.\d+)?px){0,3}$/.test(radius),radius,shadow:shadow&&globalThis.CSS?.supports?.('box-shadow',shadow)?shadow:''};paintLook();
   // Shown on the next frame, once the card and the window have both painted their look.
   if(!looked)requestAnimationFrame(()=>requestAnimationFrame(reveal));return}
  if(action==='zones'){setZones(detail.rects);return}
  if(action==='move-mode'){if(profile.window?.movable!==false&&!asPanel())moveMode();return}
  if(action==='minimize')api.minimize();else if(action==='close')api.close();else if(action==='dock'&&!embedded)api.dock();
  else if(action==='move'&&profile.window?.movable!==false&&!asPanel()){
   if(detail.phase==='start')moveStart=clampGeometry(geometry,profile,visible());
   else if(detail.phase==='move'&&moveStart){const dx=Number(detail.dx)||0,dy=Number(detail.dy)||0;geometry={...moveStart,x:moveStart.x+dx,y:moveStart.y+dy};layout()}
   else moveStart=null}};
 content.addEventListener('chat:window',e=>{e.stopPropagation();api.handle(e.detail)});
 // Move mode (the header menu's Move window): a sheet over the whole page, on this page, so the
 // pointer never reports from inside a moving frame. The window follows the pointer, or the arrow
 // keys, until a click, Enter or Escape places it.
 function moveMode(){
  const sheet=document.createElement('div');sheet.className='wa-chat-move-sheet';sheet.tabIndex=-1;sheet.setAttribute('aria-label','Moving chat window: arrow keys move it, Enter or Escape places it');
  container.append(sheet);sheet.focus({preventScroll:true});
  const start=clampGeometry(geometry,profile,visible());geometry={...start};let origin=null,frame=0,kx=0,ky=0;
  const draw=()=>{if(!frame)frame=requestAnimationFrame(()=>{frame=0;fit()})};
  sheet.addEventListener('pointermove',e=>{origin??={x:e.clientX,y:e.clientY};geometry={...start,x:start.x+kx+e.clientX-origin.x,y:start.y+ky+e.clientY-origin.y};draw()});
  const done=()=>{cancelAnimationFrame(frame);layout();sheet.remove()};
  sheet.addEventListener('pointerdown',e=>{e.preventDefault();done()});
  sheet.addEventListener('keydown',e=>{const keys={ArrowLeft:[-10,0],ArrowRight:[10,0],ArrowUp:[0,-10],ArrowDown:[0,10]};
   if(keys[e.key]){e.preventDefault();kx+=keys[e.key][0];ky+=keys[e.key][1];geometry={...geometry,x:geometry.x+keys[e.key][0],y:geometry.y+keys[e.key][1]};draw()}
   else if(e.key==='Enter'||e.key==='Escape'){e.preventDefault();done()}});
 }
 // Drag areas: a chat inside an iframe (a website's embed) reports where its grip buttons are
 // (`zones`, iframe pixels), and the window lays invisible areas over them, so a drag runs on
 // this page like any window drag instead of through messages from a frame that is moving.
 let zones=[];
 function setZones(rects){for(const z of zones)z.remove();zones=[];
  for(const r of (Array.isArray(rects)?rects:[]).slice(0,8)){const [x,y,w,h]=[r?.x,r?.y,r?.w,r?.h].map(Number);if(![x,y,w,h].every(Number.isFinite)||w<=0||h<=0)continue;
   const z=document.createElement('div');z.className='wa-chat-drag-zone';z.title='Move chat window';z.setAttribute('aria-hidden','true');
   Object.assign(z.style,{left:x+'px',top:y+'px',width:w+'px',height:h+'px'});content.append(z);gesture(z,null);zones.push(z)}}
 // Purpose: Bind pointer resize gestures; layout clamps and persists resulting geometry.
 // edge null moves the window (a drag area); an edge resizes it.
 function gesture(el,edge){el.addEventListener('pointerdown',e=>{
  if(e.button!==0)return;
  const box=asPanel()?panelBox(profile,panelWidth):null;
  if(edge?profile.window?.resizable===false:box||profile.window?.movable===false)return;
  e.preventDefault();el.setPointerCapture(e.pointerId);const start=clampGeometry(geometry,profile,visible()),x=e.clientX,y=e.clientY;
   // Purpose: Update geometry from pointer movement or resize delta while preserving the drag start.
  const move=ev=>{const dx=ev.clientX-x,dy=ev.clientY-y;
   if(box)panelWidth=box.width+(box.side==='left'?dx:-dx);
   else{geometry={...start};
    if(!edge){geometry.x+=dx;geometry.y+=dy}else{sized=true;
     if(edge.includes('e'))geometry.width+=dx;if(edge.includes('s'))geometry.height+=dy;
     if(edge.includes('w')){geometry.width-=dx;geometry.x+=dx}if(edge.includes('n')){geometry.height-=dy;geometry.y+=dy}}}
   // One draw per frame, and the size is saved once at the end: drawing and saving on every
   // pointer event left the window trailing a fast mouse.
   if(!frame)frame=requestAnimationFrame(()=>{frame=0;fit()})};
  // Purpose: Detach gesture listeners after pointer release or cancellation.
  let frame=0;
  // A framed chat would take the pointer once a drag moves inward over it.
  panel.style.pointerEvents='none';
  const end=()=>{cancelAnimationFrame(frame);frame=0;panel.style.pointerEvents='';layout();el.removeEventListener('pointermove',move);el.removeEventListener('pointerup',end);el.removeEventListener('pointercancel',end)};
  el.addEventListener('pointermove',move);el.addEventListener('pointerup',end);el.addEventListener('pointercancel',end);
 })}
 for(const edge of ['n','s','e','w','ne','nw','se','sw']){const h=document.createElement('div');h.className='wa-chat-resize wa-chat-resize-'+edge;h.setAttribute('aria-hidden','true');shell.append(h);gesture(h,edge);handles[edge]=h;
  h.addEventListener('keydown',e=>{const box=asPanel()?panelBox(profile,panelWidth):null,step={ArrowLeft:-16,ArrowRight:16}[e.key];if(!box||!step)return;e.preventDefault();panelWidth=box.width+(box.side==='left'?step:-step);layout()})}
 window.addEventListener('resize',fit);globalThis.visualViewport?.addEventListener('resize',fit);globalThis.visualViewport?.addEventListener('scroll',fit);api.setProfile(profile);return api;
}
/** The shell of a chat that fills a box in the website's own page (data-target): always open, without a launcher, moving, resizing or closing. It answers the same calls as createFloatingChat, so the loader drives both alike; open() with focus brings the box into view. */
export function createInlineChat({panel,profile={},container,feedback}){
 const shell=document.createElement('section');shell.className='wa-chat-window';shell.dataset.inline='';shell.tabIndex=-1;shell.setAttribute('aria-label','Chat');
 const disposeFeedback=mountControlFeedback(shell,{vibrate:feedback});
 const content=document.createElement('div');content.className='wa-chat-window-content';content.append(panel);shell.append(content);
 // Invisible until the chat reports its card's corners, like a floating window's first open; its place on the page is kept.
 shell.style.visibility='hidden';container.append(shell);
 const reveal=()=>{clearTimeout(timer);shell.style.visibility=''},timer=setTimeout(reveal,LOOK_WAIT_MS),still=()=>{};
 const api={open({focus=true}={}){if(!focus)return;reveal();shell.scrollIntoView({block:'nearest',behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'auto':'smooth'});shell.focus({preventScroll:true})},
 minimize:still,close:still,setExtraWidth:still,isOpen:()=>true,isPanel:()=>false,pushes:()=>false,
 setProfile(next){profile=next||{};applyWindowStyle(shell,profile)},
 handle(detail={}){if(detail.action!=='look')return;const radius=String(detail.radius||''),ok=/^\d+(\.\d+)?px( \d+(\.\d+)?px){0,3}$/.test(radius);shell.dataset.look=String(ok);if(ok)shell.style.borderRadius=radius;else applyWindowStyle(shell,profile);requestAnimationFrame(()=>requestAnimationFrame(reveal))},
 destroy(){clearTimeout(timer);disposeFeedback();shell.remove()}};
 api.setProfile(profile);return api;
}
// Page triggers (docs/widget-triggers.md), used by the website loader (embed/loader.js); the app's
// own corner chat (shell/site-chat.js) does not watch the page.

/** Watches the page for trigger events and calls onEvent(event, data) for each. Elements the site
 * tags: data-wa-trigger="event" fires on click, data-wa-view="event" once per element when at least
 * half of it stays in view for data-wa-view-seconds (default 2); their other data-wa-* attributes
 * are the data (data-wa-sku -> sku). The owner's no-code rules (a rule's `match`): click, view,
 * load (again on every address change, for single-page apps) and data-layer events, with the
 * element's text, the page path and title, or the entry's plain fields as data. The rules keep
 * only the fields they declare. Nothing inside `exclude` counts. Returns {destroy}. */
export function watchPage({rules=[],onEvent,exclude=null}){
 const fire=(event,data)=>{try{onEvent(event,data)}catch{}};
 const inside=element=>!!exclude&&exclude.contains(element);
 const cleanups=[];
 const tagData=element=>{const data={};for(const [key,value] of Object.entries(element.dataset)){if(key.startsWith('wa')&&key.length>2&&!['waTrigger','waView','waViewSeconds'].includes(key)){const name=key[2].toLowerCase()+key.slice(3);data[name.replace(/[A-Z]/g,c=>'_'+c.toLowerCase())]=value}}return data};
 const pageData=element=>({text:(element?.innerText||element?.textContent||'').trim().slice(0,500),url:location.pathname+location.search,title:document.title.slice(0,200)});
 // The page address a rule reads: path, query and hash (hash routers such as our own app keep the page there).
const here=()=>location.pathname+location.search+location.hash;
const urlMatches=match=>!match.url||here().includes(match.url);
 const plainFields=object=>{const out={};for(const [key,value] of Object.entries(object||{}))if(['string','number','boolean'].includes(typeof value))out[key]=value;return out};
 function elementMatches(element,match){
  if(!element||inside(element))return null;
  let found=element;
  if(match.selector){try{found=element.closest(match.selector)}catch{return null}if(!found)return null}
  if(match.text&&!(found.innerText||found.textContent||'').toLowerCase().includes(match.text.toLowerCase()))return null;
  return found;
 }
 const matched=(Array.isArray(rules)?rules:[]).filter(rule=>rule?.match&&typeof rule.event==='string');
 const of=on=>matched.filter(rule=>rule.match.on===on);
 const clicks=of('click'),views=of('view').filter(rule=>rule.match.selector),loads=of('load'),layer=of('datalayer');
 const onClick=event=>{
  const tagged=event.target?.closest?.('[data-wa-trigger]');
  if(tagged&&!inside(tagged))fire(tagged.dataset.waTrigger,tagData(tagged));
  for(const rule of clicks){if(!urlMatches(rule.match))continue;const found=elementMatches(event.target,rule.match);if(found)fire(rule.event,pageData(found))}
 };
 document.addEventListener('click',onClick,true);cleanups.push(()=>document.removeEventListener('click',onClick,true));
 // In view: tagged elements and view rules share one observer; each element remembers what it fires.
 const timers=new WeakMap(),done=new WeakMap();
 const viewer='IntersectionObserver' in window?new IntersectionObserver(entries=>{for(const entry of entries){const element=entry.target;clearTimeout(timers.get(element));
  if(entry.intersectionRatio<0.5)continue;
  const fired=done.get(element)||new Set();done.set(element,fired);
  const pending=[...(element.dataset.waView&&!fired.has('tag')?[{key:'tag',seconds:Number(element.dataset.waViewSeconds)||2}]:[]),
   ...(element.__waRules||[]).filter(rule=>!fired.has(rule))].map(item=>item.key?item:{key:item,seconds:item.match.seconds??2});
  if(!pending.length)continue;
  timers.set(element,setTimeout(()=>{for(const item of pending){
   if(item.key==='tag'){fired.add('tag');fire(element.dataset.waView,tagData(element));continue}
   const rule=item.key;if(!urlMatches(rule.match)||!elementMatches(element,{text:rule.match.text}))continue;fired.add(rule);fire(rule.event,pageData(element))}},
   Math.min(600,Math.max(0,...pending.map(item=>item.seconds)))*1000))}},{threshold:[0,0.5]}):null;
 // Load rules fire for the first address and for each new one a single-page app moves to.
 let shownUrl=null;
 const checkUrl=()=>{const now=here();if(now===shownUrl)return;shownUrl=now;for(const rule of loads)if(urlMatches(rule.match))fire(rule.event,pageData(document.body))};
 const scan=()=>{
  checkUrl();
  if(!viewer)return;
  for(const element of document.querySelectorAll('[data-wa-view]'))if(!inside(element))viewer.observe(element);
  for(const rule of views){let nodes=[];try{nodes=document.querySelectorAll(rule.match.selector)}catch{continue}
   for(const node of nodes){if(inside(node))continue;node.__waRules=node.__waRules||[];if(!node.__waRules.includes(rule)){node.__waRules.push(rule);viewer.observe(node)}}}
 };
 scan();
 let queued=false;
 const changes=new MutationObserver(()=>{if(queued)return;queued=true;requestAnimationFrame(()=>{queued=false;scan()})});
 changes.observe(document.body,{childList:true,subtree:true});
 window.addEventListener('popstate',checkUrl);window.addEventListener('hashchange',checkUrl);
 cleanups.push(()=>{changes.disconnect();viewer?.disconnect();window.removeEventListener('popstate',checkUrl);window.removeEventListener('hashchange',checkUrl)});
 if(layer.length){
  // Google Tag Manager style: window.dataLayer is an array of objects with an `event` name.
  const dataLayer=window.dataLayer=Array.isArray(window.dataLayer)?window.dataLayer:[];
  const look=entry=>{if(!entry||typeof entry!=='object'||typeof entry.event!=='string')return;for(const rule of layer){if(rule.match.datalayer_event!==entry.event||!urlMatches(rule.match))continue;
   const item=Array.isArray(entry.ecommerce?.items)?entry.ecommerce.items[0]:null;fire(rule.event,{...plainFields(entry.ecommerce),...plainFields(item),...plainFields(entry)})}};
  const push=dataLayer.push;
  dataLayer.push=(...entries)=>{const result=push.apply(dataLayer,entries);for(const entry of entries)try{look(entry)}catch{}return result};
  cleanups.push(()=>{dataLayer.push=push});
 }
 return {destroy(){for(const cleanup of cleanups.splice(0))cleanup()}};
}

/** The bubbles by a closed launcher: up to three suggestions ({id, text}), and a finished run's
 * note on top, with the launcher ringed in its flag's colour (data-flag). Text only, never markup.
 * onUse(item) and onDismiss(item) answer a suggestion; onNote(sessionId) answers the note, and
 * onNoteDismiss() its cross. */
export function createLauncherBubbles(launcher,{onUse=()=>{},onDismiss=()=>{},onNote=()=>{},onNoteDismiss=()=>{}}={}){
 const bubbles=document.createElement('div');bubbles.className='wa-suggest-bubbles';bubbles.hidden=true;launcher.element.append(bubbles);
 let items=[],attention=null;
 const bubble=(text,onText,onClose,closeLabel,flag)=>{
  const element=document.createElement('div');element.className='wa-suggest-bubble'+(flag?' wa-attention-bubble':'');if(flag)element.dataset.flag=flag;
  const use=document.createElement('button');use.type='button';use.className='wa-suggest-text';use.textContent=text;use.addEventListener('click',onText);
  const dismiss=document.createElement('button');dismiss.type='button';dismiss.className='wa-suggest-dismiss';dismiss.textContent='×';dismiss.setAttribute('aria-label',closeLabel);dismiss.addEventListener('click',onClose);
  const look=launcher.bubble;Object.assign(element.style,surfaceStyle(look?.surface),{fontFamily:fontFamily(look?.font)});
  element.append(use,dismiss);return element;
 };
 function paint(){
  if(attention)launcher.element.dataset.flag=attention.flag;else delete launcher.element.dataset.flag;
  const note=attention?.note?bubble(attention.note,()=>onNote(attention?.session||''),()=>{api.clearAttention();onNoteDismiss()},'Dismiss',attention.flag):null;
  bubbles.replaceChildren(...(note?[note]:[]),...items.slice(0,note?2:3).map(item=>bubble(item.text,()=>onUse(item),()=>onDismiss(item),'Dismiss suggestion')));
  bubbles.hidden=!bubbles.children.length;launcher.setCount?.(bubbles.children.length);
 }
 const api={
  setItems(next){items=Array.isArray(next)?next.filter(item=>typeof item?.id==='string'&&typeof item?.text==='string').slice(0,3):[];paint()},
  /** A run's flag (a-z and _) and note; anything else is ignored. */
  setAttention(data){const flag=typeof data?.flag==='string'&&/^[a-z_]{1,32}$/.test(data.flag)?data.flag:'';if(!flag)return;
   attention={flag,note:typeof data.note==='string'?data.note.slice(0,200):'',session:typeof data.session_id==='string'?data.session_id:''};paint()},
  clearAttention(){attention=null;paint()},
 };
 return api;
}
/** Paints launcher.image {src, fit, position, tile_px} behind the launcher's icon, or clears it. The same
 * links and words as a surface's image (components/appearance/appearance.js imageStyles). */
function paintLauncherImage(button,image){
 const src=pictureUrl(image?.src),tile=image?.fit==='tile';
 Object.assign(button.style,src?{backgroundImage:`url("${src}")`,backgroundSize:tile?(Number(image.tile_px)?Number(image.tile_px)+'px auto':'auto'):image.fit==='contain'?'contain':image.fit==='stretch'?'100% 100%':'cover',backgroundPosition:/^[a-z]+(-[a-z]+)?$/.test(image.position||'')?image.position.replace('-',' '):tile?'top left':'center',backgroundRepeat:tile?'repeat':'no-repeat',backgroundOrigin:'border-box'}
  :{backgroundImage:'',backgroundSize:'',backgroundPosition:'',backgroundRepeat:'',backgroundOrigin:''});
}
/** Builds the launcher, draft input, and corner actions. `agent` {name, avatar_color, avatar_image} is who the "avatar" icon shows. Without `onSend` (on a website, whose code could fill in and send the draft) a pill opens the chat instead of a draft input. Draft text is kept in localStorage until a successful send; callbacks own chat actions, and the feature controller handles pickup, drag, focus, and teardown. The optional synchronous feedback callback covers launcher/corner actions and is disposed by destroy. */
export function createChatLauncher({profile={},agent=null,onOpen=()=>{},onSend=null,onAction=async()=>{throw Error('Unknown launcher action')},onPickup=()=>{},storageKey='webagent.widget.draft',feedback}){
 const element=document.createElement('div');element.className='wa-chat-launcher';
 const button=document.createElement('button'),disposeFeedback=mountControlFeedback(element,{vibrate:feedback});button.type='button';button.className='wa-launcher-main';
 const form=document.createElement('form');form.hidden=true;
 const input=document.createElement('input');input.type='text';input.setAttribute('aria-label','Chat message');
 const send=document.createElement('button');send.type='submit';send.textContent='Send';
 const error=document.createElement('span');error.className='wa-chat-launcher-error';error.setAttribute('role','status');
 form.append(input,send);element.append(button,form,error);let state='closed',busy=false;
 try{input.value=localStorage.getItem(storageKey)||''}catch{}
 input.addEventListener('input',()=>{try{localStorage.setItem(storageKey,input.value)}catch{}});
 let features;
 button.addEventListener('click',e=>{if(!features.beforeOpen(e))return;if(onSend&&state!=='minimized'&&profile.launcher?.mode==='pill'){form.hidden=!form.hidden;if(!form.hidden)input.focus()}else onOpen()});
 form.addEventListener('submit',async e=>{e.preventDefault();if(busy||!input.value.trim())return;busy=true;send.disabled=true;error.textContent='';
 try{await onSend(input.value);input.value='';try{localStorage.removeItem(storageKey)}catch{};onOpen()}catch(e){error.textContent=e.message||'Unable to send. Please try again.'}finally{busy=false;send.disabled=false}});
 /** Methods: show renders open/minimized state, hide closes visibility, setProfile rebuilds configured launcher UI (hidden stays hidden), and destroy removes its feature listeners and element. */
 // The same button whether the chat was closed or minimized: its picture layers, else its icon, then the label a pill has.
 function draw(){
  const look=profile.launcher||{},pill=look.mode==='pill'||look.shape==='pill',art=artElement(look.art);button.replaceChildren();
  if(art)button.append(art);
  else if(look.icon==='avatar'&&agent)button.append(avatarElement(agent));
  else if(look.icon!=='none'){
   const icon=document.createElementNS('http://www.w3.org/2000/svg','svg');for(const [name,value] of Object.entries({viewBox:'0 0 24 24',fill:'none',stroke:'currentColor','stroke-width':'2','aria-hidden':'true'}))icon.setAttribute(name,value);
   const robot=!BUTTON_ICONS.includes(look.icon);if(robot)icon.classList.add('wla-bot-svg');else for(const name of ['stroke-linecap','stroke-linejoin'])icon.setAttribute(name,'round');
   icon.innerHTML=robot?'<g class="wla-antenna" style="transform-origin:12px 8px"><path d="M12 8V4H8"/></g><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2M20 14h2"/><g class="wla-eye-blink" style="transform-origin:9px 14px"><path d="M9 13v2"/></g><g class="wla-eye-blink" style="transform-origin:15px 14px"><path d="M15 13v2"/></g>':look.icon==='message-circle'?'<path d="M21 11.5a8.5 8.5 0 0 1-8.5 8.5 8.4 8.4 0 0 1-3.8-.9L3 21l1.9-5.7A8.5 8.5 0 1 1 21 11.5Z"/>':'';
   if(!robot)drawIcon(icon,look.icon).catch(()=>{});
   button.append(icon);
  }
  if(pill){const label=document.createElement('span');label.className='wa-launcher-label';label.textContent=look.label||'Chat';button.append(label)}
  button.append(badge);name();button.title=look.label||'Chat';features?.decorate();
 }
 const name=()=>button.setAttribute('aria-label',(state==='minimized'?'Restore chat':profile.launcher?.aria_label||'Open chat')+(count?`, ${count} new`:''));
 let count=0;const badge=document.createElement('span');badge.className='wa-launcher-badge';badge.setAttribute('aria-hidden','true');badge.hidden=true;
 const follower=followPointer(button,()=>matchMedia('(prefers-reduced-motion: reduce)').matches||element.classList.contains('dragging'));
 const api={element,show(next='closed'){state=next;element.dataset.state=state;element.hidden=false;draw()},hide(){element.hidden=true;features.dismiss()},setProfile(next){profile=next||{};element.dataset.shape=profile.launcher?.shape||'circle';element.dataset.mode=profile.launcher?.mode||'button';element.dataset.position=({left:'bottom-left',right:'bottom-right'})[profile.launcher?.position]||profile.launcher?.position||'bottom-right';element.style.setProperty('--launcher-accent',profile.launcher?.accent||'var(--brand,#a78bfa)');paintButton(element,button,profile.launcher);paintLauncherImage(button,profile.launcher?.image);Object.assign(badge.style,surfaceStyle(profile.launcher?.badge?.surface));features?.rebuild(profile);input.placeholder=profile.launcher?.placeholder||'Type a message';const hidden=element.hidden;api.show(state);element.hidden=hidden},
 /** How many messages wait (the bubbles by the closed button): shown on its badge, and a rise plays the pictures' reaction. */
 setCount(next){const more=next>count;count=next;badge.textContent=next>9?'9+':String(next||'');badge.hidden=!next||profile.launcher?.badge?.enabled===false;name();if(more)playNews(button)},
 /** The look of the bubbles by the button, for createLauncherBubbles. */
 get bubble(){return profile.launcher?.bubble},
 destroy(){disposeFeedback();follower.stop();features.destroy();element.remove()}};
 features=wireLauncherFeatures({element,button,profile,onAction,onPickup,error,storageKey});api.setProfile(profile);return api;
}

// V2 launcher interaction port. Page samples remain ordinary untrusted message context.
/** Owns launcher corner actions, pickup, hover, drag, and animation listeners. Picked page content is forwarded as untrusted context. */
function wireLauncherFeatures({element,button,profile,onAction,onPickup,error,storageKey}){
 const menu=document.createElement('div');menu.className='wa-launcher-corners';menu.hidden=true;element.append(menu);
 const dot=document.createElement('span');dot.className='wa-pickup-dot';button.append(dot);
 let config=profile,showTimer,hideTimer,drag=null,dragged=false,lastPointerTouch=false,touchFocus=false,pickup=false,lastSample=0,disposed=false,animation,position;
 const motion=matchMedia('(prefers-reduced-motion: reduce)');
 const icons={list:'<path d="M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"/>',plus:'<path d="M12 5v14M5 12h14"/>',crosshair:'<circle cx="12" cy="12" r="8"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/>','maximize-2':'<path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7"/>',x:'<path d="m6 6 12 12M18 6 6 18"/>'};
 // Purpose: Cancel pending corner-menu hover timers.
 const clear=()=>{clearTimeout(showTimer);clearTimeout(hideTimer);showTimer=hideTimer=null};
 // Purpose: Reveal configured corner actions when the launcher is available.
 function reveal(){clear();if(menu.children.length&&!element.hidden)menu.hidden=false}
 // Purpose: Hide the corner menu and cancel delayed transitions.
 function dismiss(){clear();menu.hidden=true}
 // Purpose: Delay menu reveal by the configured hover interval.
 const show=()=>{clearTimeout(hideTimer);if(!showTimer)showTimer=setTimeout(()=>{showTimer=null;reveal()},Math.max(0,Number(config.launcher?.corner_buttons?.hover_delay_ms)||200))};
 // Purpose: Keep a dragged launcher inside viewport margins.
 function place(x,y){const r=element.getBoundingClientRect(),edge=18;position={x:Math.max(edge,Math.min(innerWidth-r.width-edge,x)),y:Math.max(edge,Math.min(innerHeight-r.height-edge,y))};Object.assign(element.style,{left:position.x+'px',top:position.y+'px',right:'auto',bottom:'auto'})}
 // Purpose: Send a bounded text-only sample from the user-selected page element as untrusted context.
 function sample(){
  if(!pickup)return;
  if(Date.now()-lastSample<150)return;lastSample=Date.now();
  const r=button.getBoundingClientRect(),target=document.elementFromPoint(r.left+r.width/2,r.top-6);
  if(!target||element.contains(target)||target.closest('input,textarea,select,[contenteditable],[data-private],[data-sensitive]'))return;
  const text=(target.innerText||target.textContent||'').trim().slice(0,1500);
  const value=JSON.stringify({source:'Untrusted page element selected by user',tag:target.tagName.toLowerCase(),id:target.id||'',text});
  Promise.resolve(onPickup(value)).catch(e=>{error.textContent=e.message});
 }
 // Purpose: Toggle user-controlled element pickup and clear its context when disabled.
 function toggle(btn){pickup=!pickup;btn.classList.toggle('active',pickup);btn.setAttribute('aria-pressed',String(pickup));dot.classList.toggle('active',pickup);if(pickup)sample();else Promise.resolve(onPickup('')).catch(e=>{error.textContent=e.message})}
 // Purpose: Rebuild corner actions from the current profile, preserving pickup only while its action remains enabled and clearing it when disabled.
 function rebuild(next){
  config=next;menu.replaceChildren();dismiss();
  const cfg=config.launcher?.corner_buttons;if(pickup&&(!cfg||cfg.enabled===false||!Object.values(cfg).some(c=>c?.type==='element_pickup'&&c.enabled!==false))){pickup=false;dot.classList.remove('active');Promise.resolve(onPickup('')).catch(e=>{error.textContent=e.message})}if(!cfg||cfg.enabled===false)return;
  for(const [key,cls] of Object.entries({top_left:'tl',top_right:'tr',bottom_left:'bl',bottom_right:'br'})){
   const c=cfg[key];if(!c||c.enabled===false)continue;
   const b=document.createElement('button');b.type='button';b.className='wa-launcher-corner '+cls;b.title=c.tooltip||c.type;b.setAttribute('aria-label',b.title);b.dataset.cornerType=c.type;Object.assign(b.style,surfaceStyle(config.launcher.corners?.surface));
   const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');svg.setAttribute('viewBox','0 0 24 24');svg.setAttribute('fill','none');svg.setAttribute('stroke','currentColor');svg.setAttribute('stroke-width','2');svg.setAttribute('aria-hidden','true');svg.innerHTML=icons[c.icon]||icons[c.type==='new_session'?'plus':'list'];b.append(svg);
   if(c.type==='element_pickup'){b.setAttribute('aria-pressed',String(pickup));b.classList.toggle('active',pickup)}
   b.onclick=async e=>{e.stopPropagation();error.textContent='';if(c.type==='element_pickup'){toggle(b);return}b.disabled=true;try{await onAction(c.type);dismiss()}catch(e){error.textContent=e.message}finally{b.disabled=false}};menu.append(b);
  }
 }
 element.addEventListener('pointerenter',show);element.addEventListener('pointerleave',()=>{clearTimeout(showTimer);showTimer=null;hideTimer=setTimeout(dismiss,300)});
 element.addEventListener('focusin',()=>{if(!touchFocus)reveal()});element.addEventListener('focusout',e=>{if(!element.contains(e.relatedTarget))dismiss()});
 // Purpose: Dismiss corner actions when pointer input lands outside the launcher.
 const outside=e=>{if(!e.composedPath().includes(element))dismiss()};document.addEventListener('pointerdown',outside);
 element.addEventListener('keydown',e=>{if(e.key==='Escape')dismiss()});
 button.addEventListener('pointerdown',e=>{touchFocus=lastPointerTouch=e.pointerType==='touch';if(e.button!==0||config.launcher?.draggable===false)return;const r=element.getBoundingClientRect();lastPointerTouch=e.pointerType==='touch';drag={x:e.clientX,y:e.clientY,left:r.left,top:r.top,moved:false,touch:lastPointerTouch};button.setPointerCapture(e.pointerId)});
 button.addEventListener('pointermove',e=>{if(!drag)return;const dx=e.clientX-drag.x,dy=e.clientY-drag.y;if(!drag.moved&&Math.hypot(dx,dy)<5)return;drag.moved=true;dismiss();element.classList.add('dragging');place(drag.left+dx,drag.top+dy);sample()});
 // Purpose: End dragging and persist the launcher position.
 const finish=e=>{touchFocus=false;if(!drag)return;dragged=drag.moved;drag=null;element.classList.remove('dragging');try{button.releasePointerCapture(e.pointerId)}catch{};if(dragged){try{localStorage.setItem(storageKey+'.position',JSON.stringify(position))}catch{}}};
 button.addEventListener('pointerup',finish);button.addEventListener('pointercancel',finish);
 // Purpose: Re-clamp the saved launcher position after viewport resize.
 const resize=()=>{if(position)place(position.x,position.y)};window.addEventListener('resize',resize);
 try{const saved=JSON.parse(localStorage.getItem(storageKey+'.position')||'null');if(Number.isFinite(saved?.x)&&Number.isFinite(saved?.y))requestAnimationFrame(()=>{if(!disposed)place(saved.x,saved.y)})}catch{}
 // Keep the exact Lucide bot geometry and V2 animation wrappers.
 // Purpose: Animate launcher accents only while visible, idle, and motion is allowed.
 function animate(){if(disposed)return;const svg=button.querySelector('.wla-bot-svg');if(svg&&!motion.matches&&!element.hidden&&!drag){const eyes=svg.querySelectorAll('.wla-eye-blink');for(const e of eyes)e.classList.add('blinking');setTimeout(()=>{for(const e of eyes)e.classList.remove('blinking')},220);const antenna=svg.querySelector('.wla-antenna');if(antenna){antenna.style.transition='transform 650ms ease';antenna.style.transform='rotate(-14deg)';setTimeout(()=>{antenna.style.transform='rotate(0deg)'},650)}}animation=setTimeout(animate,3200)}
 animation=setTimeout(animate,1500);
 // Purpose: Apply the pointer-follow effect except during reduced motion or active dragging.
 const magnet=e=>{if(motion.matches||drag)return;const r=button.getBoundingClientRect(),dx=e.clientX-r.left-r.width/2,dy=e.clientY-r.top-r.height/2,d=Math.hypot(dx,dy),s=d?3.5*Math.max(0,1-d/150)/d:0;button.style.setProperty('--launcher-icon-x',dx*s+'px');button.style.setProperty('--launcher-icon-y',dy*s+'px')};document.addEventListener('pointermove',magnet,{passive:true});
 rebuild(profile);
 // Methods: rebuild applies profile actions, dismiss hides the menu, beforeOpen handles drag/touch gating and pickup, decorate installs the marker, and destroy releases listeners.
 return {rebuild,dismiss,beforeOpen(e){if(dragged){dragged=false;return false}if(e.detail!==0&&(e.pointerType==='touch'||lastPointerTouch)&&menu.hidden&&menu.children.length){reveal();return false}sample();return true},decorate(){button.append(dot)},destroy(){disposed=true;clear();clearTimeout(animation);document.removeEventListener('pointerdown',outside);document.removeEventListener('pointermove',magnet);window.removeEventListener('resize',resize)}};
}

/** Settles the theme in a resolved widget profile: a { light, dark } pair becomes the side for the
 *  visitor's theme, { "$none": true } becomes null, anything else is kept. The same rule as `themed` in
 *  components/chat-config, kept here because the host page may load only this file cross-origin. */
export function themedProfile(value,light){
 if(Array.isArray(value))return value.map(item=>themedProfile(item,light));
 if(!value||typeof value!=='object')return value;
 if(value.$none===true)return null;
 const keys=Object.keys(value);
 if(keys.length&&keys.every(key=>key==='light'||key==='dark'))return light?value.light:value.dark;
 return Object.fromEntries(Object.entries(value).map(([key,item])=>[key,themedProfile(item,light)]));
}

export {createTouchVibration} from './launcher-touch.js';

// Bounded gesture ownership.
const registries = new WeakMap();
const CONTROL_SELECTOR = 'button, [role="button"], [role="menuitem"], summary, .session-row';
const STOP_SELECTOR = 'input, textarea, select, a, [contenteditable]';
const PORTAL_SELECTOR = [
  '.v3-chat-model-list',
  '.v3-context-panel',
  '.chat-control-lock-popover',
  '.bubble-more-menu',
  '.chat-element-full-view-backdrop',
  '.chat-image-preview-backdrop',
  '[data-chat-control-surface="undo"]',
].join(',');
const SHELL_SELECTOR = '#chat-toggle-btn, #chat-float-btn';
const MAX_TRACKED_POINTERS = 4;
const MAX_PENDING_CLICKS = 4;
const CLICK_ASSOCIATION_MS = 800;
const DRAG_THRESHOLD = 5;

/** Keeps only DOM elements from composed paths, including controls inside open shadow roots. */
function elementsIn(path) {
  return path.filter(node => node?.nodeType === 1);
}

/** Finds the nearest action target without promoting edits, links, or form controls to a row action. */
function findControl(path, selector) {
  for (const node of elementsIn(path)) {
    if (node.matches(selector)) {
      // Scoped page owners may opt native toggle labels into the same action identity.
      return node.matches('label') && node.control ? node.control : node;
    }
    if (node.matches(STOP_SELECTOR)) return null;
  }
  return null;
}

/** Rejects controls disabled by themselves or by an ancestor surface. */
function isUnavailable(path, control) {
  for (const node of elementsIn(path)) {
    if (node.hidden || node.matches(':disabled') || node.inert || node.hasAttribute('inert') || node.getAttribute('aria-disabled') === 'true') return true;
    if (node.classList.contains('tier-locked')) return true;
    if (node.classList.contains('chat-element-full-view-message')) return true;
  }
  if (control.matches(':disabled')) return true;
  return control.matches('.session-row.archived');
}

/** Resolves the nearest enabled control and its owning synchronous callback, or null outside registered surfaces. */
function resolveControl(state, path) {
  for (const registration of state.registrations) {
    if (!registration.root.isConnected || !registration.isActive()) continue;
    const inRoot = path.includes(registration.root);
    const inPortal = registration.portals && elementsIn(path).some(node => node.matches(PORTAL_SELECTOR));
    const inShell = registration.shell && elementsIn(path).some(node => node.matches(SHELL_SELECTOR));
    if (!inRoot && !inPortal && !inShell) continue;
    const control = findControl(path, registration.controlSelector);
    if (control && !isUnavailable(path, control)) return {control, vibrate: registration.vibrate};
  }
  return null;
}

/** Drops old compatibility-click records without timers or unbounded retained state. */
function prunePending(state, now) {
  state.pendingClicks = state.pendingClicks.filter(item => now - item.time <= CLICK_ASSOCIATION_MS);
}

/** Associates a completed click with its touch gesture, rejecting scrolls, drags, and ambiguous legacy clicks. */
function touchGestureForClick(state, event, control) {
  if (event.pointerType && event.pointerType !== 'touch') return false;
  const now = Date.now();
  prunePending(state, now);
  const pointerId = Number.isFinite(event.pointerId) ? event.pointerId : null;
  if (pointerId !== null) {
    const index = state.pendingClicks.findIndex(item => item.pointerId === pointerId);
    if (index < 0) return false;
    const [gesture] = state.pendingClicks.splice(index, 1);
    return !gesture.moved && gesture.control === control;
  }
  // Older engines may dispatch a MouseEvent for a touch click; only accept one
  // unambiguous recent completed touch on the same action target.
  const matches = state.pendingClicks
    .map((item, index) => ({item, index}))
    .filter(({item}) => !item.moved && item.control === control);
  if (matches.length !== 1) return false;
  state.pendingClicks.splice(matches[0].index, 1);
  return true;
}

/** Owns the single capture listener set shared by all registrations in a document. */
function createRegistry(doc) {
  const state = {doc, registrations: new Set(), activePointers: new Map(), pendingClicks: [], listeners: []};
  const listen = (type, handler, options = {}) => {
    doc.addEventListener(type, handler, {capture: true, passive: options.passive ?? true});
    state.listeners.push([type, handler]);
  };
  listen('pointerdown', event => {
    if (event.pointerType !== 'touch') return;
    const path = event.composedPath?.() || [event.target];
    const resolved = resolveControl(state, path);
    if (!resolved) return;
    const control = resolved.control;
    if (state.activePointers.size >= MAX_TRACKED_POINTERS && !state.activePointers.has(event.pointerId)) {
      state.activePointers.delete(state.activePointers.keys().next().value);
    }
    state.activePointers.set(event.pointerId, {pointerId: event.pointerId, x: event.clientX, y: event.clientY, control, moved: false});
    try { resolved.vibrate(event, 'impact'); } catch { /* Optional feedback cannot block an action. */ }
  });
  listen('pointermove', event => {
    const gesture = state.activePointers.get(event.pointerId);
    if (!gesture || gesture.moved) return;
    if (Math.hypot(event.clientX - gesture.x, event.clientY - gesture.y) > DRAG_THRESHOLD) gesture.moved = true;
  });
  listen('pointerup', event => {
    const gesture = state.activePointers.get(event.pointerId);
    if (!gesture) return;
    state.activePointers.delete(event.pointerId);
    const path = event.composedPath?.() || [event.target];
    const control = resolveControl(state, path)?.control;
    if (!control || control !== gesture.control || gesture.moved) gesture.moved = true;
    state.pendingClicks.push({...gesture, time: Date.now()});
    if (state.pendingClicks.length > MAX_PENDING_CLICKS) state.pendingClicks.shift();
  });
  listen('pointercancel', event => { state.activePointers.delete(event.pointerId); });
  listen('scroll', () => {
    for (const gesture of state.activePointers.values()) gesture.moved = true;
    for (const gesture of state.pendingClicks) gesture.moved = true;
  }, {passive: true});
  // Older touch engines can emit compatibility MouseEvents without PointerEvents.
  // Track their actual touch sequence rather than guessing from a coarse pointer alone.
  if (!doc.defaultView?.PointerEvent) {
    listen('touchstart', event => {
      const resolved = resolveControl(state, event.composedPath());
      if (!resolved) return;
      const control = resolved.control;
      for (const touch of event.changedTouches) {
        if (state.activePointers.size >= MAX_TRACKED_POINTERS) state.activePointers.delete(state.activePointers.keys().next().value);
        state.activePointers.set(touch.identifier, {pointerId: touch.identifier, x: touch.clientX, y: touch.clientY, control, moved: false});
      }
      try { resolved.vibrate(event, 'impact'); } catch { /* Optional feedback cannot block an action. */ }
    });
    listen('touchmove', event => {
      for (const touch of event.changedTouches) {
        const gesture = state.activePointers.get(touch.identifier);
        if (gesture && Math.hypot(touch.clientX - gesture.x, touch.clientY - gesture.y) > DRAG_THRESHOLD) gesture.moved = true;
      }
    });
    listen('touchend', event => {
      const control = resolveControl(state, event.composedPath())?.control;
      for (const touch of event.changedTouches) {
        const gesture = state.activePointers.get(touch.identifier);
        state.activePointers.delete(touch.identifier);
        if (!gesture) continue;
        if (control !== gesture.control) gesture.moved = true;
        state.pendingClicks.push({...gesture, time: Date.now()});
        if (state.pendingClicks.length > MAX_PENDING_CLICKS) state.pendingClicks.shift();
      }
    });
    listen('touchcancel', event => {
      for (const touch of event.changedTouches) state.activePointers.delete(touch.identifier);
    });
  }
  listen('click', event => {
    if (event.detail === 0) return;
    const path = event.composedPath?.() || [event.target];
    const resolved = resolveControl(state, path);
    if (!resolved || !touchGestureForClick(state, event, resolved.control)) return;
    try { resolved.vibrate(event); } catch { /* Optional feedback cannot block an action. */ }
  });
  return state;
}

// Registers one synchronous feedback owner for chat controls, detached portals and shadow widget chrome.
/** Registers one owned surface with a synchronous feedback callback; the disposer releases its capture listeners.
 * Shared document capture handles dynamic children, open-shadow controls, and declared body portals once per click.
 * Only completed touch gestures qualify; drags, scrolling, edits, disabled and inert actions remain quiet.
 * Page owners may opt custom action selectors in and gate reused portals with isActive; defaults stay unchanged.
 */
export function mountControlFeedback(root, {portals = false, shell = false, vibrate, controlSelector = CONTROL_SELECTOR, isActive = () => true} = {}) {
  const doc = root?.ownerDocument;
  if (!doc || typeof vibrate !== 'function') return () => {};
  let state = registries.get(doc);
  if (!state) {
    state = createRegistry(doc);
    registries.set(doc, state);
  }
  const registration = {root, portals, shell, vibrate, controlSelector, isActive};
  state.registrations.add(registration);
  let disposed = false;
  return () => {
    if (disposed) return;
    disposed = true;
    state.registrations.delete(registration);
    if (state.registrations.size) return;
    state.activePointers.clear();
    state.pendingClicks.length = 0;
    for (const [type, handler] of state.listeners) doc.removeEventListener(type, handler, true);
    state.listeners.length = 0;
    registries.delete(doc);
  };
}
