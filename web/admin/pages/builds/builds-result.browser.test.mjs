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
// Issue #405: Release claims takes the task's card away, so its result stays at the top of the list until dismissed.
// A redraw between a press and its click must not take the button away: the measured steps are answered in between here.
let released=false,posts=0,measured=()=>{},measuring;
const answer=()=>({jobs:[],resources:{},leftovers:[],board:{notes:[]},synchronization:null,
 scheduler:{tasks:released?[]:[{label:'res-task-1',id:'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc',state:'owned',scopes:['path:docs/a.md'],requested:[],revision:1,epoch:1,
  created:1,summary:'Result line fixture',session:'Owner chat'}]}});
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply(answer());return;}
 if(url.pathname==='/api/v3/admin/builds/tasks/res-task-1/control'&&req.method==='POST'){posts++;released=true;reply({task_id:'res-task-1',status:'open',suspended:true});return;}
 if(url.pathname==='/api/v3/admin/builds/scheduler'){await measuring;reply({phases:{}});return;}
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
 for(let i=0;i<200;i++){if(await page.evaluate(check))return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
const press=async(page,selector,between)=>{const p=await page.evaluate(sel=>{const b=document.querySelector(sel);b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();
 const x=r.x+r.width/2,y=r.y+r.height/2;return {x,y,hit:document.elementFromPoint(x,y)===b};},selector);assert.equal(p.hit,true,selector);await page.mouse.move(p.x,p.y);await page.mouse.down();await between?.();await page.mouse.up();};
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  released=false;posts=0;measuring=new Promise(resolve=>{measured=resolve;});
  const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1280,height:800}});
  await page.goto(base+'/fixture');
  await until(page,()=>Boolean(document.querySelector('.qchip[data-job="task:res-task-1"]')),'the task chip');
  await press(page,'.qchip[data-job="task:res-task-1"]');
  await until(page,()=>Boolean(document.querySelector('[data-card="task:res-task-1"] button[data-queue="controls"]')),'Controls');
  await press(page,'[data-card="task:res-task-1"] button[data-queue="controls"]');
  await until(page,()=>Boolean(document.querySelector('button[data-queue="do-release"]')),'Release claims');
  await press(page,'button[data-queue="do-release"]',async()=>{measured();await new Promise(resolve=>setTimeout(resolve,300));});
  await until(page,()=>Boolean(document.querySelector('.tp-control-ask button[type=submit]')),'the confirmation');
  await press(page,'.tp-control-ask button[type=submit]');
  await until(page,()=>Boolean(document.querySelector('.bq-result'))&&!document.querySelector('[data-card="task:res-task-1"]'),'the result line with the card gone');
  const line=await page.evaluate(()=>{const n=document.querySelector('.bq-result');const r=n.getBoundingClientRect();return {text:n.innerText,right:r.right,width:innerWidth,scroll:document.documentElement.scrollWidth};});
  assert.match(line.text,/Result line fixture: Claims released\. The task and its edits stay\./);
  assert.equal(line.right<=line.width+0.5&&line.scroll<=line.width,true,'fits ('+(mobile?'phone':'desktop')+')');
  assert.equal(posts,1);
  // It survives the next poll, and Dismiss removes it.
  await new Promise(resolve=>setTimeout(resolve,11000));
  assert.equal(await page.evaluate(()=>Boolean(document.querySelector('.bq-result'))),true,'kept across a redraw');
  await press(page,'.bq-result button[data-queue="dismiss-result"]');
  await until(page,()=>!document.querySelector('.bq-result'),'dismissed');
  await page.close();
 }
 console.log('builds-result browser test passed');
}finally{
 await browser?.close();
 server.close();
}
