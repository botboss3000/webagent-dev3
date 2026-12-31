import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// A card's audits (build-audits.js): the two lines with result and counts, their panel by resting pointer and by press, the
// two switches of a waiting build in Controls, and the handover of a finished one.
const now=Math.floor(Date.now()/1000);
const jobs=[
 {job_id:'job-wait',task_id:'waiting-task',operation:'build_deploy',status:'queued',phase:'queued',created_at:now-300,queue_place:1,summary:'Waiting change'},
 {job_id:'job-live',task_id:'live-task',operation:'ui_deploy',status:'completed',phase:'completed',created_at:now-900,started_at:now-800,finished_at:now-500,rebuild_closeout:{commit:'c'.repeat(40)},summary:'Live change'}];
const off=()=>({on:false,set:null,locked:''});
const answers={
 'job-wait':{job_id:'job-wait',release:'job-wait',commit:null,switches:{setting:'off',pre:off(),post:off()},audits:[]},
 'job-live':{job_id:'job-live',release:'job-live',commit:'c'.repeat(40),switches:{setting:'blocking',pre:{on:true,set:null,locked:'This release is live.'},post:{on:true,set:{on:true,by:'admin',at:now-700},locked:'This release is live.'}},
  audits:[{audit_id:'a1',stage:'pre',result:'passed',by:'app',who:null,asked:false,at:now-600,runs:2,send_backs:1,said:'',faults:[{number:1,status:'withdrawn',text:'The menu could overlap.',issue:null}],
    sessions:[{role:'prebuild',session_id:'chat-old',status:'done',at:now-760,said:'First answer'},{role:'prebuild',session_id:'chat-new',status:'done',at:now-650,said:'No fault is left.'}]},
   {audit_id:'a2',stage:'post',result:'faults',by:'outside',who:'Reviewer',asked:true,at:now-400,runs:1,send_backs:0,said:'The date is wrong.',sessions:[],faults:[{number:1,status:'stands',text:'The date is wrong.',issue:77,issue_status:'open'}]}]}};
const calls=[];
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost'),reply=(body,status=200)=>{res.writeHead(status,{'content-type':'application/json'});res.end(JSON.stringify(body));};
 const body=()=>new Promise(resolve=>{let raw='';req.on('data',c=>raw+=c);req.on('end',()=>resolve(raw?JSON.parse(raw):{}));});
 if(url.pathname==='/api/v3/auth/me')return reply({is_admin:true,csrf_token:'fixture-csrf'});
 if(url.pathname==='/api/v3/admin/builds')return reply({jobs,resources:{},leftovers:[],board:{notes:[]},synchronization:null,scheduler:{tasks:[],total:0,offset:0,next_offset:null}});
 if(url.pathname==='/api/v3/admin/configuration/build_audit')return reply({id:'build_audit',config:{},digest:'d'});
 const m=/^\/api\/v3\/admin\/builds\/([^/]+)\/(audits|audit-switch|audit-handover)$/.exec(url.pathname);
 if(m?.[2]==='audits')return reply(answers[m[1]]);
 if(m?.[2]==='audit-switch'){
  const sent=await body();calls.push({job:m[1],...sent});
  if(sent.stage==='post')return reply({error:'It is going live now.'},409);
  answers[m[1]].switches[sent.stage]={on:sent.on,set:{on:sent.on,by:'admin',at:now},locked:''};return reply({});}
 if(m?.[2]==='audit-handover'){calls.push({job:m[1],hand:true});return reply({audit_id:'a3',brief:'# Your guidance\n\nJudge it.'});}
 if(url.pathname.startsWith('/api/'))return reply({});
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   ['shared-assets/shared/css/design-system','boot/boot','shell/tokens','shell/shell','components/list/list','components/config-controls/config-controls','components/config-rows/config-rows','admin/pages/builds/builds'].map(f=>'<link rel="stylesheet" href="/web/'+f+'.css">').join('')+
   '<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0}</style><section id="tab-builds"></section>'+
   '<script type="module">import {mountBuilds} from "/web/admin/pages/builds/builds.js";mountBuilds(document.querySelector("#tab-builds"));</script>');
  return;
 }
 try{
  const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
  res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end();}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const base='http://127.0.0.1:'+server.address().port;
const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||undefined,args:['--no-sandbox']});
const shot=async(page,name)=>{if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'audits-'+name+'.png')});};
try{
 for(const [name,width,touch] of [['desktop',1280,false],['phone',390,true]]){
  answers['job-wait'].switches.pre=off();calls.length=0;
  const context=await browser.newContext({viewport:{width,height:900},hasTouch:touch,isMobile:touch});
  const page=await context.newPage();
  const errors=[];page.on('pageerror',error=>errors.push(error.message));
  // The first copy is refused, as a browser does when the press is too long ago.
  await page.addInitScript(()=>{let tries=0;Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>{if(++tries===1)throw Error('not allowed');window.copied=text;}}});});
  await page.goto(base+'/fixture');

  // A finished release: both lines, and the panel with the last answer, the chats and the issue.
  await page.locator('.qchip[data-job="job-live"]').click();
  const line=stage=>page.locator('.bc-audit[data-stage="'+stage+'"]');
  await line('pre').waitFor();
  assert.match(await line('pre').innerText(),/Audit before release\s+on · passed · 2 runs, 1 send-back, 0 faults/);
  assert.match(await line('post').innerText(),/Audit after release\s+on · found faults · by an outside agent · 1 run, 1 fault/);
  if(touch)await line('pre').tap();else await line('pre').hover();
  const panel=page.locator('.popover[data-source="build-audit"]');
  await panel.waitFor();
  const said=await panel.innerText();
  assert.match(said,/No fault is left\./);assert.doesNotMatch(said,/First answer/);
  assert.match(said,/Followed this page’s Auditors setting at its release \(on\)/);
  assert.equal(await panel.locator('a').first().getAttribute('href'),'/app?session_id=chat-new');
  if(process.env.SHOTS)await page.waitForTimeout(500);
  await shot(page,name+'-panel');
  if(touch)await page.keyboard.press('Escape');
  else{
   // The pointer may go into the panel; once it has left both, the panel closes.
   await panel.hover();await page.waitForTimeout(500);assert.equal(await panel.count(),1);
   await page.mouse.move(1270,890);await page.mouse.move(1260,880);
  }
  await panel.waitFor({state:'detached'});
  if(touch)await line('post').tap();else await line('post').click();
  await panel.waitFor();
  assert.match(await panel.innerText(),/outside the app by Reviewer[\s\S]*The date is wrong[\s\S]*Issue #77 \(open\)/);
  assert.match(await panel.innerText(),/Turned on for this build by admin/);
  assert.equal(await panel.locator('.bc-audit-faults a').getAttribute('href'),'/app?tab=app&appView=issues');
  await page.keyboard.press('Escape');await panel.waitFor({state:'detached'});

  // The handover: a refused copy keeps the brief, and the next press copies it without asking again.
  await page.locator('.task-panel [data-queue="controls"]').click();
  const hand=page.locator('[data-queue="do-hand"]');
  await hand.click();await page.getByText('Press Hand over audit once more').first().waitFor();
  await hand.click();await page.getByText('The brief is copied').first().waitFor();
  assert.equal(await page.evaluate(()=>window.copied),'# Your guidance\n\nJudge it.');
  assert.deepEqual(calls,[{job:'job-live',hand:true}]);
  assert.equal(await page.locator('[role="switch"][data-queue^="do-audit"]').count(),0);

  // A waiting build: a switch for each audit, and the broker's reason when it refuses.
  await page.locator('.qchip[data-job="job-wait"]').click();
  const toggle=stage=>page.locator('.task-panel [data-queue="do-audit-'+stage+'"]');
  if(!await toggle('pre').count())await page.locator('.task-panel [data-queue="controls"]').click();
  await toggle('pre').waitFor();
  assert.equal(await toggle('pre').getAttribute('aria-checked'),'false');
  await toggle('pre').click();
  await page.locator('.task-panel [data-queue="do-audit-pre"][aria-checked="true"]').waitFor();
  await page.getByText('Turned on for this build by admin').first().waitFor();
  assert.deepEqual(calls[1],{job:'job-wait',stage:'pre',on:true});
  await toggle('post').click();
  await page.getByText('It is going live now.').first().waitFor();
  assert.equal(await toggle('post').getAttribute('aria-checked'),'false');
  await shot(page,name+'-switches');
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'no sideways scroll');
  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('build audits on the card: ok');
}finally{await browser.close();server.close();}
