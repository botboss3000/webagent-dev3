// Manage account, Notifications (web/pages/account/push-devices.js): each
// situation's text, turning on, a test, removing another device and turning off, tapped with a
// real mouse at 360 px and on a computer, in the dark and the light theme. The browser's push
// parts and the server are fakes in the page.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import {brand} from '../../shared-assets/brand/brand.js';
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','components/list/list.css','components/button/button.css', 'components/config-controls/config-controls.css','components/config-rows/config-rows.css','pages/account/account.css'];
const FIXTURE='<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>'<link rel="stylesheet" href="/web/'+c+'">').join('')+'</head><body style="background:var(--bg-0)"><div id="tab-account"><div class="account-page"><div id="account-push" class="account-section" hidden></div></div></div></body></html>';
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end(FIXTURE);return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));

// The page part: fakes for the browser and the server, then the section. `options`: guest,
// available, staffOnly, refuseStatus (GET /push), permission, asked (the answer to the question), iphone,
// installed, remembered (what this browser keeps), subscribed, devices.
async function setup(options){
 const now=Math.floor(Date.now()/1000),day=86400;
 const b64=bytes=>btoa(String.fromCharCode(...bytes)).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
 localStorage.clear();
 if(options.remembered)localStorage.setItem('webagent.push.u1',JSON.stringify(options.remembered));
 if(options.iphone){Object.defineProperty(navigator,'userAgent',{configurable:true,get:()=>'Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 Version/17.4 Mobile/15E148 Safari/604.1'});}
 if(options.installed)Object.defineProperty(navigator,'standalone',{configurable:true,get:()=>true});
 if(options.iphone&&!options.installed)delete window.PushManager;
 let subscription=null,made=0,permission=options.permission||'default';
 const subscribe=key=>{made+=1;const endpoint='https://push.example/s'+made;const sub={endpoint,key,toJSON:()=>({endpoint,keys:{p256dh:'p',auth:'a'}}),unsubscribe:async()=>{if(subscription===sub)subscription=null;return true;}};return sub;};
 if(options.subscribed)subscription=subscribe('AQID');
 const registration={active:{},update:async()=>{},pushManager:{subscribe:async o=>{subscription=subscription||subscribe(b64(o.applicationServerKey));return subscription;},getSubscription:async()=>subscription},getNotifications:async()=>[],showNotification:async()=>{}};
 let registered=Boolean(options.remembered);
 navigator.serviceWorker.register=async()=>{registered=true;return registration;};
 navigator.serviceWorker.getRegistration=async()=>(registered?registration:undefined);
 Object.defineProperty(Notification,'permission',{configurable:true,get:()=>permission});
 Notification.requestPermission=()=>{permission=options.asked||'granted';return Promise.resolve(permission);};
 const f=window.fixture={calls:[],refuse:{},notices:[{id:3,kind:'storage_level',severity:'info',message:'Storage',created_at:now-day,read_at:now}],
  devices:options.devices||[
   {id:'d-iphone',name:'Safari on iPhone',on:true,created_at:Math.floor(new Date(2026,11,3,12).getTime()/1000),opened_at:now-day,last_result:null},
   {id:'d-android',name:'Chrome on Android',on:false,created_at:now-9*day,opened_at:now-8*day,last_result:null}],
  subscribed:()=>Boolean(subscription)};
 const request=async(path,method='GET',body)=>{
  f.calls.push({path,method,body:body===undefined?null:JSON.parse(JSON.stringify(body))});
  const refusal=f.refuse[method+' '+path.replace(/\/d-[^/]+$/,'/ID')];
  if(refusal)throw Object.assign(Error(refusal.error),{status:refusal.status});
  if(path==='/push'){
   if(options.refuseStatus)throw Object.assign(Error('Notifications on your devices need your own sign-in'),{status:options.refuseStatus});
   if(options.account)return {available:false,account:true};
   return options.available===false?{available:false}:{available:true,key:'AQID',key_id:'k1',finished_after_seconds:120,staff_only:Boolean(options.staffOnly),devices:JSON.parse(JSON.stringify(f.devices))};
  }
  if(path==='/notices')return {notices:JSON.parse(JSON.stringify(f.notices)),unread:f.notices.filter(n=>n.read_at===null).length};
  if(path==='/push/devices'&&method==='POST'){
   const id='d-here';f.devices.unshift({id,name:'Chrome on Linux',on:true,created_at:now,opened_at:now,last_result:null});
   f.notices.unshift({id:40,kind:'device',severity:'info',message:'Notifications were turned on for Chrome on Linux.',created_at:now,read_at:null});
   return {state:'on',id,proof:'proof-'+id};
  }
  if(path==='/push/device'&&method==='PUT'){
   const device=f.devices.find(d=>d.id===body.id);
   if(device&&body.proof==='proof-'+device.id){device.on=true;return {state:'on',id:device.id};}
   return {state:'stopped'};
  }
  const id=decodeURIComponent((path.match(/^\/push\/devices\/([^/]+)$/)||[])[1]||'');
  if(id&&method==='PATCH')return {sent:true};
  if(id&&method==='DELETE'){f.devices=f.devices.filter(d=>d.id!==id);return {};}
  throw Error('Unexpected '+method+' '+path);
 };
 const {mountPushDevices}=await import('/web/pages/account/push-devices.js');
 mountPushDevices(document.getElementById('account-push'),request,options.guest?{user_id:'u1',role:'guest',csrf_token:'c'}:{user_id:'u1',role:'user',csrf_token:'c'});
 await new Promise(r=>setTimeout(r,300));
}
// End of the page part.

const HELP={
 sent:'You should have just received a notification. If not, allow notifications for this browser in your phone\u2019s or computer\u2019s settings.',
 denied:'Your browser blocks notifications from this site. Allow them in the browser\u2019s site settings, then reload this page.',
 deniedApp:`Open the iPhone\u2019s Settings, then Notifications, then ${brand.name}, and allow notifications.`,
 homeScreen:`On iPhone and iPad, first add ${brand.name} to the Home Screen: tap Share, then Add to Home Screen. Open it from there and turn notifications on.`,
 unanswered:'Look for a bell in the address bar and choose Allow, then tap Turn on again.',
 stopped:'Notifications stopped on this device.',
 again:'Notifications are on again for this device.',
 failed:'The last notification could not be delivered.',
 elsewhere:`Stopped. Open ${brand.name} there to start again.`,
};
let browser;const errors=[];
async function open(options,viewport={width:1200,height:850}){
 const touch=viewport.width<800,page=await browser.newPage({viewport,hasTouch:touch,isMobile:touch});
 page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
 await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
 await page.evaluate(setup,options);
 return page;
}
const section=page=>page.evaluate(()=>{const s=document.getElementById('account-push');return {hidden:s.hidden,said:s.querySelector('[role=status]')?.textContent||'',text:s.innerText.replace(/\n{2,}/g,'\n'),buttons:[...s.querySelectorAll('button')].map(b=>b.textContent)};});
const calls=page=>page.evaluate(()=>fixture.calls.filter(c=>c.path!=='/notices'));
/** Tap the button labelled `label` (in the row naming `row`, if given) with a real mouse. */
async function tap(page,label,row=''){
 const point=await page.evaluate(([label,row])=>{
  const button=[...document.querySelectorAll('#account-push button')].find(b=>b.textContent===label&&(!row||b.closest('.cfr-row')?.innerText.includes(row)));
  if(!button)return null;
  button.scrollIntoView({block:'center'});const r=button.getBoundingClientRect();const x=r.x+r.width/2,y=r.y+r.height/2;
  return {x,y,hit:document.elementFromPoint(x,y)===button};
 },[label,row]);
 assert.ok(point,'no button '+label+' '+row);assert.ok(point.hit,'the button '+label+' is under the point tapped');
 await page.mouse.click(point.x,point.y);await page.waitForTimeout(500);
}
/** The section fits the width, its buttons are 44 px tall where they are touched, and its text reads against its background.
 *  Measure at least 0.3 s after a theme change: the buttons' colours change over 0.15 s. */
async function fits(page,what){
 const layout=await page.evaluate(()=>{
  const s=document.getElementById('account-push'),box=s.getBoundingClientRect();
  // Any CSS colour (the theme mixes colours in oklab) as the RGB a canvas paints for it.
  const paint=document.createElement('canvas').getContext('2d',{willReadFrequently:true});
  const rgb=v=>{paint.clearRect(0,0,1,1);paint.fillStyle='#000';paint.fillStyle=v;paint.fillRect(0,0,1,1);return [...paint.getImageData(0,0,1,1).data].slice(0,3);};
  const lum=c=>{const [r,g,b]=c.map(x=>{x/=255;return x<=0.03928?x/12.92:((x+0.055)/1.055)**2.4;});return 0.2126*r+0.7152*g+0.0722*b;};
  const contrast=(a,b)=>{const [x,y]=[lum(rgb(a)),lum(rgb(b))].sort((m,n)=>n-m);return (x+0.05)/(y+0.05);};
  const back=getComputedStyle(document.body).backgroundColor;
  return {overflow:s.scrollWidth-s.clientWidth,right:box.right,width:innerWidth,tall:matchMedia('(pointer: coarse)').matches?44:32,
   buttons:[...s.querySelectorAll('button')].map(b=>{const r=b.getBoundingClientRect();return {label:b.textContent,height:r.height,right:r.right,contrast:contrast(getComputedStyle(b).color,getComputedStyle(b).backgroundColor==='rgba(0, 0, 0, 0)'?back:getComputedStyle(b).backgroundColor)};}),
   text:[...s.querySelectorAll('p,span,h3')].filter(n=>n.textContent).map(n=>({text:n.textContent.slice(0,30),contrast:contrast(getComputedStyle(n).color,back),right:n.getBoundingClientRect().right}))};
 });
 assert.ok(layout.overflow<=1,what+': nothing sticks out sideways '+layout.overflow);
 assert.ok(layout.right<=layout.width+1,what+': the section fits the screen');
 for(const b of layout.buttons){assert.ok(b.height>=layout.tall,what+': '+b.label+' is '+b.height+' px tall');assert.ok(b.right<=layout.width,what+': '+b.label+' fits');assert.ok(b.contrast>=3,what+': '+b.label+' contrast '+b.contrast.toFixed(2));}
 for(const t of layout.text){assert.ok(t.contrast>=3,what+': "'+t.text+'" contrast '+t.contrast.toFixed(2));assert.ok(t.right<=layout.right+1,what+': "'+t.text+'" stays inside');}
}
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});

 // A computer, dark theme: turn on, test, a refused test, remove another device.
 let page=await open({permission:'default'});
 let s=await section(page);
 assert.equal(s.hidden,false);
 assert.match(s.text,/turn it on only on a device of your own\./);
 // The date in the browser's own language: "3 December" or "December 3".
 assert.match(s.text,/Safari on iPhone\nTurned on (3 December|December 3) · last opened yesterday/);
 assert.match(s.text,new RegExp('Chrome on Android\\n'+HELP.elsewhere));
 assert.deepEqual(s.buttons,['Turn on for this device','Remove','Remove']);
 await fits(page,'computer, dark, off');
 await tap(page,'Turn on for this device');
 s=await section(page);
 assert.ok(s.text.includes('This device\n'+HELP.sent),s.text);
 assert.deepEqual(s.buttons,['Send a test','Turn off','Remove','Remove']);
 assert.deepEqual((await calls(page)).filter(c=>c.method!=='GET').map(c=>[c.method,c.path,c.body.key_id]),[['POST','/push/devices','k1']]);
 assert.deepEqual(await page.evaluate(()=>JSON.parse(localStorage.getItem('webagent.push.caused.u1'))),[40],'the entry this browser caused is kept');
 assert.equal(await page.evaluate(()=>JSON.parse(localStorage.getItem('webagent.push.u1')).proof),'proof-d-here');
 await fits(page,'computer, dark, on');
 // The seven switches of this device; one change sends all of them.
 const switches=await page.evaluate(()=>[...document.querySelectorAll('#account-push input[type=checkbox]')].map(i=>[i.getAttribute('aria-label'),i.checked]));
 assert.deepEqual(switches,[['Needs your approval or an answer',true],['Failed or stopped',true],['Continued by itself after a limit or missing credit',true],['Finished, for runs over 2 minutes',true],['Reminders and scheduled tasks',true],['Model problem',true],['Messages from the team',true]]);
 const toggle=await page.evaluate(()=>{const i=[...document.querySelectorAll('#account-push input[type=checkbox]')][3];const t=i.closest('label');t.scrollIntoView({block:'center'});const r=t.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};});
 await page.mouse.click(toggle.x,toggle.y);await page.waitForTimeout(400);
 assert.deepEqual((await calls(page)).at(-1),{path:'/push/devices/d-here',method:'PATCH',body:{switches:{needs_you:true,stopped:true,resumed:true,finished:false,scheduled:true,model_problem:true,messages:true}}});
 await tap(page,'Send a test');
 assert.ok((await section(page)).said.endsWith('Test notification sent.'));
 assert.deepEqual((await calls(page)).at(-2),{path:'/push/devices/d-here',method:'PATCH',body:{test:true}});
 await page.evaluate(()=>{fixture.refuse['PATCH /push/devices/ID']={status:429,error:'Too many test notifications. Try again in an hour.'};});
 await tap(page,'Send a test');
 assert.ok((await section(page)).said.endsWith('Too many test notifications. Try again in an hour.'),'the server\u2019s own text');
 await page.evaluate(()=>{fixture.refuse={};});
 await tap(page,'Remove','Chrome on Android');
 s=await section(page);
 assert.ok(!s.text.includes('Chrome on Android'));assert.deepEqual(s.buttons,['Send a test','Turn off','Remove']);
 assert.ok((await calls(page)).some(c=>c.method==='DELETE'&&c.path==='/push/devices/d-android'));

 // A narrow window, light theme: the same section fits 360 px; Turn off forgets the device here.
 await page.setViewportSize({width:360,height:740});
 await page.evaluate(()=>document.body.classList.add('light-mode'));await page.waitForTimeout(300);
 await fits(page,'narrow window, light, on');
 await tap(page,'Turn off');
 s=await section(page);
 assert.deepEqual(s.buttons,['Turn on for this device','Remove']);
 assert.equal(await page.evaluate(()=>localStorage.getItem('webagent.push.u1')),null);
 assert.equal(await page.evaluate(()=>fixture.subscribed()),false);
 await fits(page,'narrow window, light, off');
 await page.evaluate(()=>document.body.classList.remove('light-mode'));await page.waitForTimeout(300);
 await fits(page,'narrow window, dark, off');
 await page.close();

 // The last notification failed: said under This device.
 page=await open({permission:'granted',subscribed:true,remembered:{device:'d-here',key:'AQID',key_id:'k1',proof:'proof-d-here'},
  devices:[{id:'d-here',name:'Chrome on Linux',on:true,created_at:1,opened_at:1,last_result:'gone'}]});
 s=await section(page);
 assert.ok(s.text.includes(HELP.failed),s.text);assert.deepEqual(s.buttons,['Send a test','Turn off']);
 await page.close();

 // The same on a phone, with every switch and button at touch size.
 page=await open({permission:'granted',subscribed:true,remembered:{device:'d-here',key:'AQID',key_id:'k1',proof:'proof-d-here'},
  devices:[{id:'d-here',name:'Chrome on Android',on:true,created_at:1,opened_at:1,last_result:null},{id:'d-other',name:'Safari on iPhone',on:true,created_at:1,opened_at:1,last_result:'gone'}]},{width:360,height:740});
 assert.equal(await page.evaluate(()=>matchMedia('(pointer: coarse)').matches),true,'a touch screen');
 await fits(page,'phone, dark, on');
 await page.evaluate(()=>document.body.classList.add('light-mode'));await page.waitForTimeout(300);
 await fits(page,'phone, light, on');
 await page.close();

 // Outside the audience, but owner or Operator of an agent: only its help requests, no switches.
 for(const viewport of [{width:390,height:844},{width:1200,height:850}]){
  const what='staff only, '+viewport.width+' px';
  page=await open({permission:'default',staffOnly:true,devices:[]},viewport);
  s=await section(page);
  assert.ok(s.text.startsWith('You get a notification when someone in one of your agents\u2019 chats asks for a person.'),s.text);
  assert.ok(!s.text.includes('a long run ends'),s.text);assert.deepEqual(s.buttons,['Turn on for this device']);
  await tap(page,'Turn on for this device');
  s=await section(page);
  assert.deepEqual(s.buttons,['Send a test','Turn off']);
  assert.equal(await page.locator('#account-push input[type=checkbox]').count(),0,'no choices for other kinds');
  await fits(page,what);
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/push-staff-'+viewport.width+'.png'});
  await page.close();
 }

 // Stopped here: Turn on again brings the same device back with its proof, without a new
 // device or a new Notifications page entry.
 page=await open({permission:'granted',remembered:{device:'d-here',key:'AQID',key_id:'k1',proof:'proof-d-here',stopped:true},
  devices:[{id:'d-here',name:'Chrome on Linux',on:false,created_at:1,opened_at:1,last_result:null}]});
 s=await section(page);
 assert.ok(s.text.includes(HELP.stopped),s.text);assert.deepEqual(s.buttons,['Turn on again']);
 await tap(page,'Turn on again');
 s=await section(page);
 assert.ok(s.text.includes(HELP.again),s.text);
 assert.deepEqual((await calls(page)).filter(c=>c.method!=='GET').map(c=>[c.method,c.path,c.body.id,c.body.proof]),[['PUT','/push/device','d-here','proof-d-here']]);
 assert.equal(await page.evaluate(()=>localStorage.getItem('webagent.push.caused.u1')),null);
 await page.close();

 // The question was closed, or a refusal: the text says what to do, and nothing is kept.
 page=await open({permission:'default',asked:'default'});
 await tap(page,'Turn on for this device');
 s=await section(page);
 assert.ok(s.said.endsWith(HELP.unanswered),s.text);assert.equal(s.buttons[0],'Turn on for this device');
 assert.deepEqual((await calls(page)).filter(c=>c.method!=='GET'),[]);
 await page.evaluate(()=>{fixture.refuse['POST /push/devices']={status:409,error:'This browser\u2019s subscription no longer works. Turn notifications on again.'};});
 await page.evaluate(()=>{Notification.requestPermission=()=>Promise.resolve('granted');});
 await tap(page,'Turn on for this device');
 s=await section(page);
 assert.ok(s.said.endsWith('This browser\u2019s subscription no longer works. Turn notifications on again.'),s.text);
 assert.equal(await page.evaluate(()=>fixture.subscribed()),false);
 await page.close();

 // What this browser cannot do, each with its own text and no button.
 for(const [options,text] of [[{permission:'denied'},HELP.denied],[{permission:'denied',iphone:true,installed:true},HELP.deniedApp],[{iphone:true},HELP.homeScreen]]){
  page=await open(options,{width:360,height:740});
  s=await section(page);
  assert.ok(s.text.includes(text),JSON.stringify(options)+': '+s.text);
  assert.deepEqual(s.buttons,['Remove','Remove'],'only the other devices can be removed');
  await fits(page,'phone, '+JSON.stringify(options));
  await page.close();
 }

 // Not shown: the setting leaves this person out, the server refuses (a guest while not
 // every account gets notifications).
 for(const options of [{available:false},{refuseStatus:403},{guest:true,refuseStatus:403}]){
  page=await open(options);
  s=await section(page);
  assert.equal(s.hidden,true,JSON.stringify(options));
  await page.close();
 }
 // A guest while every account gets notifications: only that an account would.
 page=await open({guest:true,account:true},{width:360,height:740});
 s=await section(page);
 assert.equal(s.hidden,false);
 assert.equal(s.text.trim(),'Create an account to get notifications on your devices.');
 assert.deepEqual(s.buttons,[]);
 await page.close();
 assert.deepEqual(errors,[]);
 console.log('push-devices fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
