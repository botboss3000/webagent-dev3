// Creates the floating window or side panel and its launcher from the descriptor profile, then exposes the authenticated iframe bridge and bounded parent command API.
(() => {
 'use strict';
 const script=document.currentScript;
 if(!script)return;
 // Purpose: Create one shadow-root host, iframe, floating shell, launcher, and public API after the document body exists.
 function mount(){
 if(window.WebAgentWidget)return;
 const agent=script.dataset.agent;
 if(!agent){console.error('WebAgent widget requires data-agent.');return}
 const origin=new URL(script.src,location.href).origin;
 const namespace='webagent.widget',version=1;
 // The chat's Wiki reader opens beside it; the iframe only says open or closed, the host picks the width.
 const READER_WIDTH=480;
 const host=document.createElement('div');host.setAttribute('data-webagent-widget','');document.body.append(host);
 const shadow=host.attachShadow({mode:'open'});
 const style=document.createElement('link');style.rel='stylesheet';style.href=origin+'/web/chat/widget/window.css';shadow.append(style);
 const iframe=document.createElement('iframe');iframe.hidden=true;iframe.title='WebAgent chat';iframe.referrerPolicy='origin';const hostTheme=['light','dark','auto'].includes(script.dataset.theme)?script.dataset.theme:'auto';
 // This website's own layout (data-layout: floating or panel, data-side: left or right) wins over the agent owner's.
 const ownLayout=['floating','panel'].includes(script.dataset.layout)?script.dataset.layout:'',ownSide=['left','right'].includes(script.dataset.side)?script.dataset.side:'';
 iframe.src=origin+'/embed/'+encodeURIComponent(agent)+'?origin='+encodeURIComponent(location.origin)+'&theme='+hostTheme+(ownLayout&&'&layout='+ownLayout)+(ownSide&&'&side='+ownSide);iframe.style.colorScheme='normal';
 // Allow the first-party authentication popup without sharing its credential with the embedding page.
 iframe.setAttribute('allow','clipboard-write; microphone; autoplay');
 let channel=null,shell=null,launcher=null,failed=null,destroyed=false,vibrationConfig=null,onTheme=null;
 // Window events (the chat card's look) that arrive before the window exists, applied once it does.
 let earlyWindow=[];
 // A side panel stays as the visitor left it while they move through the website: {open, room} for this visit (tab).
 const VISIT_KEY='webagent.widget.'+origin+'.'+agent+'.visit';
 let visit={},settled=false,panelSide='';
 try{visit=JSON.parse(sessionStorage.getItem(VISIT_KEY)||'{}')||{}}catch{}
 const windowModule=import(origin+'/web/chat/widget/window.js');
 // An open panel's room is made at once, so the page does not shift when the panel follows.
 windowModule.then(module=>{if(!settled&&!destroyed&&visit.open&&visit.room&&module.fitsPanel())module.makeRoom(visit.room)}).catch(()=>{});
 // The shell reports where it stands (window.js onLayout): the page makes room, the chat squares its corners, and the visit remembers it.
 function onLayout(state,makeRoom){
  const room=state.open&&state.panel&&state.pushes?{side:state.side,width:state.width}:null;
  if(settled)makeRoom(room);
  if(settled&&!destroyed&&state.panel){visit={open:state.open,room};try{sessionStorage.setItem(VISIT_KEY,JSON.stringify(visit))}catch{}}
  const side=state.panel?state.side:'';
  if(side!==panelSide){panelSide=side;if(channel)command('layout',{panel:side}).catch(()=>{})}
  notify('layout',{layout:state.panel?'panel':'floating',open:state.open,...(state.panel?{side:state.side,width:state.width,pushes:state.pushes}:{})});
 }
 const requests=new Map(),listeners=new Map();
 let resolveReady,rejectReady;
 const ready=new Promise((resolve,reject)=>{resolveReady=resolve;rejectReady=reject});
 ready.catch(()=>{});
 const timer=setTimeout(()=>{failed=new Error('Chat did not become ready. Reload to try again.');rejectReady(failed)},30000);
 // Purpose: Deliver listener notifications without letting one listener exception interrupt the others.
 function notify(event,data){for(const listener of listeners.get(event)||[]){try{listener(data)}catch(error){console.error(error)}}}
 // Purpose: Accept only messages from this iframe/origin/namespace/version/channel and settle matching commands or trusted UI events.
 function onMessage(event){
  if(destroyed||event.source!==iframe.contentWindow||event.origin!==origin)return;
  const message=event.data;
  if(!message||message.namespace!==namespace||message.version!==version)return;
  if(message.type==='ready'){
   vibrationConfig=null;
   if(typeof message.channel!=='string'||message.channel.length<16)return;
   if(channel&&channel!==message.channel){for(const request of requests.values()){clearTimeout(request.timer);request.reject(new Error('Chat reloaded. Retry the action.'))}requests.clear()}
   channel=message.channel;clearTimeout(timer);resolveReady();if(shell)command('layout',{panel:panelSide}).catch(()=>{});command('visibility',{visible:shell?.isOpen()||false}).catch(()=>{});notify('ready',{});return;
  }
  if(!channel||message.channel!==channel)return;
  if(message.type==='result'){
   const request=requests.get(message.id);if(!request)return;requests.delete(message.id);clearTimeout(request.timer);
   if(message.ok)request.resolve(message.result);else request.reject(new Error(typeof message.error==='string'?message.error:'Chat action failed.'));
  }else if(message.type==='event'&&typeof message.event==='string'){if(message.event==='vibration-config'){const value=message.data?.config;vibrationConfig=typeof value?.enabled==='boolean'&&Number.isSafeInteger(value.duration_ms)&&value.duration_ms>=0?{enabled:value.enabled,duration_ms:value.duration_ms}:null;}else if(message.event==='theme'&&['light','dark'].includes(message.data?.theme)){host.dataset.theme=message.data.theme;iframe.style.colorScheme=message.data.theme;onTheme?.(message.data.theme)}else if(message.event==='minimize')shell?.minimize();else if(message.event==='reader')shell?.setExtraWidth(message.data?.open===true?READER_WIDTH:0);else if(message.event==='close')shell?.close();else if(message.event==='window'){if(shell)shell.handle(message.data||{});else earlyWindow.push(message.data||{})}else if(message.event==='frame')setFrameGrown(message.data?.grow===true);else if(message.event==='suggestions')showBubbles(message.data?.items);else if(message.event==='attention')showAttention(message.data);notify(message.event,message.data);}
 }
 window.addEventListener('message',onMessage);
 // Panels past the chat's edge: while a panel is open the iframe grows to the visible screen (minus a margin),
 // transparent outside the chat, and the chat keeps its place inside it; it shrinks back when the panel closes so the
 // page is clickable again. Too small a screen, or no room to gain, keeps panels inside the frame.
 const FRAME_MARGIN=8;let grown=false;
 async function setFrameGrown(grow){
  const box=iframe.parentElement?.getBoundingClientRect();
  if(grow&&!grown&&box&&shell?.isOpen()&&innerWidth>=600){
   // A side panel already touches the screen's edges, so its frame grows without a margin.
   const x=shell.isPanel()?0:FRAME_MARGIN,y=x,w=innerWidth-2*x,h=innerHeight-2*y;
   if(w<=box.width+32&&h<=box.height+32)return;
   const radius=parseFloat(getComputedStyle(iframe.closest('.wa-chat-window')||iframe).borderBottomLeftRadius)||0;
   grown=true;
   await command('frame',{rect:{x:Math.max(0,box.left-x),y:Math.max(0,box.top-y),w:box.width,h:box.height,r:radius}}).catch(()=>{});
   if(!grown)return;
   Object.assign(iframe.style,{position:'fixed',left:x+'px',top:y+'px',width:w+'px',height:h+'px',zIndex:'2147483001'});
  }else if(!grow&&grown){
   grown=false;
   await command('frame',{rect:null}).catch(()=>{});
   if(grown)return;
   for(const key of ['position','left','top','width','height','z-index'])iframe.style.removeProperty(key);
  }
 }
 window.addEventListener('resize',()=>{if(grown)setFrameGrown(false)});
 // Page triggers (docs/widget-triggers.md): the iframe's newest suggestions and a finished run's
 // note show as bubbles by the closed launcher (window.js createLauncherBubbles); the page's
 // tagged elements and the owner's no-code rules become trigger events (window.js watchPage).
 let bubbles=null,page=null,bubbleItems=[],attention=null;
 function showBubbles(items){bubbleItems=items;bubbles?.setItems(items)}
 function showAttention(data){if(shell?.isOpen())return;attention=data;bubbles?.setAttention(data)}
 // Purpose: Send a correlated command after readiness; requests time out after 30 seconds and advise reconciling uncertain effects before retry.
 async function command(name,args={}){
  if(destroyed)throw new Error('Widget has been destroyed.');
  if(failed)throw failed;
  await ready;
  if(destroyed)throw new Error('Widget destroyed.');
  const id=crypto.randomUUID();
  return new Promise((resolve,reject)=>{
   const timer=setTimeout(()=>{requests.delete(id);reject(new Error('Chat action timed out. Check its result before retrying.'))},30000);
   requests.set(id,{resolve,reject,timer});
   iframe.contentWindow.postMessage({namespace,version,type:'command',channel,id,command:name,args},origin);
  });
 }
 // Opens the shell and tells the chat it can be seen; a panel that opens by itself leaves the page's focus alone.
 async function show(options){shell.open(options);launcher.hide();attention=null;bubbles?.clearAttention();await command('visibility',{visible:true});notify('open',{})}
 // API methods expose the supported chat commands and UI events; destroy rejects pending work and removes host-owned UI/listeners.
 const api={
  async open(){await initialized;await show()},
  async minimize(){await initialized;shell.minimize()},
  async close(){await initialized;shell.close()},
  setTheme:theme=>command('setTheme',{theme}),
  setDraft:text=>command('setDraft',{text}),
  send:text=>command('send',{text}),
  selectSession:sessionId=>command('selectSession',{sessionId}),
  newSession:()=>command('newSession'),
  stop:()=>command('stop'),
  continue:()=>command('continue'),
  approve:(approvalId,decision)=>command('approve',{approvalId,decision}),
  recover:(runId,decision,output)=>command('recover',{runId,decision,output}),
  // A page event for the agent owner's trigger rules: a name (a-z 0-9 _ - .) and plain data.
  trigger(event,data={}){
   if(typeof event!=='string'||!/^[a-z0-9_.-]{1,64}$/.test(event))return Promise.reject(new TypeError('Trigger event must be 1-64 of a-z 0-9 _ - .'));
   let plain;try{plain=JSON.parse(JSON.stringify(data??{}))}catch{return Promise.reject(new TypeError('Trigger data must be plain JSON.'))}
   if(!plain||typeof plain!=='object'||Array.isArray(plain)||JSON.stringify(plain).length>4096)return Promise.reject(new TypeError('Trigger data must be an object under 4 KB.'));
   return command('trigger',{event,data:plain});
  },
  on(event,listener){if(typeof listener!=='function')throw new TypeError('Listener must be a function.');if(!listeners.has(event))listeners.set(event,new Set());listeners.get(event).add(listener);return ()=>listeners.get(event)?.delete(listener)},
  destroy(){destroyed=true;page?.destroy();rejectReady(new Error('Widget destroyed.'));clearTimeout(timer);window.removeEventListener('message',onMessage);for(const request of requests.values()){clearTimeout(request.timer);request.reject(new Error('Widget destroyed.'))}requests.clear();shell?.destroy();launcher?.destroy();host.remove()}
 };
 // Purpose: Load the public embed descriptor, derive the widget profile, and create the iframe shell and launcher.
 const initialized=(async()=>{
  const response=await fetch(origin+'/api/v3/embed/'+encodeURIComponent(agent)+'/descriptor?origin='+encodeURIComponent(location.origin),{credentials:'omit'});
  // 503: the owner's widgets are paused; show the server's polite message.
  if(!response.ok)throw new Error(response.status===503&&(await response.json().catch(()=>({}))).error||'Chat embedding is unavailable for this website.');
  const descriptor=await response.json();
  const {createFloatingChat,createChatLauncher,createLauncherBubbles,createTouchVibration,makeRoom,themedProfile,watchPage}=await windowModule;
  if(destroyed)throw new Error('Widget destroyed.');
  // Host chrome uses local user activation and the iframe-loaded central UI configuration.
  const feedback=createTouchVibration(()=>vibrationConfig);
  // The descriptor carries chat-widget.json already resolved for this agent (no merging here). A { light, dark }
  // pair (window.background, launcher.accent) takes the visitor's theme, which the iframe reports; a null is unset.
  const resolved={...descriptor.widget,panel:{...descriptor.widget?.panel,...(ownSide?{side:ownSide}:{})}};
  let light=host.dataset.theme?host.dataset.theme==='light':hostTheme!=='auto'?hostTheme==='light':resolved.window?.theme==='light'||(resolved.window?.theme!=='dark'&&matchMedia('(prefers-color-scheme: light)').matches);
  const profile=themedProfile(resolved,light);
  shell=createFloatingChat({
   panel:iframe,profile,feedback,container:shadow,embedded:true,sidePanel:(ownLayout||resolved.layout)==='panel',onLayout:state=>onLayout(state,makeRoom),storageKey:'webagent.widget.'+origin+'.'+agent+'.geometry',
   onMinimize(){launcher.show('minimized');command('visibility',{visible:false}).catch(()=>{});notify('minimize',{})},
   onClose(){launcher.show('closed');command('visibility',{visible:false}).catch(()=>{});notify('close',{})}
  });
  for(const data of earlyWindow)shell.handle(data);earlyWindow=[];
  iframe.hidden=false;
  launcher=createChatLauncher({profile,agent:descriptor.agent,feedback,storageKey:'webagent.widget.'+origin+'.'+agent+'.draft',onOpen:()=>api.open(),onPickup:text=>command('setElementContext',{text}),onAction:async type=>{if(type==='close_all'){await api.close();return}await api.open();if(type==='sessions')await command('showSessions');else if(type==='new_session')await api.newSession();else if(type!=='open_all')throw new Error('Unknown launcher action');},onSend:async text=>{await api.open();return command('send',{text})}});
  shadow.append(launcher.element);
  bubbles=createLauncherBubbles(launcher,{
   onUse:async item=>{await api.open();command('useSuggestion',{id:item.id}).catch(error=>notify('error',{message:error.message}))},
   onDismiss:item=>{command('dismissSuggestion',{id:item.id}).catch(()=>{})},
   onNote:async session=>{await api.open();if(session)command('selectSession',{sessionId:session}).catch(()=>{})},
  });
  bubbles.setItems(bubbleItems);if(attention)bubbles.setAttention(attention);
  page=watchPage({rules:descriptor.triggers?.rules,exclude:host,onEvent:(event,data)=>{api.trigger(event,data).catch(()=>{})}});
  // The visitor's theme can change while the page is open: pairs resolve again, nothing is refetched.
  onTheme=next=>{light=next==='light';const fresh=themedProfile(resolved,light);shell.setProfile(fresh);launcher.setProfile(fresh)};
  // A side panel opens by itself when the visitor left it open, or on their first page when the owner chose that and it hides nothing.
  settled=true;
  if(shell.isPanel()&&(visit.open??(profile.panel.start_open===true&&shell.pushes())))show({focus:false}).catch(()=>{});else makeRoom(null);
  return descriptor;
 })();
 initialized.catch(error=>{if(destroyed)return;windowModule.then(module=>module.makeRoom(null)).catch(()=>{});failed=error;rejectReady(error);clearTimeout(timer);const status=document.createElement('div');status.className='wa-chat-launcher';status.setAttribute('role','status');status.textContent=error.message;shadow.append(status);notify('error',{message:error.message})});
 // One loader owns one widget; keep the host API deliberately free of authentication material.
 window.WebAgentWidget=api;
 }
 if(document.body)mount();else document.addEventListener('DOMContentLoaded',mount,{once:true});
})();
