import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// After a UI release the open Builds page puts the new release's copy of itself in place: no reload of the app, the open
// card stays open, and nothing happens while the reader is busy. When the new copy cannot be loaded, the Reload bar shows.
// The server stamps module imports with its release tag, as the broker does (build-service/README.md, "Web cache stamps").
let tag='aaaaaaaaaaaa';
let broken=false,waiting=false,moves=[];
const line=()=>['p','q'].map((id,n)=>({...job(id),status:'queued',phase:'queued',queue_place:n+1}));
const job=id=>({job_id:'job-'+id,task_id:'task-'+id,operation:'ui_deploy',status:'running',phase:'preparing_ui',
 created_at:1,started_at:1,summary:'Change '+id,session_name:'Owner chat'});
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply({jobs:[job('a'),job('b'),...(waiting?line():[])],scheduler:{tasks:[]},resources:{},leftovers:[],board:{notes:[]},synchronization:null});return;}
 if(url.pathname.endsWith('/queue')){moves.push(url.pathname);reply({disposition:'moved'});return;}
 if(url.pathname==='/api/v3/models/agents'){reply({agents:[],caller_id:'admin',can_create_agent:true});return;}
 if(url.pathname==='/api/v3/admin/configuration/build_audit'){reply({id:'build_audit',config:{},digest:'d'});return;}
 if(url.pathname.startsWith('/api/')){reply({});return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0}</style>'+
   '<input id="elsewhere" value=""><section id="tab-builds"></section>'+
   '<script type="module">import {start} from "/web/admin/pages/builds/page.js?v='+tag+'";start(document.querySelector("#tab-builds"));</script>');
  return;
 }
 try{
  const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
  if(broken&&file.endsWith('/builds.js'))throw Error('broken release');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
  let body=await fs.readFile(file);
  if(file.endsWith('.js')&&!file.includes('/vendor/')){
   body=String(body).replace(/((?:from|import)\s*\(?\s*['"][^'"?]+\.js)(['"])/g,'$1?v='+tag+'$2');
   if(file.endsWith('/shell/version.js'))body=body.replace(/(WEB_ASSET_VERSION\s*=\s*')[^']*(')/,'$1'+tag+'$2');
  }
  res.end(body);
 }catch{res.statusCode=404;res.end('{}');}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const base='http://127.0.0.1:'+server.address().port;

async function until(page,check,what,value){
 for(let i=0;i<100;i++){if(await page.evaluate(check,value))return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
const styles=page=>page.evaluate(()=>[...document.querySelectorAll('link[data-page-css*="builds.css"]')].map(link=>new URL(link.href).search));
// Passes a minute of the page's own (faked) clock, a poll at a time.
async function minute(page){for(let i=0;i<7;i++){await page.clock.runFor(10000);await new Promise(resolve=>setTimeout(resolve,60));}}

let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  tag='aaaaaaaaaaaa';broken=false;waiting=false;moves=[];
  const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1280,height:800}});
  const errors=[];page.on('pageerror',error=>errors.push(String(error)));
  await page.clock.install({time:new Date('2026-12-24T21:00:00Z')});
  await page.goto(base+'/fixture');
  await until(page,()=>Boolean(document.querySelector('.qchip[data-job="job-b"]')),'the chips');
  await page.click('.qchip[data-job="job-b"]');
  await until(page,()=>Boolean(document.querySelector('.task-panel[data-card="job-b"]')),'the open card');
  // Marks this page load and this copy of the page: the first must stay, the second must go.
  await page.evaluate(()=>{window.sameLoad=true;document.querySelector('#elsewhere').value='typed elsewhere';document.querySelector('#tab-builds .build-list').dataset.copy='old';});
  const old=()=>document.querySelector('#tab-builds .build-list')?.dataset.copy==='old';

  // The card's Controls are open: the update waits.
  tag='bbbbbbbbbbbb';
  await page.evaluate(()=>document.querySelector('[data-queue="controls"]').click());
  await until(page,()=>Boolean(document.querySelector('.tp-controls')),'the open Controls');
  await minute(page);await minute(page);
  assert.equal(await page.evaluate(old),true,'the page waits while Controls are open');
  await page.evaluate(()=>document.querySelector('[data-queue="controls"]').click());

  // Then the new copy takes over by itself.
  await minute(page);
  await until(page,()=>document.querySelector('#tab-builds .build-list')?.dataset.copy!=='old'&&Boolean(document.querySelector('.task-panel[data-card="job-b"]')),'the new copy with the same card open');
  assert.equal(await page.evaluate(()=>window.sameLoad),true,'the app was not reloaded');
  assert.equal(await page.evaluate(()=>document.querySelector('#elsewhere').value),'typed elsewhere');
  assert.equal(await page.isVisible('.nv-bar'),false,'no bar');
  assert.deepEqual(await styles(page),['?v=bbbbbbbbbbbb'],'one stylesheet, the new one');

  // It settles: the same release is not loaded again.
  await page.evaluate(()=>{document.querySelector('#tab-builds .build-list').dataset.copy='old';});
  await minute(page);await minute(page);
  assert.equal(await page.evaluate(old),true,'updated once per release');

  // A waiting chip in the hand, then its question: the update waits for both, and Move sends the move.
  waiting=true;
  await page.clock.runFor(10000);
  await until(page,()=>Boolean(document.querySelector('.qchip[data-job="job-q"]')),'the waiting chips');
  await page.evaluate(()=>{document.querySelector('#tab-builds .build-list').dataset.copy='old';});
  const spot=id=>page.evaluate(id=>{const r=document.querySelector('.qchip[data-job="'+id+'"]').getBoundingClientRect();return {x:r.left+20,y:r.top+r.height/2};},id);
  await page.evaluate(()=>{document.querySelector('.qchip[data-job="job-q"]').scrollIntoView({block:'nearest',inline:'center'});});
  const from=await spot('job-q'),to=await spot('job-p');
  await page.mouse.move(from.x,from.y);await page.mouse.down();await page.mouse.move(from.x-12,from.y);await page.mouse.move(Math.max(to.x-15,40),to.y);
  tag='dddddddddddd';
  await minute(page);await minute(page);
  assert.equal(await page.evaluate(old),true,'the page waits while a chip is dragged');
  await page.mouse.up();
  await page.waitForSelector('dialog.confirm-dialog');
  await minute(page);await minute(page);
  assert.equal(await page.evaluate(old),true,'and while its question is open');
  await page.locator('dialog.confirm-dialog button',{hasText:/^Move$/}).click();
  for(let i=0;i<20&&!moves.length;i++){await page.clock.runFor(100);await new Promise(resolve=>setTimeout(resolve,50));}
  assert.deepEqual(moves,['/api/v3/admin/builds/job-q/queue']);
  await until(page,()=>Boolean(document.querySelector('[data-queue="dismiss-result"]')),'the result');
  waiting=false;
  await page.evaluate(()=>document.querySelector('[data-queue="dismiss-result"]').click());
  await minute(page);await minute(page);
  await until(page,()=>document.querySelector('#tab-builds .build-list')?.dataset.copy!=='old','the copy that waited');
  await page.evaluate(()=>{document.querySelector('#tab-builds .build-list').dataset.copy='old';});

  // The next release cannot be loaded: the old copy goes on and offers a reload.
  tag='cccccccccccc';broken=true;
  await minute(page);await minute(page);
  await until(page,()=>document.querySelector('.nv-bar')?.hidden===false,'the Reload bar');
  assert.equal(await page.evaluate(old),true,'the old copy goes on');
  assert.deepEqual(await styles(page),['?v=dddddddddddd']);
  assert.deepEqual(errors,[]);
  await page.close();
 }
 console.log('builds self update: ok');
}finally{await browser?.close();server.close();}
