// The number beside the sidebar's Notifications link (web/shell/notification-count.js), in the real
// sidebar styles: what counts, the administrator dot, the phone's dot, and when it is read again.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../..',import.meta.url).pathname);
const FIXTURE='<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"></head><body><button class="sidebar-button" style="width:40px;height:40px"><span class="sidebar-button-dot"></span></button><nav id="sidebar-pins" style="width:220px"><button class="nav-item" data-href="#/notifications"><svg width="16" height="16"></svg><span class="nav-label">Notifications</span></button></nav></body></html>';
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end(FIXTURE);return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':'text/css');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const seen=page=>page.evaluate(()=>{const link=document.querySelector('.nav-item');return{number:link.querySelector('.nav-unread')?.textContent||'',dot:Boolean(link.querySelector('.nav-dot')),label:link.getAttribute('aria-label'),menu:getComputedStyle(document.querySelector('.sidebar-button-dot')).display!=='none',reads:window.reads};});
let browser;const errors=[];
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const [width,mobile] of [[1280,false],[390,true]]){
  const page=await browser.newPage({viewport:{width,height:800},isMobile:mobile,hasTouch:mobile});
  page.on('pageerror',e=>errors.push(e.message));
  await page.clock.install();
  await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
  await page.evaluate(async()=>{
   localStorage.setItem('webagent.push.caused.u1','[40]');
   window.reads=0;window.answer={notices:[41,40,39],agents:2,help:2,alerts:false,messages:{count:1,newest:null},announcements:{count:1,newest:null},team:null};
   window.fetch=async url=>{if(url!=='/api/v3/notifications/counts')throw Error('Unexpected '+url);window.reads+=1;return window.answer?new Response(JSON.stringify(window.answer)):new Response('{}',{status:503});};
   window.count=await import('/web/shell/notification-count.js');
   // Nobody signed in: nothing is asked.
   window.count.startNotificationCount({is_admin:false});
   window.count.startNotificationCount({user_id:'u1',csrf_token:'c'});
  });
  const until=async(number,reads)=>{await page.waitForFunction(([n,r])=>window.reads===r&&(document.querySelector('.nav-unread')?.textContent||'')===n,[number,reads]);return seen(page);};
  // Two entries of three (this browser caused one) two from agents, two people asking for help, one message and one announcement.
  assert.deepEqual(await until('8',1),{number:'8',dot:false,label:'Notifications, 8 unread',menu:true,reads:1});
  // A redrawn sidebar shows it again without asking.
  await page.evaluate(()=>{for(const old of document.querySelectorAll('.nav-unread'))old.remove();window.count.paintNotificationCount();window.count.paintNotificationCount();});
  assert.equal((await until('8',1)).reads,1);assert.equal(await page.locator('.nav-unread').count(),1);
  // A failed read keeps it; hidden asks nothing; back on screen asks at once.
  await page.evaluate(()=>{window.answer=null;});await page.clock.runFor(60000);await until('8',2);
  const hide=hidden=>page.evaluate(hidden=>{Object.defineProperty(document,'hidden',{configurable:true,value:hidden});document.dispatchEvent(new Event('visibilitychange'));},hidden);
  await hide(true);await page.clock.runFor(120000);assert.equal((await seen(page)).reads,2);
  // Administrator alerts are a dot, and leave the phone's menu button alone.
  await page.evaluate(()=>{window.answer={notices:[],help:0,alerts:true,messages:{count:0,newest:null},announcements:{count:0,newest:null},team:{count:0,newest:null}};});await hide(false);
  assert.deepEqual(await until('',3),{number:'',dot:true,label:'Notifications, unread administrator alerts',menu:false,reads:3});
  // After the page marked something read, and capped at 99+.
  await page.evaluate(()=>{window.answer={notices:Array.from({length:120},(_,i)=>100+i),help:0,alerts:true,messages:{count:0,newest:null},announcements:{count:0,newest:null},team:{count:3,newest:null}};window.dispatchEvent(new CustomEvent('v3-notices-read'));});
  assert.deepEqual(await until('99+',4),{number:'99+',dot:true,label:'Notifications, 123 unread, unread administrator alerts',menu:true,reads:4});
  // Stays inside the link; on the desktop icon rail the number alone sits on the icon.
  const inside=()=>page.evaluate(()=>{const a=document.querySelector('.nav-item').getBoundingClientRect(),b=document.querySelector('.nav-unread').getBoundingClientRect();return b.width>0&&b.left>=a.left&&b.right<=a.right+.5&&b.top>=a.top&&b.bottom<=a.bottom+.5;});
  assert.equal(await inside(),true);
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/count-'+width+'.png'});
  if(!mobile){await page.evaluate(()=>{document.body.classList.add('sidebar-collapsed');document.getElementById('sidebar-pins').style.width='48px';});
   assert.equal(await inside(),true);assert.equal(await page.locator('.nav-dot').isVisible(),false);
   if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/count-rail.png'});}
  await page.close();
 }
 assert.deepEqual(errors,[]);
 console.log('notification count fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
