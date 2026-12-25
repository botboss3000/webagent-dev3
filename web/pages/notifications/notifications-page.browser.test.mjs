// The Notifications page (web/pages/notifications/notifications-page.js): device entries get
// their label, and the entry this browser caused (turning notifications on here, kept by
// web/push/caused.js) shows as read and does not count as unread here, only here.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const FIXTURE='<!doctype html><html><head><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/pages/notifications/notifications.css"></head><body><button id="tab-button-notifications">Notifications</button><main id="mount"></main></body></html>';
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end(FIXTURE);return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));

// The page part: the server's answers, what this browser keeps, then the page. `caused` is
// stored for `causedBy` (the person whose browser this is).
async function setup({caused,causedBy='u1',notices}){
 localStorage.clear();
 if(caused)localStorage.setItem('webagent.push.caused.'+causedBy,JSON.stringify(caused));
 const list=notices.map(n=>({severity:'info',created_at:1766400000,read_at:null,...n}));
 window.fixture={reads:0,list};
 window.fetch=async(url,options={})=>{
  if(url==='/api/v3/auth/me')return new Response(JSON.stringify({user_id:'u1',csrf_token:'c',is_admin:false,role:'user'}));
  if(url==='/api/v3/notices'){fixture.reads+=1;return new Response(JSON.stringify({notices:list,unread:list.filter(n=>n.read_at===null).length}));}
  throw Error('Unexpected '+(options.method||'GET')+' '+url);
 };
 const {start}=await import('/web/pages/notifications/notifications-page.js');
 start(document.getElementById('mount'));
 await new Promise(r=>setTimeout(r,300));
}
// End of the page part.

const read=page=>page.evaluate(()=>({
 heading:document.querySelector('#mount h2')?.textContent,
 badge:document.querySelector('#tab-button-notifications .alerts-badge')?.hidden?'':document.querySelector('#tab-button-notifications .alerts-badge')?.textContent,
 rows:[...document.querySelectorAll('#mount .alert-item')].map(row=>({read:row.dataset.read,button:Boolean(row.querySelector('button')),meta:row.querySelector('.alert-meta').textContent.split(' · ').pop()})),
 empty:document.querySelector('#mount .alerts-empty')?.textContent||null,
 news:document.querySelector('#mount .alerts-chat-news')?.textContent||null,
 links:[...document.querySelectorAll('#mount .alerts-chat-news a')].map(a=>a.getAttribute('href')),
 key:Boolean(document.querySelector('#mount .alerts-push-key')),
}));
const DEVICE={id:40,kind:'device',message:'Notifications were turned on for Chrome on Linux.'};
const STORAGE={id:39,kind:'storage_level',message:'Storage is nearly full.'};
let browser;const errors=[];
async function open(options){
 const page=await browser.newPage({viewport:{width:1000,height:700}});
 page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
 await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
 await page.evaluate(setup,options);
 return page;
}
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});

 // The browser that turned notifications on: its entry is read here and not counted.
 let page=await open({caused:[40],notices:[DEVICE,STORAGE]});
 let seen=await read(page);
 assert.equal(seen.heading,'Your notifications (1 unread)');assert.equal(seen.badge,'1');
 assert.deepEqual(seen.rows,[{read:'true',button:false,meta:'Device'},{read:'false',button:true,meta:'Storage'}]);
 // A new entry found by web/push/caused.js redraws the page at once.
 const before=await page.evaluate(()=>fixture.reads);
 await page.evaluate(()=>window.dispatchEvent(new CustomEvent('v3-notices-changed')));await page.waitForTimeout(200);
 assert.equal(await page.evaluate(()=>fixture.reads),before+1);
 await page.close();

 // Another browser, or another person's entries kept here: counted as unread.
 for(const options of [{notices:[DEVICE,STORAGE]},{caused:[40],causedBy:'u2',notices:[DEVICE,STORAGE]}]){
  page=await open(options);seen=await read(page);
  assert.equal(seen.heading,'Your notifications (2 unread)',JSON.stringify(options));assert.equal(seen.badge,'2');
  assert.deepEqual(seen.rows.map(r=>[r.read,r.button,r.meta]),[['false',true,'Device'],['false',true,'Storage']]);
  await page.close();
 }

 // Already read on another device: nothing changes.
 page=await open({caused:[40],notices:[{...DEVICE,read_at:1766400100}]});
 seen=await read(page);assert.equal(seen.heading,'Your notifications');assert.equal(seen.badge,'');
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
 assert.deepEqual(errors,[]);
 console.log('notifications page fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
