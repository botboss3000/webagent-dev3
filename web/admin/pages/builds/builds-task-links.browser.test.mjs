import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// Task IDs on the Builds page: an ID in any text is a link that opens that task's card, with its session in brackets; a
// task card's strip says "<task ID> (<state>)" without a time, and a task's chip says its ID and the time.
const now=Date.now()/1000,note='broker install pending (task broker-ability-files): new releases wait so the install finds a gap';
const LONG='issue-fix-12-preview-start-only-by-button-press';
const job=(id,task,status,more={})=>({job_id:id,task_id:task,operation:'build_deploy',status,phase:'waiting',created_at:now-1600,summary:'Name of '+task,phase_history:[],...more});
const jobs=[job('job-wait',LONG,'queued',{session_name:'Issue fix 12',session_id:'app-12',waiting_reason:note}),
 job('job-run','isolated-python','running',{phase:'building_api',started_at:now-120,session_name:'Local chat',origin:'t480/claude-code',summary:'Name of isolated-python [origin=claude-code; session=Local chat; session_id=u-1; chat=session_01Ab]'}),
 job('job-done','done-task','completed',{phase:'finished',started_at:now-900,finished_at:now-300,session_name:'Done chat',session_id:'app-done'})];
const answer=()=>({now:Date.now()/1000,jobs,resources:{},leftovers:[],synchronization:null,
 board:{notes:[{id:'n1',at:now,author:'broker',verified:true,from_task:null,to_task:'done-task',session:null,text:'Automatic: open task old-task also changes a file.'},
  {id:'n2',at:now,author:'broker',verified:true,from_task:null,to_task:'gone-task',session:null,text:'Second note'}]},
 scheduler:{tasks:[{label:'broker-ability-files',id:'x'.repeat(64),state:'owned',scopes:[],requested:[],revision:1,epoch:1,created:now-5000,session:'Skill validation'}],total:1,offset:0,next_offset:null}});
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply(answer());return;}
 if(url.pathname==='/api/v3/builds/tasks/'+LONG){reply({now:Date.now()/1000,task:{task_id:LONG,name:'Preview start only by button',jobs:[{job_id:'job-wait',snapshot_at:Date.now()/1000,
  snapshot:{status:'queued',queue:{position:1,blocker:{kind:'waiting_reason',detail:note}}}}]}});return;}
 if(url.pathname==='/api/v3/builds/tasks/old-task'){reply({task:{task_id:'old-task',jobs:[{job_id:'job-old'}]}});return;}
 if(url.pathname==='/api/v3/admin/builds/job-old/result'){reply({job:job('job-old','old-task','completed',{phase:'finished',started_at:1,finished_at:5,session_name:'Old chat'})});return;}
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
if(process.env.FIXTURE_ONLY){console.log('http://127.0.0.1:'+server.address().port+'/fixture');await new Promise(()=>{});}

const card=page=>page.evaluate(()=>{const c=document.querySelector('.task-panel'),face=c?.querySelector('.bc-face:not(.is-fill)'),title=face?.querySelector('.bc-title'),close=c?.querySelector('.tp-close');
 return c?{task:c.dataset.taskId,strip:face.textContent,clear:title.getBoundingClientRect().right<=close.getBoundingClientRect().left+.5&&title.scrollHeight<=title.clientHeight+1,
  text:c.querySelector('.bc-body').innerText,own:[...c.querySelectorAll('.task-link')].some(a=>a.dataset.taskId===c.dataset.taskId)}:null;});
const opened=(page,task)=>page.waitForFunction(id=>document.querySelector('.task-panel')?.dataset.taskId===id,task);
// Press the middle of what the link shows, with a real mouse or finger. An answer that arrives between the measuring and
// the press may move the page, mostly on a busy computer: a press that landed beside it is swallowed, so it changes nothing
// there, and made again.
async function press(page,selector,phone){
 for(let tries=0;tries<5;tries++)if(await pressOnce(page,selector,phone))return;
 assert.fail('the press never reached '+selector);
}
async function pressOnce(page,selector,phone){
 const point=await page.evaluate(async selector=>{
  // Sections that just opened may still move the page: press only once the link stands still for a few frames.
  let last='',still=0,at;
  while(still<5){const node=document.querySelector(selector);node.scrollIntoView({block:'center'});const r=node.getClientRects()[0];at={x:r.x+r.width/2,y:r.y+r.height/2};
   const now=JSON.stringify(at);still=now===last?still+1:0;last=now;await new Promise(requestAnimationFrame);}
  window.pressed=new Promise(done=>addEventListener('click',event=>{
   const hit=Boolean(event.target.closest?.(selector));
   if(!hit){event.preventDefault();event.stopImmediatePropagation();}
   done(hit);},{capture:true,once:true}));
  return at;},selector);
 if(phone)await page.touchscreen.tap(point.x,point.y);else await page.mouse.click(point.x,point.y);
 return page.evaluate(()=>window.pressed);
}
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const viewport of [{width:360,height:780},{width:1280,height:900}])for(const light of [false,true]){
  const phone=viewport.width<768,context=await browser.newContext({viewport,isMobile:phone,hasTouch:phone,colorScheme:light?'light':'dark',reducedMotion:'reduce'});
  const page=await context.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const base='http://127.0.0.1:'+server.address().port+'/fixture';
  await page.goto(base);
  if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
  await page.waitForSelector('.qchip[data-job=job-wait]');
  // Chips: the task ID and the time.
  const chips=await page.evaluate(()=>Object.fromEntries([...document.querySelectorAll('.qchip')].map(c=>[c.dataset.job,c.querySelector('.qchip-face').textContent])));
  assert.match(chips['job-wait'],new RegExp('^‖'+LONG+'2\\d min$'));
  assert.match(chips['job-run'],/^●isolated-python\d min$/);
  assert.match(chips['job-done'],/^✓done-task\d min ago$/);
  assert.match(chips['task:broker-ability-files'],/^○broker-ability-files8\d min$/);
  // The strip: the ID and where it stands, clear of the close button even when it is long.
  await press(page,'.qchip[data-job=job-run]',phone);await opened(page,'isolated-python');
  assert.equal((await card(page)).strip,'●isolated-python (on track)');
  assert.equal(await page.evaluate(()=>document.querySelector('.task-panel .tp-session-link').href),'https://claude.ai/code/session_01Ab');
  await press(page,'.qchip[data-job=job-wait]',phone);await opened(page,LONG);
  await page.waitForSelector('.task-panel .bc-text .task-link');
  const waiting=await card(page);
  assert.equal(waiting.strip,'‖'+LONG+' (held)');
  assert.equal(waiting.clear,true,'the whole ID and state show beside the close button');
  assert.match(waiting.text,/Waits for the broker update of task broker-ability-files \(Skill validation\)\. It starts by itself/);
  assert.equal(waiting.own,false,'a card does not link to itself');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,'nothing runs past the side');
  // The link stays the same element while the card's times count on, so a slow press still lands.
  assert.equal(await page.evaluate(async()=>{const a=document.querySelector('.bc-text .task-link');await new Promise(r=>setTimeout(r,2300));return a.isConnected&&getComputedStyle(a).textDecorationLine==='underline';}),true);
  await press(page,'.bc-text .task-link',phone);await opened(page,'broker-ability-files');
  const idle=await card(page);
  assert.equal(idle.strip,'○broker-ability-files (draft)');
  assert.match(idle.text,/Kind of build not known yet by Skill validation[\s\S]*Draft/);
  // Links outside the lanes: a finished task, one only the broker still knows, and one with nothing left to show.
  await page.evaluate(()=>{for(const d of document.querySelectorAll('.bq-more details'))d.open=true;});
  await press(page,'.bq-more .task-link[data-task-id=done-task]',phone);await opened(page,'done-task');
  assert.equal((await card(page)).strip,'✓done-task (live)');
  assert.equal(await page.evaluate(()=>document.querySelector('.bq-more .tp-session-link').getAttribute('href')),'/app?session_id=app-done');
  // The page scrolls to it; without motion, so the next press does not land while it still moves.
  await page.waitForFunction(()=>{const top=document.querySelector('.task-panel').getBoundingClientRect().top;return top>=0&&top<innerHeight-100;},null,{timeout:5000});
  await press(page,'.bq-more .task-link[data-task-id=old-task]',phone);await opened(page,'old-task');
  await press(page,'.bq-more .task-link[data-task-id=gone-task]',phone);
  await page.locator('.build-missing',{hasText:'Task gone-task is closed'}).waitFor();
  // The link's own address opens the same card.
  await page.goto(base+'?task_id=broker-ability-files');await opened(page,'broker-ability-files');
  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('builds task links: IDs open their cards from cards and notes, with sessions; strip and chips show the ID; phone and desktop, dark and light pass');
}finally{
 await browser?.close();server.close();
}
