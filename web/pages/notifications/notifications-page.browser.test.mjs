// The Notifications page (web/pages/notifications/notifications-page.js): device entries get
// their label, and the entry this browser caused (turning notifications on here, kept by
// web/push/caused.js) shows as read and does not count as unread here, only here. People asking
// for help come first until their request is gone. The number beside the sidebar link is the
// shell's (web/shell/notification-count.browser.test.mjs); the page only says when to read it again.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const FIXTURE='<!doctype html><html><head><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/pages/notifications/notifications.css"></head><body><meta name="viewport" content="width=device-width,initial-scale=1"><main id="tab-notifications"><div id="mount"></div></main></body></html>';
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end(FIXTURE);return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));

// The page part: the server's answers, what this browser keeps, then the page. `caused` is
// stored for `causedBy` (the person whose browser this is).
async function setup({caused,causedBy='u1',notices,help={requests:[],count:0}}){
 localStorage.clear();
 if(caused)localStorage.setItem('webagent.push.caused.'+causedBy,JSON.stringify(caused));
 const list=notices.map(n=>({severity:'info',created_at:1766400000,read_at:null,...n}));
 window.fixture={reads:0,list,help,checks:[],refuseCheck:false};
 window.fetch=async(url,options={})=>{
  if(url==='/api/v3/auth/me')return new Response(JSON.stringify({user_id:'u1',csrf_token:'c',is_admin:false,role:'user'}));
  if(url==='/api/v3/notices'){fixture.reads+=1;return new Response(JSON.stringify({notices:list,unread:list.filter(n=>n.read_at===null).length}));}
  if(url==='/api/v3/staff-requests')return fixture.help?new Response(JSON.stringify(fixture.help)):new Response('{}',{status:503});
  if(url==='/api/v3/notices/read'){for(const n of list)n.read_at=1766400200;return new Response('{"marked":1}');}
  if(url==='/api/v3/notices/check'&&(options.method||'GET')==='POST'){
   if(fixture.refuseCheck)return new Response('{}',{status:500});
   fixture.checks.push({body:JSON.parse(options.body),csrf:options.headers['x-csrf-token']});
   return new Response(JSON.stringify({requested:true}));
  }
  throw Error('Unexpected '+(options.method||'GET')+' '+url);
 };
 const {start}=await import('/web/pages/notifications/notifications-page.js');
 start(document.getElementById('mount'));
 await new Promise(r=>setTimeout(r,300));
}
// End of the page part.

const read=page=>page.evaluate(()=>({
 heading:document.querySelector('#mount h2')?.textContent,
 rows:[...document.querySelectorAll('#mount .alert-item')].map(row=>({read:row.dataset.read,button:Boolean(row.querySelector('button')),meta:row.querySelector('.alert-meta').textContent.split(' · ').pop()})),
 empty:document.querySelector('#mount .alerts-empty')?.textContent||null,
 news:document.querySelector('#mount .alerts-chat-news')?.textContent||null,
 links:[...document.querySelectorAll('#mount .alerts-chat-news a')].map(a=>a.getAttribute('href')),
 key:Boolean(document.querySelector('#mount .alerts-push-key')),
}));
const DEVICE={id:40,kind:'device',message:'Notifications were turned on for Chrome on Linux.'};
const STORAGE={id:39,kind:'storage_level',message:'Storage is nearly full.'};
let browser;const errors=[];
async function open(options,viewport={width:1000,height:700},isMobile=false){
 const page=await browser.newPage({viewport,isMobile,hasTouch:isMobile});
 if(options.help)await page.clock.install();
 page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
 await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
 const ready=page.evaluate(setup,options);if(options.help)await page.clock.runFor(400);await ready;
 return page;
}
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});

 // The browser that turned notifications on: its entry is read here and not counted.
 let page=await open({caused:[40],notices:[DEVICE,STORAGE]});
 let seen=await read(page);
 assert.equal(seen.heading,'Your notifications (1 unread)');
 assert.deepEqual(seen.rows,[{read:'true',button:false,meta:'Device'},{read:'false',button:true,meta:'Storage'}]);
 // A new entry found by web/push/caused.js redraws the page at once.
 const before=await page.evaluate(()=>fixture.reads);
 await page.evaluate(()=>window.dispatchEvent(new CustomEvent('v3-notices-changed')));await page.waitForTimeout(200);
 assert.equal(await page.evaluate(()=>fixture.reads),before+1);
 await page.close();

 // Another browser, or another person's entries kept here: counted as unread.
 for(const options of [{notices:[DEVICE,STORAGE]},{caused:[40],causedBy:'u2',notices:[DEVICE,STORAGE]}]){
  page=await open(options);seen=await read(page);
  assert.equal(seen.heading,'Your notifications (2 unread)',JSON.stringify(options));
  assert.deepEqual(seen.rows.map(r=>[r.read,r.button,r.meta]),[['false',true,'Device'],['false',true,'Storage']]);
  await page.close();
 }

 // Marking read tells the shell, once the server has it.
 page=await open({notices:[STORAGE]});
 await page.evaluate(()=>{fixture.told=0;window.addEventListener('v3-notices-read',()=>{fixture.told+=1;});});
 await page.getByRole('button',{name:'Mark read',exact:true}).click();
 await page.waitForFunction(()=>document.querySelector('#mount h2').textContent==='Your notifications');
 assert.equal(await page.evaluate(()=>fixture.told),1);
 await page.close();

 // Already read on another device: nothing changes.
 page=await open({caused:[40],notices:[{...DEVICE,read_at:1766400100}]});
 seen=await read(page);assert.equal(seen.heading,'Your notifications');
 await page.close();

 // Nothing yet: the empty text names device changes too.
 page=await open({notices:[]});
 seen=await read(page);
 assert.equal(seen.empty,'Nothing new. Security warnings about your account, storage warnings, automatic cleanups and changes to your devices appear here.');
 // News from chats goes to devices: one line says so, with the chat list and the section.
 assert.equal(seen.news,'News from your chats is not kept here. Chats that need you are marked in the chat list. Open the chat list \u00b7 Notifications on your devices');
 assert.deepEqual(seen.links,['#/sessions','#/account']);
 // The new-key button is for administrators only.
 assert.equal(seen.key,false);
 await page.close();

 // People asking for help: first on the page, text shown as text.
 const requests=[{session_id:'chat 1',agent:{id:'a1',name:'Basil'},person:'Maria Holm',requested_at:1766400000,reason:'<b>Refund</b> over the limit'},
  {session_id:'chat 2',agent:{id:'a1',name:'Basil'},person:'Tom',requested_at:1766300000,reason:null}];
 for(const mobile of [false,true]){
  page=await open({notices:[STORAGE],help:{requests,count:2}},mobile?{width:390,height:844}:{width:1200,height:800},mobile);
  const titles=()=>page.locator('#mount h2').allTextContents();
  assert.deepEqual(await titles(),['People asking for help (2)','Your notifications (1 unread)']);
  const rows=page.locator('.alerts-help-requests .alert-item');
  assert.deepEqual(await rows.locator('.alert-message').allTextContents(),['Maria Holm asks for help with Basil','Tom asks for help with Basil']);
  assert.equal(await rows.first().locator('.alert-reason').textContent(),'Reason: <b>Refund</b> over the limit');assert.equal(await rows.locator('b').count(),0);
  assert.equal(await rows.nth(1).locator('.alert-reason').count(),0);
  assert.equal(await rows.getByRole('button',{name:'Mark read'}).count(),0);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'nothing spills sideways');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/notifications-'+(mobile?'phone':'desktop')+'.png',fullPage:true});
  // The ordinary opening of a chat; the join question belongs to it.
  await rows.first().getByRole('button',{name:'Open chat'}).click();
  assert.equal(await page.evaluate(()=>window.__webagentOpenSession),'chat 1');
  // Hidden: nothing is read. Back on screen: read at once. A failed read keeps what is known.
  const hide=hidden=>page.evaluate(hidden=>{Object.defineProperty(document,'hidden',{configurable:true,value:hidden});document.dispatchEvent(new Event('visibilitychange'));},hidden);
  const reads=()=>page.evaluate(()=>fixture.reads);
  await hide(true);const count=await reads();await page.clock.runFor(61000);assert.equal(await reads(),count);
  await page.evaluate(()=>{fixture.help=null;});await hide(false);await page.waitForFunction(n=>fixture.reads===n+1,count);
  assert.deepEqual(await titles(),['People asking for help (2)','Your notifications (1 unread)']);
  // Someone joined: gone at the next minute.
  await page.evaluate(()=>{fixture.help={requests:[],count:0};});await page.clock.runFor(61000);
  await page.waitForFunction(()=>!document.querySelector('.alerts-help-requests'));
  await page.close();
 }
 // Model problems: Check now is on the inactive entry only, and calls the server once.
 const modelRows=[
  {id:41,kind:'model_inactive',severity:'warning',message:'Default subscription is not working (usage limit reached).',action:'check_model'},
  {id:42,kind:'model_closed',severity:'info',message:'Default subscription was revoked. It is no longer checked.',read_at:1766400100},
  {id:43,kind:'model_recovered',severity:'info',message:'Default subscription is working again.',read_at:1766400100},
 ];
 page=await open({notices:modelRows});
 const kinds=await page.locator('#mount .alert-item .alert-meta').allTextContents();
 assert.deepEqual(kinds.map(t=>t.split(' · ').pop()),['Model inactive','Model closed','Model recovered']);
 assert.equal(await page.getByRole('button',{name:'Check now'}).count(),1);
 await page.locator('#mount .alert-item').first().getByRole('button',{name:'Check now'}).click();
 await page.waitForFunction(()=>fixture.checks.length===1);
 assert.deepEqual(await page.evaluate(()=>fixture.checks),[{body:{id:41},csrf:'c'}]);
 assert.equal(await page.locator('#mount .alert-item').first().getByRole('button',{name:'Checking…'}).isDisabled(),true);
 await page.close();
 // A refused check brings the button back with its error.
 page=await open({notices:[modelRows[0]]});
 await page.evaluate(()=>{fixture.refuseCheck=true;});
 await page.getByRole('button',{name:'Check now'}).click();
 await page.waitForFunction(()=>[...document.querySelectorAll('button')].some(b=>b.textContent==='Could not check the model'));
 assert.equal(await page.getByRole('button',{name:'Could not check the model'}).isDisabled(),false);
 await page.close();
 assert.deepEqual(errors,[]);
 console.log('notifications page fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
