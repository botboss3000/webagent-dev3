// Notifications on this device, the page side (web/push/device.js): what an opening, a pause, a
// Sign Out, turning on and turning off send, and what the browser keeps. The browser's push
// parts and the server are fakes in the page; each scenario runs in a fresh page.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end('<!doctype html><title>push</title><body></body>');return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));

// The page part: fakes, then the scenario `name`. Uses nothing from this file around it.
async function inPage(name){
 const KEY='AQID',NEW_KEY='BAUG',me={user_id:'u1',csrf_token:'csrf-1',role:'user'},log=[],sent=[],puts=[];
 localStorage.clear();
 // Retries wait 5 seconds or more: recorded here instead of waited for.
 const timers=[],later=window.setTimeout.bind(window);
 window.setTimeout=(fn,ms,...rest)=>{if(ms>=1000){timers.push(ms);return 0;}return later(fn,ms,...rest);};
 const remember=entry=>localStorage.setItem('webagent.push.u1',JSON.stringify(entry));
 const remembered=()=>JSON.parse(localStorage.getItem('webagent.push.u1')||'null');
 const settle=()=>new Promise(r=>setTimeout(r,150));
 const b64=bytes=>btoa(String.fromCharCode(...bytes)).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
 let subscription=null,made=0,registered=false,permission='granted',asked='granted',stopAnswer={on:true};
 const notifications=[];
 const subscribe=key=>{made+=1;const endpoint='https://push.example/s'+made;const sub={endpoint,key,toJSON:()=>({endpoint,keys:{p256dh:'p',auth:'a'}}),unsubscribe:async()=>{log.push('unsubscribe '+endpoint);if(subscription===sub)subscription=null;return true;}};return sub;};
 const registration={active:{},update:async()=>{},
  pushManager:{subscribe:async options=>{const key=b64(options.applicationServerKey);if(subscription&&subscription.key!==key)throw new DOMException('another key','InvalidStateError');subscription=subscription||subscribe(key);log.push('subscribe '+key);return subscription;},getSubscription:async()=>subscription},
  getNotifications:async(filter={})=>notifications.filter(n=>!filter.tag||n.tag===filter.tag),
  showNotification:async(title,options)=>{const shown={title,...options,close(){notifications.splice(notifications.indexOf(shown),1);log.push('close '+shown.tag);}};notifications.push(shown);log.push('show '+options.tag);}};
 navigator.serviceWorker.register=async(url,options)=>{registered=true;log.push('register '+url+' '+options.scope);return registration;};
 navigator.serviceWorker.getRegistration=async()=>(registered?registration:undefined);
 navigator.serviceWorker.startMessages=()=>{};
 Object.defineProperty(Notification,'permission',{configurable:true,get:()=>permission});
 Notification.requestPermission=()=>{log.push('ask');permission=asked;return Promise.resolve(asked);};
 // The server: PUT /push/device answers from `puts`, POST /push/stop answers `stopAnswer`.
 window.fetch=async(url,options={})=>{
  const body=options.body?JSON.parse(options.body):null;
  sent.push({url,method:options.method||'GET',body,keepalive:Boolean(options.keepalive),csrf:options.headers?.['x-csrf-token']||null});
  const answer=url==='/api/v3/push/stop'?stopAnswer:(puts.shift()||{state:'on',id:'d1'});
  return new Response(JSON.stringify(answer),{status:answer.status||200});
 };
 // The account section's request helper, for turnOn and turnOff.
 const calls=[],replies=[];
 const request=async(path,method='GET',body)=>{calls.push({path,method,body:body===undefined?null:JSON.parse(JSON.stringify(body))});const reply=replies.shift()||{};if(reply.status){throw Object.assign(Error(reply.error),{status:reply.status});}return reply;};
 const push=await import('/web/push/device.js');
 const status={available:true,key:KEY,key_id:'k1',devices:[]};
 const result=()=>({log,sent,calls,timers,remembered:remembered(),shown:notifications.map(n=>n.tag),subscription:subscription?.endpoint||null});
 const start=async()=>{push.start(me);await settle();};
 const on=(entry={device:'d1',key:KEY,key_id:'k1',proof:'p1'})=>{remember(entry);registered=true;subscription=subscribe(entry.key);};
 if(name==='never'){await start();return result();}
 if(name==='on'){on();await registration.showNotification('WebAgent',{tag:'paused'});puts.push({state:'on',id:'d1',proof:'p2'});await start();return result();}
 if(name==='on-keeps-proof'){on();puts.push({state:'on',id:'d1'});await start();return result();}
 if(name==='resubscribe'){on();puts.push({state:'resubscribe',id:'d1',key:NEW_KEY,key_id:'k2'},{state:'on',id:'d1'});await start();return result();}
 if(name==='stopped'){on();puts.push({state:'stopped'});await start();const first=sent.length;push.start(me);await settle();return {...result(),again:sent.length-first};}
 if(name==='other'){on();await registration.showNotification('Someone',{tag:'chat-9'});puts.push({state:'other'},{state:'on',id:'d1'});await start();return result();}
 if(name==='lost-subscription'){remember({device:'d1',key:KEY,key_id:'k1',proof:'p1'});registered=true;puts.push({state:'on',id:'d1'});await start();return result();}
 if(name==='refused'){on();puts.push({status:401,error:'Sign in'});await start();return result();}
 if(name==='failed'){on();puts.push({status:502,error:'Bad gateway'});await start();return result();}
 if(name==='signed-out'){on();await registration.showNotification('Trip',{tag:'chat-1'});await push.signedOut();return result();}
 if(name==='pause'){on();await registration.showNotification('Trip',{tag:'chat-1'});await push.pause();return result();}
 if(name==='pause-not-on'){on();stopAnswer={on:false};await registration.showNotification('Trip',{tag:'chat-1'});await push.pause();return result();}
 if(name==='turn-on'){replies.push({state:'on',id:'d7',proof:'p7'});const order=[];const asking=Notification.requestPermission;Notification.requestPermission=()=>{order.push('asked before anything was awaited');return asking();};const turning=push.turnOn(me,status,request);order.push('returned');const turned=await turning;return {...result(),turned,order};}
 if(name==='turn-on-again'){on();replies.push({state:'on',id:'d1',proof:'p9'});const turned=await push.turnOn(me,status,request);return {...result(),turned};}
 if(name==='turn-on-stopped'){on({device:'d1',key:KEY,key_id:'k1',proof:'p1',stopped:true});replies.push({state:'stopped'},{state:'on',id:'d8',proof:'p8'});const turned=await push.turnOn(me,status,request);return {...result(),turned};}
 if(name==='turn-on-refused'){replies.push({status:409,error:'This browser\u2019s subscription no longer works'});const error=await push.turnOn(me,status,request).then(()=>null,e=>({message:e.message,status:e.status}));return {...result(),error};}
 if(name==='turn-on-denied'||name==='turn-on-unanswered'){asked=name==='turn-on-denied'?'denied':'default';permission='default';const error=await push.turnOn(me,status,request).then(()=>null,e=>({code:e.code}));return {...result(),error};}
 if(name==='turn-off'){on();await push.turnOff(me,'d1',request);return result();}
 if(name==='tap-message'){
  // A tap's message, as it reaches the page: only this site's notification worker counts.
  let heard=null;const listen=navigator.serviceWorker.addEventListener.bind(navigator.serviceWorker);
  navigator.serviceWorker.addEventListener=(type,handler,...rest)=>{if(type==='message')heard=handler;return listen(type,handler,...rest);};
  on();await start();
  const ours=location.origin+'/web/push/worker.js',opened=[];
  for(const [who,origin,script,chat] of [['another worker',location.origin,location.origin+'/web/other/worker.js','abc-123'],['another site','https://elsewhere.example',ours,'abc-123'],['no worker',location.origin,null,'abc-123'],['a bad chat id',location.origin,ours,'../admin'],['ours',location.origin,ours,'abc-123']]){
   heard({origin,source:script?{scriptURL:script}:null,data:{namespace:'webagent.push',chat}});
   await settle();
   opened.push([who,window.__webagentOpenSession||null]);
  }
  const heardPage=async page=>{heard({origin:location.origin,source:{scriptURL:ours},data:{namespace:'webagent.push',page}});await settle();return location.hash;};
  const pages=[await heardPage('/admin/users'),await heardPage('/notifications/c-1')];
  return {...result(),opened,pages};
 }
 throw Error('no scenario '+name);
}
// End of the page part.

let browser;
const errors=[];
async function run(name){
 const page=await browser.newPage({viewport:{width:1000,height:700}});
 page.on('pageerror',e=>{errors.push(name+': '+e.message);console.error('pageerror: '+e.message);});
 try{await page.goto('http://127.0.0.1:'+server.address().port+'/fixture?'+name);return await page.evaluate(inPage,name);}
 finally{await page.close();}
}
const puts=r=>r.sent.filter(s=>s.url==='/api/v3/push/device').map(s=>s.body);
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});

 // Never turned on here: an opening costs no request and registers nothing.
 let r=await run('never');
 assert.deepEqual(r.sent,[]);assert.deepEqual(r.log,[]);

 // Turned on: the opening sends the device id, the subscription, the key id and the proof; a
 // new proof replaces the kept one, and the "paused" notification closes.
 r=await run('on');
 assert.deepEqual(puts(r),[{id:'d1',subscription:{endpoint:'https://push.example/s1',keys:{p256dh:'p',auth:'a'}},key_id:'k1',proof:'p1'}]);
 assert.equal(r.sent[0].csrf,'csrf-1');assert.equal(r.sent[0].method,'PUT');
 assert.equal(r.remembered.proof,'p2');assert.deepEqual(r.shown,[]);
 assert.ok(r.log.includes('register /web/push/worker.js /web/push/'),r.log.join());
 r=await run('on-keeps-proof');
 assert.equal(r.remembered.proof,'p1','an answer without a proof keeps the one the browser has');

 // A new server key: the old subscription goes, a new one under the new key takes its place,
 // with the same device id and proof.
 r=await run('resubscribe');
 assert.deepEqual(puts(r).map(b=>[b.id,b.subscription.endpoint,b.key_id,b.proof]),[['d1','https://push.example/s1','k1','p1'],['d1','https://push.example/s2','k2','p1']]);
 assert.ok(r.log.includes('unsubscribe https://push.example/s1')&&r.log.includes('subscribe BAUG'),r.log.join());
 assert.deepEqual([r.remembered.key,r.remembered.key_id,r.remembered.proof],['BAUG','k2','p1']);

 // Stopped by the server: the subscription goes, the browser remembers it stopped, and later
 // openings ask nothing until the section turns it on again.
 r=await run('stopped');
 assert.equal(r.subscription,null);assert.equal(r.remembered.stopped,true);assert.equal(r.again,0);

 // Another person's device here ended: what it showed closes, then this person's device asks again.
 r=await run('other');
 assert.deepEqual(r.shown,[]);assert.equal(puts(r).length,2);assert.deepEqual(puts(r)[1].id,'d1');

 // The browser lost its subscription: with permission it subscribes again under the kept key.
 r=await run('lost-subscription');
 assert.ok(r.log.includes('subscribe AQID'),r.log.join());assert.equal(puts(r)[0].subscription.endpoint,'https://push.example/s1');

 // A refusal is final: no change here, no retry. A failure is tried again after 5 seconds.
 r=await run('refused');
 assert.equal(puts(r).length,1);assert.equal(r.remembered.proof,'p1');assert.equal(r.subscription,'https://push.example/s1');
 assert.deepEqual(r.timers,[]);
 r=await run('failed');
 assert.deepEqual(r.timers,[5000]);assert.equal(r.remembered.proof,'p1');

 // Sign Out: everything shown closes, the subscription ends before the stop request (keepalive),
 // and the browser still remembers the device for the same person's next sign-in.
 r=await run('signed-out');
 assert.deepEqual(r.shown,[]);assert.equal(r.subscription,null);
 assert.deepEqual(r.sent.map(s=>[s.url,s.body,s.keepalive]),[['/api/v3/push/stop',{endpoint:'https://push.example/s1',reason:'signed_out'},true]]);
 assert.ok(r.log.indexOf('unsubscribe https://push.example/s1')<r.log.length,r.log.join());
 assert.equal(r.remembered.device,'d1');

 // Signed out or a guest here: the device pauses and says so once; the subscription stays.
 r=await run('pause');
 assert.deepEqual(r.sent.map(s=>[s.url,s.body.reason]),[['/api/v3/push/stop','left']]);
 assert.deepEqual(r.shown,['paused']);assert.equal(r.subscription,'https://push.example/s1');
 r=await run('pause-not-on');
 assert.deepEqual(r.shown,['chat-1'],'nothing changes when the device was not on');

 // Turning on: the permission question comes first, inside the tap; then the device is made and
 // the browser keeps its id and proof.
 r=await run('turn-on');
 assert.deepEqual(r.order,['asked before anything was awaited','returned']);
 assert.deepEqual(r.calls,[{path:'/push/devices',method:'POST',body:{subscription:{endpoint:'https://push.example/s1',keys:{p256dh:'p',auth:'a'}},key_id:'k1'}}]);
 assert.deepEqual(r.turned,{id:'d7',again:false});
 assert.deepEqual(r.remembered,{device:'d7',key:'AQID',key_id:'k1',proof:'p7'});
 // The device this browser had comes back with its proof, without a new device.
 r=await run('turn-on-again');
 assert.deepEqual(r.calls.map(c=>[c.path,c.method,c.body.id,c.body.proof]),[['/push/device','PUT','d1','p1']]);
 assert.deepEqual(r.turned,{id:'d1',again:true});assert.equal(r.remembered.proof,'p9');
 // A device the server stopped is turned on as new.
 r=await run('turn-on-stopped');
 assert.deepEqual(r.calls.map(c=>[c.path,c.method]),[['/push/device','PUT'],['/push/devices','POST']]);
 assert.deepEqual(r.turned,{id:'d8',again:false});assert.equal(r.remembered.stopped,undefined);
 // Refused: the server's text and status, and the subscription is not kept.
 r=await run('turn-on-refused');
 assert.deepEqual(r.error,{message:'This browser\u2019s subscription no longer works',status:409});
 assert.equal(r.subscription,null);assert.equal(r.remembered,null);
 // No permission: nothing is registered, subscribed or sent.
 for(const name of ['turn-on-denied','turn-on-unanswered']){
  r=await run(name);
  assert.deepEqual(r.error,{code:name==='turn-on-denied'?'denied':'unanswered'});
  assert.deepEqual([r.calls,r.sent,r.log],[[],[],['ask']]);
 }

 // A tap's message opens its chat only from this site's own notification worker, with a chat id.
 r=await run('tap-message');
 assert.deepEqual(r.opened,[['another worker',null],['another site',null],['no worker',null],['a bad chat id',null],['ours','abc-123']]);
 // Or one conversation with the team, and no other page.
 assert.equal(r.pages[1],'#/notifications/c-1');assert.notEqual(r.pages[0],'#/admin/users');

 // Turning off: the device is removed, then the subscription; the browser forgets the device.
 r=await run('turn-off');
 assert.deepEqual(r.calls,[{path:'/push/devices/d1',method:'DELETE',body:null}]);
 assert.equal(r.subscription,null);assert.equal(r.remembered,null);

 assert.deepEqual(errors,[]);
 console.log('device.js fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
