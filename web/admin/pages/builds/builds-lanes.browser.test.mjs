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
// Issue #411: with more than 20 open tasks the dashboard answer lists only the oldest 20; the page reads the rest, so
// the newest have chips and Controls. Past its reading limit it shows the newest and says how many older ones it leaves out.
let total=26,pageReads=0;
const row=i=>({label:'lane-task-'+String(i).padStart(3,'0'),id:String(i).padStart(64,'0'),state:'owned',scopes:['path:docs/'+i+'.md'],
 requested:[],revision:1,epoch:1,created:1000+i,summary:'Lane task '+i,session:'Chat '+i});
const rows=(offset,limit)=>Array.from({length:Math.max(0,Math.min(limit,total-offset))},(_,k)=>row(offset+k));
const answer=()=>({jobs:[],resources:{},leftovers:[],board:{notes:[]},synchronization:null,
 scheduler:{tasks:rows(0,20),total,offset:0,next_offset:total>20?20:null}});
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply(answer());return;}
 if(url.pathname==='/api/v3/admin/builds/scheduler'&&req.method==='POST'){
  const body=await new Promise(resolve=>{let raw='';req.on('data',c=>raw+=c);req.on('end',()=>resolve(JSON.parse(raw)));});
  if(body.action==='reservations'){pageReads++;const o=body.offset||0,l=body.limit||20;reply({tasks:rows(o,l),total,offset:o,next_offset:o+l<total?o+l:null});return;}
  reply({});return;}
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
const press=async(page,selector)=>{const p=await page.evaluate(sel=>{const b=document.querySelector(sel);b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();
 const x=r.x+r.width/2,y=r.y+r.height/2;return {x,y,hit:document.elementFromPoint(x,y)===b};},selector);assert.equal(p.hit,true,selector);await page.mouse.click(p.x,p.y);};
const chips=page=>page.evaluate(()=>[...document.querySelectorAll('.qchip')].map(c=>c.dataset.job).filter(j=>/^task:lane-task-/.test(j||'')));
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  total=26;pageReads=0;
  const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1280,height:800}});
  await page.goto(base+'/fixture');
  await until(page,()=>Boolean(document.querySelector('.qchip[data-job="task:lane-task-025"]')),'the newest task chip');
  assert.equal((await chips(page)).length,26,'every open task has a chip');
  assert.equal(await page.evaluate(()=>Boolean(document.querySelector('.bq-coming-note'))),false,'nothing left out');
  if (mobile) {
   await until(page,()=>{const strip=document.querySelector('.qstrip[data-lane=idle]');return Boolean(strip?.parentElement?.querySelector('.carousel-chevron-right:not([hidden])'));},'the lane carousel chevron');
   const lane=await page.evaluate(()=>{const strip=document.querySelector('.qstrip[data-lane=idle]'),host=strip.parentElement;return{carousel:strip.classList.contains('carousel'),host:host.classList.contains('carousel-host'),fadeRight:strip.classList.contains('carousel-fade-right'),qchev:document.querySelectorAll('.qchev').length,buttonsInside:[...host.querySelectorAll('.carousel-chevron')].some(b=>strip.contains(b))};});
   assert.deepEqual(lane,{carousel:true,host:true,fadeRight:true,qchev:0,buttonsInside:false});
   await page.evaluate(()=>{const strip=document.querySelector('.qstrip[data-lane=idle]');strip.scrollLeft=0;strip.parentElement.querySelector('.carousel-chevron-right').click();});
   await until(page,()=>document.querySelector('.qstrip[data-lane=idle]').scrollLeft>0,'the lane chevron scrolls the lane');
   await page.evaluate(()=>{document.querySelector('.qstrip[data-lane=idle]').scrollLeft=0;});
  }
  // The newest task's card has its Controls.
  await press(page,'.qchip[data-job="task:lane-task-025"]');
  await until(page,()=>Boolean(document.querySelector('[data-card="task:lane-task-025"] button[data-queue="controls"]')),'its Controls');
  await page.close();
 }
 // Past the reading limit (20 + 200): the newest 200 and the oldest 20 show; the page says how many it leaves out.
 total=235;pageReads=0;
 const page=await browser.newPage({viewport:{width:390,height:844}});
 await page.goto(base+'/fixture');
 await until(page,()=>Boolean(document.querySelector('.qchip[data-job="task:lane-task-234"]')),'the newest of 235');
 const shown=await chips(page);
 assert.equal(shown.length,220);
 assert.equal(shown.includes('task:lane-task-000')&&!shown.includes('task:lane-task-025'),true,'the left-out ones are older ones');
 assert.equal(pageReads,10);
 await page.evaluate(()=>{const l=[...document.querySelectorAll('.qlane')].find(b=>b.dataset.all==='idle');l&&l.click();});
 const note=await page.evaluate(()=>document.querySelector('.bq-coming-note')?.textContent||'');
 assert.match(note,/^15 of 235 open tasks \(older ones\) are not shown here\.$/);
 await page.close();
 console.log('builds-lanes browser test passed');
}finally{
 await browser?.close();
 server.close();
}
