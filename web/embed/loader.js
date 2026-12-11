// Creates the floating embed host and launcher from the descriptor profile, then exposes the authenticated iframe bridge and bounded parent command API.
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
 const iframe=document.createElement('iframe');iframe.hidden=true;iframe.title='WebAgent chat';iframe.referrerPolicy='origin';const hostTheme=['light','dark','auto'].includes(script.dataset.theme)?script.dataset.theme:'auto';iframe.src=origin+'/embed/'+encodeURIComponent(agent)+'?origin='+encodeURIComponent(location.origin)+'&theme='+hostTheme;iframe.style.colorScheme='normal';
 // Allow the first-party authentication popup without sharing its credential with the embedding page.
 iframe.setAttribute('allow','clipboard-write; microphone; autoplay');
 let channel=null,shell=null,launcher=null,failed=null,destroyed=false,vibrationConfig=null,onTheme=null;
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
   channel=message.channel;clearTimeout(timer);resolveReady();command('visibility',{visible:shell?.isOpen()||false}).catch(()=>{});notify('ready',{});return;
  }
  if(!channel||message.channel!==channel)return;
  if(message.type==='result'){
   const request=requests.get(message.id);if(!request)return;requests.delete(message.id);clearTimeout(request.timer);
   if(message.ok)request.resolve(message.result);else request.reject(new Error(typeof message.error==='string'?message.error:'Chat action failed.'));
  }else if(message.type==='event'&&typeof message.event==='string'){if(message.event==='vibration-config'){const value=message.data?.config;vibrationConfig=typeof value?.enabled==='boolean'&&Number.isSafeInteger(value.duration_ms)&&value.duration_ms>=0?{enabled:value.enabled,duration_ms:value.duration_ms}:null;}else if(message.event==='theme'&&['light','dark'].includes(message.data?.theme)){host.dataset.theme=message.data.theme;iframe.style.colorScheme=message.data.theme;onTheme?.(message.data.theme)}else if(message.event==='minimize')shell?.minimize();else if(message.event==='reader')shell?.setExtraWidth(message.data?.open===true?READER_WIDTH:0);else if(message.event==='close')shell?.close();else if(message.event==='frame')setFrameGrown(message.data?.grow===true);else if(message.event==='suggestions')showBubbles(message.data?.items);else if(message.event==='attention')showAttention(message.data);notify(message.event,message.data);}
 }
 window.addEventListener('message',onMessage);
 // Panels past the chat's edge: while a panel is open the iframe grows to the visible screen (minus a margin),
 // transparent outside the chat, and the chat keeps its place inside it; it shrinks back when the panel closes so the
 // page is clickable again. Too small a screen, or no room to gain, keeps panels inside the frame.
 const FRAME_MARGIN=8;let grown=false;
 async function setFrameGrown(grow){
  const box=iframe.parentElement?.getBoundingClientRect();
  if(grow&&!grown&&box&&shell?.isOpen()&&innerWidth>=600){
   const x=FRAME_MARGIN,y=FRAME_MARGIN,w=innerWidth-2*FRAME_MARGIN,h=innerHeight-2*FRAME_MARGIN;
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
 // Page triggers (docs/widget-triggers.md): the newest suggestions show as bubbles by the closed
 // launcher; tapping one opens the chat and sends it. Text only (textContent), never markup.
 let bubbles=null,bubbleItems=[];
 function showBubbles(items){
  bubbleItems=Array.isArray(items)?items.filter(item=>typeof item?.id==='string'&&typeof item?.text==='string').slice(0,3):[];
  if(!launcher)return;
  if(!bubbles){bubbles=document.createElement('div');bubbles.className='wa-suggest-bubbles';launcher.element.append(bubbles)}
  const note=attention?.note?(()=>{const bubble=document.createElement('div');bubble.className='wa-suggest-bubble wa-attention-bubble';bubble.dataset.flag=attention.flag;
   const open=document.createElement('button');open.type='button';open.className='wa-suggest-text';open.textContent=attention.note;
   const session=attention.session;open.addEventListener('click',async()=>{await api.open();if(session)command('selectSession',{sessionId:session}).catch(()=>{})});
   const dismiss=document.createElement('button');dismiss.type='button';dismiss.className='wa-suggest-dismiss';dismiss.textContent='×';dismiss.setAttribute('aria-label','Dismiss');
   dismiss.addEventListener('click',()=>{attention=null;paintAttention()});
   bubble.append(open,dismiss);return bubble})():null;
  bubbles.replaceChildren(...(note?[note]:[]),...bubbleItems.slice(0,note?2:3).map(item=>{
   const bubble=document.createElement('div');bubble.className='wa-suggest-bubble';
   const use=document.createElement('button');use.type='button';use.className='wa-suggest-text';use.textContent=item.text;
   use.addEventListener('click',async()=>{await api.open();command('useSuggestion',{id:item.id}).catch(error=>notify('error',{message:error.message}))});
   const dismiss=document.createElement('button');dismiss.type='button';dismiss.className='wa-suggest-dismiss';dismiss.textContent='×';dismiss.setAttribute('aria-label','Dismiss suggestion');
   dismiss.addEventListener('click',()=>{command('dismissSuggestion',{id:item.id}).catch(()=>{})});
   bubble.append(use,dismiss);return bubble;
  }));
  bubbles.hidden=!bubbleItems.length&&!note;
 }
 // A run that finished while the chat was closed: the launcher takes the run's flag as a ring
 // colour (data-flag) and its note becomes the top bubble; opening the chat clears both.
 let attention=null;
 function showAttention(data){
  const flag=typeof data?.flag==='string'&&/^[a-z_]{1,32}$/.test(data.flag)?data.flag:'';
  if(!flag||shell?.isOpen())return;
  attention={flag,note:typeof data.note==='string'?data.note.slice(0,200):'',session:typeof data.session_id==='string'?data.session_id:''};
  paintAttention();
 }
 function paintAttention(){
  if(!launcher)return;
  if(attention)launcher.element.dataset.flag=attention.flag;else delete launcher.element.dataset.flag;
  showBubbles(bubbleItems);
 }
 // Elements the site tags: data-wa-trigger="event" fires on click, data-wa-view="event" once per
 // page when at least half of it stays in view for data-wa-view-seconds (default 2). Other
 // data-wa-* attributes are the event's data (data-wa-sku -> sku); the agent owner's rules keep
 // only the fields they declare.
 function tagData(element,skip){const data={};for(const [key,value] of Object.entries(element.dataset)){if(key.startsWith('wa')&&key.length>2&&!skip.includes(key)){const name=key[2].toLowerCase()+key.slice(3);data[name.replace(/[A-Z]/g,c=>'_'+c.toLowerCase())]=value}}return data}
 function onTagClick(event){const element=event.target?.closest?.('[data-wa-trigger]');if(!element||host.contains(element))return;api.trigger(element.dataset.waTrigger,tagData(element,['waTrigger','waView','waViewSeconds'])).catch(()=>{})}
 document.addEventListener('click',onTagClick,true);
 const viewed=new WeakSet(),viewTimers=new WeakMap();
 const viewer='IntersectionObserver' in window?new IntersectionObserver(entries=>{for(const entry of entries){const element=entry.target;
  if(entry.intersectionRatio>=0.5&&!viewed.has(element)){const seconds=Math.min(600,Math.max(0,Number(element.dataset.waViewSeconds)||2));viewTimers.set(element,setTimeout(()=>{viewed.add(element);viewer.unobserve(element);api.trigger(element.dataset.waView,tagData(element,['waTrigger','waView','waViewSeconds'])).catch(()=>{})},seconds*1000))}
  else{clearTimeout(viewTimers.get(element))}}},{threshold:[0,0.5]}):null;
 function watchViews(root){if(!viewer)return;for(const element of root.querySelectorAll?.('[data-wa-view]')||[])if(!viewed.has(element))viewer.observe(element)}
 watchViews(document);
 const tagWatcher=new MutationObserver(records=>{for(const record of records)for(const node of record.addedNodes)if(node.nodeType===1){if(node.matches?.('[data-wa-view]')&&!viewed.has(node))viewer?.observe(node);watchViews(node)}});
 tagWatcher.observe(document.body,{childList:true,subtree:true});
 // Rules that need no site code (a rule's `match`): the loader watches the page and fires the
 // rule's event with what it saw. Data is the element's text, the page path and title, or a
 // data-layer entry's plain fields (and its first ecommerce item's); the rule keeps only the
 // fields it declares.
 const pageData=element=>({text:(element?.innerText||element?.textContent||'').trim().slice(0,500),url:location.pathname+location.search,title:document.title.slice(0,200)});
 const urlMatches=match=>!match.url||(location.pathname+location.search).includes(match.url);
 function elementMatches(element,match){
  if(!element||host.contains(element))return null;
  let found=element;
  if(match.selector){try{found=element.closest(match.selector)}catch{return null}if(!found)return null}
  if(match.text&&!(found.innerText||found.textContent||'').toLowerCase().includes(match.text.toLowerCase()))return null;
  return found;
 }
 function plainFields(object){const out={};for(const [key,value] of Object.entries(object||{}))if(['string','number','boolean'].includes(typeof value))out[key]=value;return out}
 function watchRules(rules){
  const fire=(rule,data)=>api.trigger(rule.event,data).catch(()=>{});
  const matched=(rules||[]).filter(rule=>rule?.match&&typeof rule.event==='string');
  if(!matched.length)return;
  for(const rule of matched)if(rule.match.on==='load'&&urlMatches(rule.match))fire(rule,pageData(document.body));
  const clicks=matched.filter(rule=>rule.match.on==='click');
  if(clicks.length)document.addEventListener('click',event=>{for(const rule of clicks){if(!urlMatches(rule.match))continue;const found=elementMatches(event.target,rule.match);if(found)fire(rule,pageData(found))}},true);
  const views=matched.filter(rule=>rule.match.on==='view'&&rule.match.selector);
  if(views.length&&'IntersectionObserver' in window){
   const seen=new WeakMap(),timers=new WeakMap();
   // Each watched element remembers its rules; a rule fires once per element and page.
   const observer=new IntersectionObserver(entries=>{for(const entry of entries){
    const done=seen.get(entry.target)||new Set();seen.set(entry.target,done);clearTimeout(timers.get(entry.target));
    if(entry.intersectionRatio<0.5)continue;
    timers.set(entry.target,setTimeout(()=>{for(const rule of entry.target.__waRules||[]){
     if(done.has(rule.id)||!urlMatches(rule.match)||!elementMatches(entry.target,{text:rule.match.text}))continue;
     done.add(rule.id);fire(rule,pageData(entry.target))}},Math.min(600,Math.max(0,...(entry.target.__waRules||[]).map(rule=>rule.match.seconds??2)))*1000))}},{threshold:[0,0.5]});
   const scan=()=>{for(const rule of views){let nodes=[];try{nodes=document.querySelectorAll(rule.match.selector)}catch{continue}for(const node of nodes){if(host.contains(node))continue;node.__waRules=node.__waRules||[];if(!node.__waRules.includes(rule)){node.__waRules.push(rule);observer.observe(node)}}}};
   scan();new MutationObserver(scan).observe(document.body,{childList:true,subtree:true});
  }
  const layer=matched.filter(rule=>rule.match.on==='datalayer');
  if(layer.length){
   // Google Tag Manager style: window.dataLayer is an array of objects with an `event` name.
   const dataLayer=window.dataLayer=Array.isArray(window.dataLayer)?window.dataLayer:[];
   const look=entry=>{if(!entry||typeof entry!=='object'||typeof entry.event!=='string')return;for(const rule of layer){if(rule.match.datalayer_event!==entry.event||!urlMatches(rule.match))continue;
    const item=Array.isArray(entry.ecommerce?.items)?entry.ecommerce.items[0]:null;fire(rule,{...plainFields(entry.ecommerce),...plainFields(item),...plainFields(entry)})}};
   const push=dataLayer.push.bind(dataLayer);
   dataLayer.push=(...entries)=>{const result=push(...entries);for(const entry of entries)try{look(entry)}catch{}return result};
  }
 }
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
 // API methods expose the supported chat commands and UI events; destroy rejects pending work and removes host-owned UI/listeners.
 const api={
  async open(){await initialized;shell.open();launcher.hide();attention=null;paintAttention();await command('visibility',{visible:true});notify('open',{})},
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
  destroy(){destroyed=true;document.removeEventListener('click',onTagClick,true);tagWatcher.disconnect();viewer?.disconnect();rejectReady(new Error('Widget destroyed.'));clearTimeout(timer);window.removeEventListener('message',onMessage);for(const request of requests.values()){clearTimeout(request.timer);request.reject(new Error('Widget destroyed.'))}requests.clear();shell?.destroy();launcher?.destroy();host.remove()}
 };
 // Purpose: Load the public embed descriptor, derive the widget profile, and create the iframe shell and launcher.
 const initialized=(async()=>{
  const response=await fetch(origin+'/api/v3/embed/'+encodeURIComponent(agent)+'/descriptor?origin='+encodeURIComponent(location.origin),{credentials:'omit'});
  // 503: the owner's widgets are paused; show the server's polite message.
  if(!response.ok)throw new Error(response.status===503&&(await response.json().catch(()=>({}))).error||'Chat embedding is unavailable for this website.');
  const descriptor=await response.json();
  const {createFloatingChat,createChatLauncher,createTouchVibration,themedProfile}=await import(origin+'/web/chat/widget/window.js');
  if(destroyed)throw new Error('Widget destroyed.');
  // Host chrome uses local user activation and the iframe-loaded central UI configuration.
  const feedback=createTouchVibration(()=>vibrationConfig);
  // The descriptor carries chat-widget.json already resolved for this agent (no merging here). A { light, dark }
  // pair (window.background, launcher.accent) takes the visitor's theme, which the iframe reports; a null is unset.
  const resolved=descriptor.widget||{};
  let light=host.dataset.theme?host.dataset.theme==='light':hostTheme!=='auto'?hostTheme==='light':resolved.window?.theme==='light'||(resolved.window?.theme!=='dark'&&matchMedia('(prefers-color-scheme: light)').matches);
  const profile=themedProfile(resolved,light);
  shell=createFloatingChat({
   panel:iframe,profile,feedback,container:shadow,embedded:true,storageKey:'webagent.widget.'+origin+'.'+agent+'.geometry',
   onMinimize(){launcher.show('minimized');command('visibility',{visible:false}).catch(()=>{});notify('minimize',{})},
   onClose(){launcher.show('closed');command('visibility',{visible:false}).catch(()=>{});notify('close',{})}
  });
  iframe.hidden=false;
  launcher=createChatLauncher({profile,feedback,storageKey:'webagent.widget.'+origin+'.'+agent+'.draft',onOpen:()=>api.open(),onPickup:text=>command('setElementContext',{text}),onAction:async type=>{if(type==='close_all'){await api.close();return}await api.open();if(type==='sessions')await command('showSessions');else if(type==='new_session')await api.newSession();else if(type!=='open_all')throw new Error('Unknown launcher action');},onSend:async text=>{await api.open();return command('send',{text})}});
  shadow.append(launcher.element);
  showBubbles(bubbleItems);
  watchRules(descriptor.triggers?.rules);
  // The visitor's theme can change while the page is open: pairs resolve again, nothing is refetched.
  onTheme=next=>{light=next==='light';const fresh=themedProfile(resolved,light);shell.setProfile(fresh);launcher.setProfile(fresh)};
  return descriptor;
 })();
 initialized.catch(error=>{if(destroyed)return;failed=error;rejectReady(error);clearTimeout(timer);const status=document.createElement('div');status.className='wa-chat-launcher';status.setAttribute('role','status');status.textContent=error.message;shadow.append(status);notify('error',{message:error.message})});
 // One loader owns one widget; keep the host API deliberately free of authentication material.
 window.WebAgentWidget=api;
 }
 if(document.body)mount();else document.addEventListener('DOMContentLoaded',mount,{once:true});
})();
