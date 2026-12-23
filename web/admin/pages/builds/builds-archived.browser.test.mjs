import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// Issue #397: a list read that never answers must not freeze the Builds page. The read gives up after 15 s and
// the poll goes on; an answer over 30 s old says so with its time and turns the actions off; coming back online
// reads at once; and a task the broker stops listing (released or abandoned) leaves no "Ready to release" card.
// Without the time limit the second read hangs, `loading` stays true and no later read is ever sent.
// Issue #398: the Archived tasks list. Restore asks first with the plain sentence, posts once to the administrator
// route, then shows the new task's name and the sentence to paste into a chat; a raw archive has no button.
let posts=0;
const answer=()=>({jobs:[],scheduler:{tasks:[]},resources:{},leftovers:[],board:{notes:[]},synchronization:null,
 archived_tasks:[
  {id:'popovers-task-63870b478d1f',task:'popovers-task',summary:'Viewport-aware popovers [origin=claude-code; session=Popover fixes; session_id=x]',
   archived_at:1797990000,restored_as:null,files:2,restore:'buildctl restore-task popovers-task-63870b478d1f'},
  {id:'old-ui-task-raw-0226c69ed339',task:'old-ui-task',summary:'Old chat edits',archived_at:1797980000,restored_as:null,files:4,
   restore:'by hand: /archive/old-ui-task-raw-0226c69ed339'},
  {id:'misfit-task-1234567890ab',task:'misfit-task',summary:'Edits that no longer fit',archived_at:1797970000,restored_as:'misfit-task-r1',
   restored_ok:false,files:1,restore:'buildctl restore-task misfit-task-1234567890ab'},
  {id:'closed-again-task-aaaaaaaaaaaa',task:'closed-again-task',summary:'Restored once, then abandoned',archived_at:1797960000,
   restored_as:'closed-again-task-r1',restored_open:false,files:3,restore:'buildctl restore-task closed-again-task-aaaaaaaaaaaa'},
  {id:'ancient-task-bbbbbbbbbbbb',task:'ancient-task',summary:'Archived long ago',archived_at:1790000000,older:true,files:2,
   restore:'buildctl restore-task ancient-task-bbbbbbbbbbbb'}]});
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply(answer());return;}
 if(url.pathname==='/api/v3/admin/builds/archived/closed-again-task-aaaaaaaaaaaa/restore'&&req.method==='POST'){reply({task_id:null,status:'not_restored',restored:false,archive_id:'closed-again-task-aaaaaaaaaaaa',patch_path:'/archive/closed-again-task-aaaaaaaaaaaa/patch.diff',message:'The saved edits no longer fit the current code, so no task was opened. The archive is kept: a chat can redo the change from /archive/closed-again-task-aaaaaaaaaaaa/patch.diff (base: baseline.tar beside it).'});return;}
 if(url.pathname==='/api/v3/admin/builds/archived/popovers-task-63870b478d1f/restore'&&req.method==='POST'){posts++;await new Promise(r=>setTimeout(r,300));reply({task_id:'popovers-task-r1',status:'open',restored:true,archive_id:'popovers-task-63870b478d1f'});return;}
 if(url.pathname==='/api/v3/models/agents'){reply({agents:[],caller_id:'admin',can_create_agent:true});return;}
 if(url.pathname==='/api/v3/admin/configuration/build_audit'){reply({id:'build_audit',config:{},digest:'d'});return;}
 if(url.pathname.startsWith('/api/')){reply({});return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<link rel="stylesheet" href="/web/admin/pages/builds/builds.css">'+
   '<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0}</style>'+
   '<section id="tab-builds"></section>'+
   '<script type="module">import {mountBuilds} from "/web/admin/pages/builds/builds.js";mountBuilds(document.querySelector("#tab-builds"));</script>');
  return;
 }
 try{
  const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
  res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('{}');}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const base='http://127.0.0.1:'+server.address().port;

async function until(page,check,what){
 for(let i=0;i<100;i++){if(await page.evaluate(check))return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  posts=0;
  const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1280,height:800}});
  await page.goto(base+'/fixture');
  await until(page,()=>Boolean(document.querySelector('.build-archived')&&!document.querySelector('.build-archived').hidden),'the archived list');
  await page.evaluate(()=>{document.querySelectorAll('details').forEach(d=>{d.open=true;});});
  const rows=await page.evaluate(()=>[...document.querySelectorAll('.build-archived-row')].map(r=>({text:r.innerText,buttons:[...r.querySelectorAll('button')].map(b=>b.textContent)})));
  assert.equal(rows.length,4,'older archive hidden until Show older');
  assert.match(rows[3].text,/Restored before as closed-again-task-r1; that task was closed/);assert.deepEqual(rows[3].buttons,['Restore']);
  await page.evaluate(()=>document.querySelector('.build-archived-more button').click());
  assert.equal(await page.evaluate(()=>document.querySelectorAll('.build-archived-row').length),5,'Show older lists it');
  await page.evaluate(()=>document.querySelector('.build-archived-more button').click());
  assert.match(rows[2].text,/did not apply/);assert.match(rows[2].text,/archive is kept unchanged in build-jobs\/coordination\/archived-tasks\/misfit-task-1234567890ab/);assert.deepEqual(rows[2].buttons,[]);
  assert.match(rows[0].text,/popovers-task/);assert.match(rows[0].text,/Session: Popover fixes/);assert.match(rows[0].text,/2 files/);
  assert.deepEqual(rows[0].buttons,['Restore']);
  assert.deepEqual(rows[1].buttons,[]);assert.match(rows[1].text,/restore by hand from \/archive\/old-ui-task-raw/);
  // Measured real-mouse clicks (AGENTS.md: locator.click re-scrolls on phones).
  const press=async selector=>{const p=await page.evaluate(sel=>{const b=document.querySelector(sel);b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();
   const x=r.x+r.width/2,y=r.y+r.height/2;return {x,y,hit:document.elementFromPoint(x,y)===b};},selector);assert.equal(p.hit,true,selector);await page.mouse.click(p.x,p.y);};
  await press('.build-archived-row[data-archive="popovers-task-63870b478d1f"] button[data-queue="restore"]');
  const ask=await page.evaluate(()=>document.querySelector('.build-archived-row .tp-control-ask p').textContent);
  assert.equal(ask,'Restore popovers-task (Popover fixes)? It opens again with its saved edits. To continue it, paste the copied text into a chat that can edit the app. If no chat takes it over within 7 days, it is archived again.');
  await press('.build-archived-row button[data-queue="yes"]');
  await page.evaluate(()=>document.querySelector('.build-archived-row button[data-queue="yes"]')?.click());  // a second press while busy
  await until(page,()=>/Restored as popovers-task-r1/.test(document.querySelector('.build-archived-row').innerText),'the restored name');
  assert.equal(posts,1,'one restore request');
  const hand=await page.evaluate(()=>{const s=document.querySelector('.build-archived-sentence');const r=s.getBoundingClientRect();
   return {text:s.textContent,right:r.right,width:innerWidth,scroll:document.documentElement.scrollWidth,copy:Boolean(document.querySelector('.build-archived-row button[data-queue="copy"]'))};});
  assert.equal(hand.text,'Take over broker task popovers-task-r1 and continue it.');
  assert.equal(hand.copy,true);
  assert.equal(hand.right<=hand.width+0.5&&hand.scroll<=hand.width,true,'fits ('+(mobile?'phone':'desktop')+')');
  // Edits that no longer fit: no task, the saved patch named, Restore still offered.
  await press('.build-archived-row[data-archive="closed-again-task-aaaaaaaaaaaa"] button[data-queue="restore"]');
  await press('.build-archived-row[data-archive="closed-again-task-aaaaaaaaaaaa"] button[data-queue="yes"]');
  await until(page,()=>/no task was opened/.test(document.querySelector('.build-archived-row[data-archive="closed-again-task-aaaaaaaaaaaa"]').innerText),'the misfit message');
  assert.match(await page.evaluate(()=>document.querySelector('.build-archived-row[data-archive="closed-again-task-aaaaaaaaaaaa"]').innerText),/patch\.diff/);
  await page.close();
 }
 console.log('builds-archived browser test passed');
}finally{
 await browser?.close();
 server.close();
}
