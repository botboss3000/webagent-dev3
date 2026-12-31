import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The popover of a lane chip (chip-menu.js): right-click, a long press on a touch screen, or the Menu key opens a small
// panel at the pointer with the session's details and the card's Controls. A left click still opens the card. An action
// with a question asks inside the panel; the panel survives the page's redraws, keeps a half-typed reason, and closes
// when its chip's build is gone. A Steward chip has no session or Controls here and keeps the system's own menu.
const now=Math.floor(Date.now()/1000);
const job=(id,task,status,extra={})=>({job_id:id,task_id:task,operation:'build_deploy',status,phase:status==='queued'?'queued':'compile_test',created_at:now-300,started_at:status==='queued'?null:now-200,
 summary:'Change for '+task,...extra});
let jobs,tasks,steward,reads,calls;
const reset=()=>{
 jobs=[job('job-q1','queue-task','queued',{queue_place:1,session_name:'Queue chat',session_id:'sess-q',cancellation:{available:true,mode:'queued',affected_job_ids:['job-q1']}})];
 tasks=[
  {label:'queue-task',id:'1'.padStart(64,'0'),state:'owned',scopes:['path:docs/a.md'],requested:[],revision:1,epoch:1,created:now-400,summary:'Queue task',session:'Queue chat'},
  {label:'idle-task',id:'2'.padStart(64,'0'),state:'owned',scopes:['path:docs/b.md'],requested:[],revision:1,epoch:1,created:now-500,summary:'Idle task',session:'Idle chat'},
  {label:'gone-task',id:'3'.padStart(64,'0'),state:'owned',scopes:['path:docs/c.md'],requested:[],revision:1,epoch:1,created:now-600,summary:'Gone task',session:'Gone chat'}];
 steward={summary:{open:1,longest_wait_seconds:60,runs_active:0,waiting_on_user:0},
  open:[{id:1,rule:'stage_stalled',title:'Stalled',task:'queue-task',task_session:'Queue chat',waited_seconds:60,waiting_on_user:false,steward_action:null}],recent_closed:[],repeats:{}};
 reads=0;calls=[];
};
reset();
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 const body=async()=>new Promise(resolve=>{let raw='';req.on('data',c=>raw+=c);req.on('end',()=>resolve(raw?JSON.parse(raw):{}));});
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reads++;reply({jobs,resources:{},leftovers:[],board:{notes:[]},synchronization:null,steward,
  scheduler:{tasks,total:tasks.length,offset:0,next_offset:null}});return;}
 if(url.pathname==='/api/v3/admin/builds/scheduler'&&req.method==='POST'){
  const b=await body();
  if(b.action==='reservations'){reply({tasks,total:tasks.length,offset:0,next_offset:null});return;}
  reply({});return;}
 let m=/^\/api\/v3\/admin\/builds\/([^/]+)\/cancel$/.exec(url.pathname);
 if(m&&req.method==='POST'){calls.push({what:'cancel',job:m[1],body:await body()});jobs=jobs.map(j=>j.job_id===m[1]?{...j,status:'cancelled',finished_at:now,cancellation:{}}:j);reply({disposition:'cancelled'});return;}
 m=/^\/api\/v3\/admin\/builds\/([^/]+)\/audit-now$/.exec(url.pathname);
 if(m&&req.method==='POST'){calls.push({what:'audit',job:m[1]});jobs=jobs.map(j=>j.job_id===m[1]?{...j,late_audit:'waiting',late_audit_asked:true}:j);reply({status:'waiting'});return;}
 m=/^\/api\/v3\/admin\/builds\/tasks\/([^/]+)\/control$/.exec(url.pathname);
 if(m&&req.method==='POST'){const b=await body();calls.push({what:'control',task:m[1],body:b});tasks=b.action==='suspend'?tasks.map(t=>t.label===m[1]?{...t,scopes:[]}:t):tasks.filter(t=>t.label!==m[1]);reply({status:'done'});return;}
 if(url.pathname==='/api/v3/admin/configuration/build_audit'){reply({id:'build_audit',config:{},digest:'d'});return;}
 if(url.pathname.startsWith('/api/')){reply({});return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<link rel="stylesheet" href="/web/boot/boot.css"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css">'+
   '<link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/popover/popover.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css">'+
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
const popoverOpen=page=>page.evaluate(()=>Boolean(document.querySelector('.popover.is-open .bq-menu')));
const popoverGone=page=>until(page,()=>!document.querySelector('.popover'),'the popover to close');
// A redraw the way a tab coming back online causes it: the page reads the list again and draws it.
async function redraw(page){
 const before=reads;
 await page.evaluate(()=>window.dispatchEvent(new Event('online')));
 for(let i=0;i<100&&reads===before;i++)await new Promise(resolve=>setTimeout(resolve,50));
 assert.ok(reads>before,'the page read the list again');
 await new Promise(resolve=>setTimeout(resolve,400));
}
const chipSel=id=>'.qchip[data-job="'+id+'"]';
const focused=page=>page.evaluate(()=>document.activeElement?.dataset?.job||document.activeElement?.className||'');
// Its layout width (the box is a little smaller while it fades in).
const panelFacts=page=>page.evaluate(()=>{const p=document.querySelector('.popover'),r=p.getBoundingClientRect();
 return {text:p.innerText,left:r.left,top:r.top,right:r.right,bottom:r.bottom,width:p.offsetWidth,inside:r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight,innerWidth,innerHeight};});

let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  reset();
  const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:800},isMobile:mobile,hasTouch:mobile});
  const page=await context.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto(base+'/fixture');
  await page.waitForSelector(chipSel('job-q1'));
  await page.waitForSelector(chipSel('task:idle-task'));
  await new Promise(resolve=>setTimeout(resolve,300));

  // Right-click on a queued build's chip: the panel opens at the pointer with the session and the Controls; no card opens.
  const spot=await page.evaluate(sel=>{const r=document.querySelector(sel).getBoundingClientRect();return {x:r.left+Math.min(30,r.width/2),y:r.top+r.height/2};},chipSel('job-q1'));
  await page.mouse.click(spot.x,spot.y,{button:'right'});
  await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the chip popover');
  let facts=await panelFacts(page);
  assert.match(facts.text,/^Queue task/);
  assert.match(facts.text,/Queue chat[\s\S]*Runs in[\s\S]*This app[\s\S]*Session ID[\s\S]*sess-q/);
  assert.match(facts.text,/controls[\s\S]*Cancel[\s\S]*Release claims[\s\S]*Take over[\s\S]*Abandon/i);
  assert.equal(facts.inside,true,'the panel is inside the window: '+JSON.stringify(facts));
  assert.ok(facts.width<=facts.innerWidth-24+0.5,'the panel fits at '+facts.innerWidth+' px');
  const wantLeft=Math.max(12,Math.min(spot.x,facts.innerWidth-facts.width-12));
  assert.ok(Math.abs(facts.left-wantLeft)<2,'it opens at the pointer: '+facts.left+' vs '+wantLeft);
  assert.equal(await page.locator('#tab-builds .task-panel').count(),0,'a right-click opens no card');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/chip-menu-'+(mobile?'phone':'desktop')+'.png'});
  // Escape closes it and the focus goes back to the chip.
  await page.keyboard.press('Escape');
  await popoverGone(page);
  assert.equal(await focused(page),'job-q1');

  // A left click still opens the card, and no panel.
  await page.locator(chipSel('job-q1')).click();
  await until(page,()=>Boolean(document.querySelector('#tab-builds .task-panel')),'the card');
  assert.equal(await popoverOpen(page),false);
  await page.locator(chipSel('job-q1')).click();
  await until(page,()=>!document.querySelector('#tab-builds .task-panel'),'the card to close');

  // The keyboard: the Menu key and Shift+F10 on the focused chip open it, with the focus inside; Escape gives it back.
  for(const key of ['ContextMenu','Shift+F10']){
   await page.locator(chipSel('job-q1')).focus();
   await page.keyboard.press(key);
   await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the panel from '+key);
   assert.equal(await page.evaluate(()=>Boolean(document.activeElement?.closest('.popover'))),true,'the focus is inside the panel');
   assert.equal((await panelFacts(page)).inside,true);
   await page.keyboard.press('Escape');
   await popoverGone(page);
   assert.equal(await focused(page),'job-q1');
  }

  // A click outside closes it too.
  await page.locator(chipSel('job-q1')).click({button:'right'});
  await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the panel');
  await page.mouse.click(5,5);
  await popoverGone(page);
  assert.equal(await page.locator('#tab-builds .task-panel').count(),0,'the press outside is only a close');

  // A Steward chip has no card of its own here: the system's right-click menu stays.
  await page.waitForSelector('#tab-builds .qstrip[data-lane=steward] .qchip');
  assert.equal(await page.evaluate(()=>{const event=new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:50,clientY:50});
   document.querySelector('#tab-builds .qstrip[data-lane=steward] .qchip').dispatchEvent(event);return event.defaultPrevented||Boolean(document.querySelector('.popover'));}),false);

  // An action with a question: Cancel asks inside the panel, Keep as it is takes it back, and a redraw leaves it open.
  await page.locator(chipSel('job-q1')).click({button:'right'});
  await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the panel');
  await page.locator('.popover [data-queue="do-stop"]').click();
  await page.waitForSelector('.popover .tp-control-ask');
  assert.match(await page.locator('.popover .tp-control-ask').innerText(),/leaves the queue and does not run[\s\S]*Cancel it[\s\S]*Keep as it is/);
  await page.locator('.popover [data-queue="no"]').click();
  await page.waitForFunction(()=>!document.querySelector('.popover .tp-control-ask'));
  await page.locator('.popover [data-queue="do-stop"]').click();
  await page.waitForSelector('.popover .tp-control-ask');
  await redraw(page);
  assert.equal(await popoverOpen(page),true,'the panel stays through a redraw');
  assert.equal(await page.locator('.popover .tp-control-ask').count(),1,'and so does its question');
  await page.locator('.popover [data-queue="yes"]').click();
  await until(page,()=>/It is now/.test(document.querySelector('.popover')?.innerText||''),'the answer in the panel');
  assert.deepEqual(calls.map(c=>[c.what,c.job]),[['cancel','job-q1']]);
  assert.equal(await page.locator('#tab-builds .task-panel').count(),0,'the card stayed shut');
  await page.keyboard.press('Escape');
  await popoverGone(page);

  // A reason typed halfway survives a redraw, and the typing is not interrupted.
  calls.length=0;
  await page.locator(chipSel('task:idle-task')).click({button:'right'});
  await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the panel of the open task');
  assert.match((await panelFacts(page)).text,/Idle chat[\s\S]*controls[\s\S]*Release claims/i);
  await page.locator('.popover [data-queue="do-release"]').click();
  const reason=page.locator('.popover .tp-control-ask input');
  await reason.waitFor();
  assert.equal(await reason.inputValue(),'Claims released from the Builds page');
  await reason.fill('half typed reason');
  tasks=tasks.map(t=>t.label==='idle-task'?{...t,revision:2}:t);
  await redraw(page);
  assert.equal(await popoverOpen(page),true);
  assert.equal(await page.locator('.popover .tp-control-ask input').inputValue(),'half typed reason','the half-typed reason is kept');
  assert.equal(await page.evaluate(()=>document.activeElement?.matches('.popover .tp-control-ask input')),true,'and the field keeps the focus');
  // Enter with the field in use: the panel shows the answer at once (the task stays listed, its claims freed), and one request is sent.
  await page.keyboard.press('Enter');
  await until(page,()=>/Claims released/.test(document.querySelector('.popover')?.innerText||'')&&!document.querySelector('.popover .tp-control-ask'),'the answer in the panel');
  assert.deepEqual(calls.map(c=>[c.what,c.task,c.body.reason,c.body.action]),[['control','idle-task','half typed reason','suspend']]);
  assert.match(await page.locator('#tab-builds .bq-result').innerText(),/Claims released/);
  assert.equal(await page.locator('.popover [data-queue="do-release"]').isDisabled(),true,'nothing left to release: the button is off');
  await page.keyboard.press('Escape');
  await popoverGone(page);

  // A panel whose chip's task is gone closes at the next redraw.
  await page.locator(chipSel('task:gone-task')).click({button:'right'});
  await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the panel of the task about to go');
  tasks=tasks.filter(t=>t.label!=='gone-task');
  await redraw(page);
  await popoverGone(page);

  // On a phone a long press opens it, and the release does not also open the card; a drifting finger opens nothing.
  if(mobile){
   const cdp=await context.newCDPSession(page);
   const touch=async(type,x,y)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:type==='touchEnd'?[]:[{x,y}]});
   const at=await page.evaluate(sel=>{const c=document.querySelector(sel);c.scrollIntoView({block:'center',inline:'center'});const r=c.getBoundingClientRect();return {x:r.left+Math.min(40,r.width/2),y:r.top+r.height/2};},chipSel('task:queue-task'));
   const sel2=await page.evaluate(()=>document.querySelector('#tab-builds .qstrip[data-lane=idle] .qchip')?.dataset.job||'');
   assert.ok(sel2,'an open-task chip for the long press');
   const spot2=await page.evaluate(sel=>{const c=document.querySelector('.qchip[data-job="'+sel+'"]');c.scrollIntoView({block:'center',inline:'center'});const r=c.getBoundingClientRect();return {x:r.left+Math.min(40,r.width/2),y:r.top+r.height/2};},sel2);
   await touch('touchStart',spot2.x,spot2.y);
   await touch('touchMove',spot2.x+40,spot2.y);
   await new Promise(resolve=>setTimeout(resolve,700));
   assert.equal(await popoverOpen(page),false,'a drifting finger opens nothing');
   await touch('touchEnd');
   await new Promise(resolve=>setTimeout(resolve,200));
   await page.evaluate(()=>{const c=document.querySelector('#tab-builds .task-panel');if(c)c.remove();});
   await touch('touchStart',spot2.x,spot2.y);
   await until(page,()=>Boolean(document.querySelector('.popover.is-open .bq-menu')),'the long press panel');
   assert.equal((await panelFacts(page)).inside,true);
   if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/chip-menu-longpress.png'});
   await touch('touchEnd');
   await new Promise(resolve=>setTimeout(resolve,300));
   assert.equal(await page.locator('#tab-builds .task-panel').count(),0,'the release after a long press opens no card');
   assert.equal(await popoverOpen(page),true);
  }

  // A merged build has no task of its own: its panel names the session of each build in it. The name and the ID open the
  // session; without an address they say so when pressed, and open nothing.
  await page.keyboard.press('Escape');
  await popoverGone(page);
  const said=(task,name,link)=>({task_id:task,job_id:'job-'+task,origin:'t480/claude-code',session_name:name,session_details:{computer:'T480',harness:'claude-code',name,id:'id-of-'+task,link}});
  jobs=[job('job-both',null,'queued',{queue_place:1,summary:'Merged build of 2 releases',session_members:[said('first-task','Linked chat','https://claude.ai/code/session_7'),said('second-task','Unlinked chat','')]})];
  await redraw(page);
  await page.locator(chipSel('job-both')).first().click({button:'right'});
  await until(page,()=>document.querySelectorAll('.popover.is-open .session-panel').length===2,'both sessions of the merged build');
  facts=await panelFacts(page);
  assert.match(facts.text,/first-task[\s\S]*Linked chat[\s\S]*T480: Claude Code[\s\S]*id-of-first-task[\s\S]*second-task[\s\S]*Unlinked chat/i);
  assert.doesNotMatch(facts.text,/No session is recorded|Open session|Copy ID/);
  assert.equal(facts.inside,true);
  const panels=page.locator('.popover .session-panel');
  assert.deepEqual(await panels.first().locator('a').evaluateAll(links=>links.map(a=>a.href+' '+a.target)),Array(2).fill('https://claude.ai/code/session_7 _blank'));
  assert.equal(await panels.last().locator('a').count(),0);
  await panels.last().locator('.session-panel-id').click();
  await until(page,()=>/No link to this session was recorded/.test(document.querySelector('.ac-tip-pop:not([hidden])')?.textContent||''),'the words about the missing link');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/chip-menu-merged-'+(mobile?'phone':'desktop')+'.png'});
  await panels.first().locator('.session-panel-copy').click();
  await until(page,()=>/Copied|Not copied/.test(document.querySelector('.popover .session-panel-copied')?.textContent||''),'the answer of the copy button');

  // Audit now: on a live release whose task has ended (no other control is left), and on one whose task is still open, where the
  // card stands in with a job of its own. Both the card and the panel offer it, and the request names the release.
  calls.length=0;
  await page.keyboard.press('Escape');
  await popoverGone(page);
  const done=(id,task)=>job(id,task,'completed',{phase:'completed',finished_at:now-30,rebuild_closeout:{status:'complete',commit:'c'.repeat(40)}});
  jobs=[done('job-live','ended-task'),done('job-open','idle-task')];
  await redraw(page);
  await page.locator(chipSel('job-live')).first().click({button:'right'});
  await page.waitForSelector('.popover.is-open [data-queue="do-audit"]');
  facts=await panelFacts(page);
  assert.match(facts.text,/controls[\s\S]*Audit now[\s\S]*also while auditors are off/i);
  assert.doesNotMatch(facts.text,/Release claims|Abandon/);
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/audit-now-'+(mobile?'phone':'desktop')+'.png'});
  await page.locator('.popover [data-queue="do-audit"]').click();
  await until(page,()=>/The audit starts within a minute/.test(document.querySelector('.popover')?.innerText||''),'the answer in the panel');
  assert.deepEqual(calls.map(c=>[c.what,c.job]),[['audit','job-live']]);
  assert.equal(await page.locator('.popover [data-queue="do-audit"]').isDisabled(),true,'one at a time');
  await page.keyboard.press('Escape');
  await popoverGone(page);
  await page.locator(chipSel('job-live')).first().click();
  await page.waitForSelector('#tab-builds .task-panel [data-queue="controls"]');
  assert.match(await page.locator('#tab-builds .task-panel').innerText(),/An audit was asked for/);
  await page.locator('#tab-builds .task-panel [data-queue="controls"]').click();
  await page.waitForSelector('#tab-builds .tp-controls [data-queue="do-audit"]');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/audit-now-card-'+(mobile?'phone':'desktop')+'.png'});
  await page.locator(chipSel('job-live')).first().click();
  await until(page,()=>!document.querySelector('#tab-builds .task-panel'),'the card to close');
  calls.length=0;
  const openChip=await page.evaluate(()=>[...document.querySelectorAll('#tab-builds .qchip')].find(c=>/idle-task/.test(c.textContent))?.dataset.job);
  await page.locator(chipSel(openChip)).first().click({button:'right'});
  await page.waitForSelector('.popover.is-open [data-queue="do-audit"]');
  assert.match((await panelFacts(page)).text,/Audit now[\s\S]*Release claims/);
  await page.locator('.popover [data-queue="do-audit"]').click();
  await until(page,()=>/The audit starts within a minute/.test(document.querySelector('.popover')?.innerText||''),'the answer for the open task');
  assert.deepEqual(calls.map(c=>[c.what,c.job]),[['audit','job-open']]);
  assert.equal(errors.length,0);
  await context.close();
 }
 console.log('builds chip popover: right-click, keyboard, long press, question inside the panel, redraw keeps it and a half-typed reason, closes when the task is gone, Steward chip keeps the system menu');
}finally{
 await browser?.close();server.close();
}
