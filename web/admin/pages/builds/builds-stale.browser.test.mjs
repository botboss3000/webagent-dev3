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
let mode='ok';
let reads=0;
const hanging=[];
const answer=()=>({jobs:mode==='gone'?[]:[{job_id:'chk-a',task_id:'task-a',operation:'check',status:'completed',phase:'finished',
 created_at:1,started_at:1,finished_at:2,summary:'Isolated check',session_name:'Owner chat'}],
 scheduler:{tasks:mode==='gone'?[]:[{label:'task-a',state:'open',created:1,summary:'Fix the stale page',session:'Owner chat',scopes:[]}]},
 resources:{},leftovers:[],board:{notes:[]},synchronization:null});
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reads++;if(mode==='hang'){hanging.push(res);return;}reply(answer());return;}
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

// Polls in real time (the page's own clock is faked).
async function until(page,check,what){
 for(let i=0;i<100;i++){if(await page.evaluate(check))return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
async function waitFor(check,what){
 for(let i=0;i<100;i++){if(check())return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
const text=page=>page.evaluate(()=>document.querySelector('#tab-builds').innerText);

let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  mode='ok';reads=0;
  const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1280,height:800}});
  await page.clock.install({time:new Date('2026-12-22T21:00:00Z')});
  await page.goto(base+'/fixture');
  await until(page,()=>Boolean(document.querySelector('.qchip[data-job="task:task-a"]')),'the open task chip');
  await page.click('.qchip[data-job="task:task-a"]');
  await until(page,()=>/its last check passed/i.test(document.querySelector('#tab-builds').innerText),'the open card');

  // The next read hangs: after 15 s it gives up and says so, and the poll after it is still sent.
  mode='hang';
  const first=reads;
  await page.clock.runFor(10000);
  await waitFor(()=>reads>first,'the hanging read');
  const before=reads;
  await page.clock.runFor(15500);
  await until(page,()=>/did not answer within 15 s/.test(document.querySelector('#tab-builds').innerText),'the time-limit message');
  await page.clock.runFor(10000);
  await waitFor(()=>reads>before,'a read after the hung one');

  // Over 30 s old: the list says when it is from and the page has no sideways scroll.
  await until(page,()=>Boolean(document.querySelector('#tab-builds .bq-stale')),'the stale notice');
  const stale=await page.evaluate(()=>{const n=document.querySelector('#tab-builds .bq-stale');const r=n.getBoundingClientRect();
   return {text:n.textContent,right:r.right,width:innerWidth,scroll:document.documentElement.scrollWidth};});
  assert.match(stale.text,/This list is from .+; the broker has not answered since\. Actions are off until it does\./);
  assert.equal(stale.right<=stale.width+0.5&&stale.scroll<=stale.width,true,'the notice fits ('+(mobile?'phone':'desktop')+')');

  assert.match(await page.evaluate(()=>document.querySelector('.task-panel.is-old .tp-stale').textContent),/^The broker has not answered since\. This is how it stood at /,'the card itself says it is old');

  // The network returns and the task has ended: one read at once, the notice goes, and so does its card.
  mode='gone';
  const atOnline=reads;
  await page.evaluate(()=>window.dispatchEvent(new Event('online')));
  await waitFor(()=>reads>atOnline,'the read on coming online');
  await until(page,()=>!document.querySelector('#tab-builds .bq-stale'),'the fresh answer');
  const after=await text(page);
  assert.equal(/its last check passed/i.test(after),false,'the ended task shows no card');
  assert.equal(await page.evaluate(()=>Boolean(document.querySelector('.qchip[data-job="task:task-a"]'))),false);
  await page.close();
  for(const res of hanging.splice(0))res.destroy();
 }
 console.log('builds-stale browser test passed');
}finally{
 for(const res of hanging)res.destroy();
 await browser?.close();
 server.close();
}
