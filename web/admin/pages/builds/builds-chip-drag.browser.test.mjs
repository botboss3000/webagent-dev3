import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// Dragging a waiting chip (chip-drag.js): a mouse drags it, a finger holds it first; a line shows the place, a window asks, and
// only then is one move sent. Escape, a drop beside its own place, Cancel and a queue that changed meanwhile move nothing.
const now=Math.floor(Date.now()/1000);
const job=(id,task,status,extra={})=>({job_id:id,task_id:task,operation:'build_deploy',status,phase:status==='queued'?'queued':'compile_test',created_at:now-300,started_at:status==='queued'?null:now-200,
 summary:'Change for '+task,...extra});
let jobs,tasks,steward,reads,calls;
const wait=(n,task,operation='build_deploy')=>job('job-'+n,task,'queued',{queue_place:n,operation,created_at:now-300+n});
let older,broken=false;
const reset=()=>{
 jobs=[wait(1,'first-task'),wait(2,'page-task','ui_deploy'),wait(3,'second-task'),wait(4,'third-task'),job('job-r','running-task','running')];
 tasks=[];steward=null;older=[];reads=0;calls=[];
};
reset();
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 const body=async()=>new Promise(resolve=>{let raw='';req.on('data',c=>raw+=c);req.on('end',()=>resolve(raw?JSON.parse(raw):{}));});
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reads++;if(broken){res.statusCode=500;reply({error:'down'});return;}reply({jobs,older,resources:{},leftovers:[],board:{notes:[]},synchronization:null,steward,
  scheduler:{tasks,total:tasks.length,offset:0,next_offset:null}});return;}
 if(url.pathname==='/api/v3/admin/builds/scheduler'&&req.method==='POST'){
  const b=await body();
  if(b.action==='reservations'){reply({tasks,total:tasks.length,offset:0,next_offset:null});return;}
  reply({});return;}
 let m=/^\/api\/v3\/admin\/builds\/([^/]+)\/queue$/.exec(url.pathname);
 if(m&&req.method==='POST'){
  const b=await body();calls.push({job:m[1],...b});
  const line=jobs.filter(j=>j.queue_place).sort((x,y)=>x.queue_place-y.queue_place),own=line.find(j=>j.job_id===m[1]),rest=line.filter(j=>j!==own);
  rest.splice(rest.findIndex(j=>j.job_id===b.target_job_id)+(b.place==='after'?1:0),0,own);
  jobs=[...rest.map((j,n)=>({...j,queue_place:n+1})),...jobs.filter(j=>!j.queue_place)];reply({disposition:'moved'});return;}
 m=/^\/api\/v3\/admin\/builds\/([^/]+)\/audit-now$/.exec(url.pathname);
 if(m&&req.method==='POST'){older=older.map(j=>j.job_id===m[1]?{...j,late_audit:'waiting',late_audit_asked:true}:j);reply({status:'waiting'});return;}
 if(url.pathname==='/api/v3/admin/configuration/build_audit'){reply({id:'build_audit',config:{},digest:'d'});return;}
 if(url.pathname.startsWith('/api/')){reply({});return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<link rel="stylesheet" href="/web/boot/boot.css"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css">'+
   '<link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css">'+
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

async function until(page,check,what,arg){
 for(let i=0;i<200;i++){if(await page.evaluate(check,arg))return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
const chipSel=id=>'.qchip[data-job="'+id+'"]';
const centre=(page,id)=>page.evaluate(sel=>{const r=document.querySelector(sel).getBoundingClientRect();return {left:r.left,right:r.right,x:r.left+r.width/2,y:r.top+r.height/2};},chipSel(id));
const laneOrder=page=>page.evaluate(()=>[...document.querySelectorAll('.qstrip[data-lane=full] .qchip')].map(c=>c.dataset.job).filter(id=>id!=='job-r'));
const marks=page=>page.evaluate(()=>[...document.querySelectorAll('.drop-before,.drop-after')].map(c=>c.dataset.job+':'+(c.classList.contains('drop-before')?'before':'after')));
const dialog='dialog.confirm-dialog';

let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  reset();
  const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:800},isMobile:mobile,hasTouch:mobile});
  const page=await context.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto(base+'/fixture');
  await page.waitForSelector(chipSel('job-4'));
  // The lane scrolls only once its styles are there; until then the chips run past the screen and a press misses them.
  await until(page,()=>/auto|scroll/.test(getComputedStyle(document.querySelector('.qstrip[data-lane=full]')).overflowX)&&document.documentElement.scrollWidth<=screen.width,'the finished layout');
  await new Promise(resolve=>setTimeout(resolve,400));
  const cdp=mobile?await context.newCDPSession(page):null;
  const touch=(type,x,y)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:type==='touchEnd'?[]:[{x,y}]});
  // `aim` gives the point once the chip is in view. Presses the chip (a finger holds it until its panel opens), then moves to the point in steps.
  const grab=async(id,aim)=>{
   await page.evaluate(sel=>document.querySelector(sel).scrollIntoView({block:'nearest',inline:'center'}),chipSel(id));
   await new Promise(resolve=>setTimeout(resolve,100));
   const from=await centre(page,id),to=await aim(from);
   if(mobile){await touch('touchStart',from.x,from.y);await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the held chip panel');}
   else{await page.mouse.move(from.x,from.y);await page.mouse.down();}
   for(let n=1;n<=6;n++){const x=from.x+(to.x-from.x)*n/6,y=from.y+(to.y-from.y)*n/6;if(mobile)await touch('touchMove',x,y);else await page.mouse.move(x,y);await new Promise(resolve=>setTimeout(resolve,20));}
  };
  const letGo=()=>mobile?touch('touchEnd'):page.mouse.up();
  const before=async id=>{const at=await centre(page,id);return {x:Math.max(at.left+4,40),y:at.y};};

  // Two redraws before the next frame leave a scrolled lane where it was.
  const place=await page.evaluate(()=>{window.frames_=window.requestAnimationFrame;window.requestAnimationFrame=()=>0;const s=document.querySelector('.qstrip[data-lane=full]');s.style.maxWidth='200px';s.scrollLeft=60;return s.scrollLeft;});
  for(let n=0;n<2;n++){
   const old=await page.evaluateHandle(()=>document.querySelector('.qstrip[data-lane=full]'));
   jobs[0].updated_at=now+n;await page.evaluate(()=>window.dispatchEvent(new Event('online')));
   await until(page,strip=>!strip.isConnected,'a redraw',old);
  }
  const kept=await page.evaluate(()=>{window.requestAnimationFrame=window.frames_;const s=document.querySelector('.qstrip[data-lane=full]');return {left:s.scrollLeft,most:s.scrollWidth-s.clientWidth};});
  assert.ok(place>0,'the lane scrolls');
  assert.equal(kept.left,Math.min(place,kept.most),'a redraw keeps the place of a lane');

  // The moves of a dragging finger stay with the chip: the shell's edge swipe listens there on the way down.
  await page.evaluate(()=>{window.leaked=0;document.addEventListener('touchmove',()=>{window.leaked++;},{capture:true});});
  // To the left of another chip in the lane: the line shows where, the window names the passed jobs of every lane, Move sends one move.
  await page.evaluate(()=>{const s=document.querySelector('.qstrip[data-lane=full]');s.scrollLeft=0;});
  await grab('job-3',()=>before('job-1'));
  assert.deepEqual(await marks(page),['job-1:before']);
  assert.equal(await page.locator('.qchip-ghost').count(),1);
  if(mobile)assert.equal(await page.evaluate(()=>Boolean(document.querySelector('.popover.is-open'))),false,'moving the held chip closes its panel');
  // An answer read meanwhile does not replace the chip in the hand.
  const was=reads;await page.evaluate(()=>window.dispatchEvent(new Event('online')));
  for(let i=0;i<60&&reads===was;i++)await new Promise(resolve=>setTimeout(resolve,50));
  await new Promise(resolve=>setTimeout(resolve,200));
  assert.equal(await page.locator('.qchip.dragging').count(),1,'the drag outlives a read');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/drag-'+(mobile?'phone':'desktop')+'.png'});
  await letGo();
  await page.waitForSelector(dialog);
  const text=await page.locator(dialog).innerText();
  assert.match(text,/Move second-task to place 1 of 4\?/);
  assert.match(text,/starts before first-task and page-task\./);
  assert.equal(calls.length,0,'nothing is sent before the answer');
  assert.equal(await page.evaluate(()=>window.leaked),0,'the page sees no swipe');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/drag-ask-'+(mobile?'phone':'desktop')+'.png'});
  assert.equal(await page.locator('.qchip-ghost,.qchip.dragging,.drop-before,.drop-after').count(),0,'the drag leaves nothing behind');
  await page.locator(dialog+' button',{hasText:/^Move$/}).click();
  await until(page,()=>/Moved: now 1 of 4 waiting/.test(document.querySelector('.bq-result')?.innerText||''),'the result');
  assert.deepEqual(calls.map(c=>[c.job,c.action,c.place,c.target_job_id]),[['job-3','queue_move','before','job-1']]);
  assert.deepEqual(await laneOrder(page),['job-3','job-1','job-4']);
  assert.equal(await page.locator('#tab-builds .task-panel').count(),0,'a drag opens no card');

  // Cancel moves nothing; neither does a drop beside its own place.
  calls.length=0;
  // The computer is slow at the release: the click that follows is handled late and still opens no card.
  await grab('job-4',()=>before('job-1'));
  await page.evaluate(()=>window.addEventListener('pointerup',()=>{const end=performance.now()+450;while(performance.now()<end);},{once:true}));
  await letGo();
  await page.waitForSelector(dialog);
  assert.equal(await page.locator('#tab-builds .task-panel').count(),0,'a late click after a drop opens no card');
  await page.locator(dialog+' button',{hasText:/^Cancel$/}).click();
  await page.waitForFunction(()=>!document.querySelector('dialog.confirm-dialog'));
  await grab('job-4',own=>({x:own.x+15,y:own.y}));
  assert.deepEqual(await marks(page),[]);
  await letGo();
  await new Promise(resolve=>setTimeout(resolve,300));
  assert.equal(await page.locator(dialog).count(),0);
  assert.equal(calls.length,0);

  // The queue changes while the window is open: nothing is sent and the page says so.
  await grab('job-4',()=>before('job-1'));
  await letGo();
  await page.waitForSelector(dialog);
  jobs=jobs.map(j=>j.job_id==='job-1'?{...j,status:'running',queue_place:null}:j).map(j=>j.queue_place>1?{...j,queue_place:j.queue_place-1}:j);
  await page.locator(dialog+' button',{hasText:/^Move$/}).click();
  await until(page,()=>/Not moved: the queue changed meanwhile/.test(document.querySelector('.bq-result')?.innerText||''),'the refusal');
  assert.equal(calls.length,0);

  // The queue cannot be read again: nothing is sent either.
  await grab('job-4',()=>before('job-3'));
  await letGo();
  await page.waitForSelector(dialog);
  broken=true;
  await page.locator(dialog+' button',{hasText:/^Move$/}).click();
  await until(page,()=>/Not moved: the queue could not be read again/.test(document.querySelector('.bq-result')?.innerText||''),'the unread queue');
  broken=false;
  assert.equal(calls.length,0);

  // Beside a chip of another lane; and a running build is not draggable.
  await grab('job-4',()=>before('job-2'));
  assert.deepEqual(await marks(page),['job-2:before']);
  if(mobile){await letGo();await page.waitForSelector(dialog);await page.locator(dialog+' button',{hasText:/^Cancel$/}).click();}
  else{
   await page.keyboard.press('Escape');
   assert.equal(await page.locator('.qchip-ghost').count(),0,'Escape ends the drag');
   await letGo();
   await new Promise(resolve=>setTimeout(resolve,300));
   assert.equal(await page.locator(dialog).count(),0);
   await grab('job-r',()=>before('job-3'));
   assert.equal(await page.locator('.qchip-ghost').count(),0,'a running build stays');
   await letGo();
  }
  // A plain press still opens the card.
  await new Promise(resolve=>setTimeout(resolve,400));
  await page.locator(chipSel('job-3')).click();
  await page.waitForSelector('#tab-builds .task-panel');

  // A redraw leaves a reader who has scrolled down into the card where they are.
  const down=await page.evaluateHandle(()=>{const box=document.querySelector('#tab-builds');box.style.cssText='height:200px;overflow-y:auto';box.scrollTop=1e6;return {top:box.scrollTop,card:document.querySelector('#tab-builds .task-panel')};});
  assert.ok(await down.evaluate(d=>d.top)>0,'the page scrolls');
  jobs[0].updated_at=now+9;await page.evaluate(()=>window.dispatchEvent(new Event('online')));
  await until(page,d=>!d.card.isConnected,'a redraw with the card open',down);
  assert.equal(await page.evaluate(()=>document.querySelector('#tab-builds').scrollTop),await down.evaluate(d=>d.top),'a redraw keeps the place in the page');

  // An older release audited on request: its card follows the next answer, though it was listed before.
  reset();
  jobs=[];
  older=[job('job-old','old-task','completed',{phase:'completed',finished_at:now-90000,created_at:now-90600,rebuild_closeout:{status:'complete',commit:'c'.repeat(40)}})];
  await page.goto(base+'/fixture');
  await page.locator(chipSel('job-old')).first().click();
  await page.locator('#tab-builds .task-panel [data-queue="controls"]').click();
  await page.locator('#tab-builds .tp-controls [data-queue="do-audit"]').click();
  await until(page,()=>/An audit was asked for/.test(document.querySelector('#tab-builds .task-panel')?.innerText||''),'the asked audit on an older card');
  assert.equal(await page.locator('#tab-builds .tp-controls [data-queue="do-audit"]').isDisabled(),true);
  assert.equal(errors.length,0);
  await context.close();
 }
 console.log('builds chip drag: mouse and finger, the place is marked, asked first, one move sent, nothing on Cancel, Escape or a changed queue; an older card follows its audit');
}finally{
 await browser?.close();server.close();
}
