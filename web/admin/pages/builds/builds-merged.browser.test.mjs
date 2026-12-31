import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// A merged build belongs to no task. Its card shows the broker's own steps, read under its job ID, and the releases inside
// with session and files. When the list stops answering, neither card nor chip says "On track" or counts on.
const GROUP='187b8ce2-3a03-49ea-bdcb-1e562bfd5ecb',now=()=>Date.now()/1000,began=now()-900;
const members=[['5e5f971b-1b35-465c-9a51-f3ce1a6cb2e9','automation-overdue-wait','Night D','Overdue automations wait',['v3/docs/removable-modules.md']],
 ['65bfa514-e123-422c-ba94-d4435041603c','issue-fix-13-empty-step','Issue fix 13','A run no longer repeats an empty step',['v3/crates/modules/engine/src/runtime/batch.rs','v3/crates/modules/engine/src/runtime/recovery.rs']]];
let noDetail=false,badFile=false,answers=true,finished=false,broken=false,split=false,partDetail=false,stuck=false,withCheck=false,asked=[];
const group=()=>({job_id:GROUP,operation:'build_deploy',status:broken?'failed':finished?'completed':'running',reason:broken?'error[E0599]: no method named `create_guest_account`':null,phase:finished?'finished':'building_api',created_at:began-20,started_at:began,
 finished_at:finished?began+900:null,summary:'Merged build of 2 releases',phase_history:[{at:began,phase:'building_api'}]});
const jobs=()=>[...(split?[]:[group()]),...members.map(([job_id,task_id,session_name,summary])=>({job_id,task_id,session_name,operation:'build_deploy',status:split?'queued':broken?'failed':finished?'completed':'running',phase:split?'rebuilding_after_merge':'batched_waiting',
 created_at:began-600,started_at:finished&&!broken?began:null,finished_at:finished?began+900:null,summary:(split?'':'Merged with 1 others · ')+summary,progress_note:'Building inside merged build 187b8ce2'})),
 ...(withCheck?[{job_id:'job-check',task_id:members[1][1],operation:'check',status:'queued',phase:'waiting',created_at:began+30,summary:'Isolated Cargo check'}]:[]),...(finished?[]:[{job_id:'job-waits',task_id:'waiting-task',session_name:'Night W',operation:'build_deploy',status:'queued',phase:'waiting',created_at:began,summary:'Waits its turn'}])];
const steps=[{id:'1',name:'offline dependency check',normal:[8,43],seconds:24,started_at:began,state:'done',where:'server'},
 {id:'2',name:'test build',normal:[108,190],seconds:150,started_at:began+30,state:'done',where:'server'},{id:'3',name:'optimized compile',normal:[211,1335],seconds:700,started_at:began+200,state:'running',where:'server'}];
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){if(answers)reply({jobs:jobs(),parked:finished?[]:[{job_id:'job-parked',task_id:'parked-task',session:'Night P',summary:'In audit',parked_at:began+600,park_expires_at:began+3600,extendable:true}],resources:{},leftovers:[],board:{notes:[]},synchronization:null,scheduler:{tasks:[],total:0,offset:0,next_offset:null}});return;}
 if(url.pathname==='/api/v3/builds/tasks/'+GROUP){asked.push(GROUP);if(noDetail){res.statusCode=404;reply({});return;}
  reply({now:now(),task:{task_id:GROUP,name:'Merged build of 2 releases',status:'running',jobs:[{job_id:GROUP,kind:'build',status:'running',snapshot_at:now(),snapshot:{status:'running',job_normal:{},finished_stages:[],running_stages:[],upcoming_stages:[],class:'build_deploy',idle_seconds:stuck?2000:2,remaining_seconds:[300,600],
   detail:{steps,merge:{group:GROUP,role:'group',members:members.map(([job_id,task_id])=>({job_id,task_id,route:'unchecked',status:'running'}))}}}}]}});return;}
 const part=members.find(([,task])=>url.pathname==='/api/v3/builds/tasks/'+task);
 if(part&&partDetail){reply({now:now(),task:{task_id:part[1],name:part[3],status:'running',jobs:[{job_id:part[0],kind:'build',status:'running',snapshot_at:now(),snapshot:{status:'running',merge_quiet:true,idle_seconds:0,progress_note:'Building in a merged build of 2 releases',
  detail:{steps:[],merge:{group:GROUP,role:'member',members:members.map(([job_id,task_id])=>({job_id,task_id}))}}}}]}});return;}
 const result=/^\/api\/v3\/admin\/builds\/([^/]+)\/result$/.exec(url.pathname);
 if(result){if(badFile&&result[1]===members[0][0]){badFile=false;res.statusCode=503;reply({});return;}
  if(noDetail&&result[1]===GROUP||/^job-/.test(result[1])){res.statusCode=404;reply({});return;}
  const member=members.find(([id])=>id===result[1]);
  reply({job:member?{job_id:member[0],task_id:member[1],status:broken?'failed':finished?'completed':'running',operation:'build_deploy',finished_at:began+900,changed_paths:member[4],...(finished&&!broken?{rebuild_closeout:{commit:member[0].slice(0,8)+'0000'}}:{})}:{...group(),summary:{phase:'finished'},merge_members:members.map(([id])=>id),phase_timings:[{phase:'compile_test',seconds:150,outcome:'completed'},{phase:'compile_release',seconds:700,outcome:broken?'failed':'completed'}]}});return;}
 if(url.pathname.startsWith('/api/')){reply({});return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><html data-theme-mode="light"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css">'+
   '<link rel="stylesheet" href="/web/admin/pages/builds/builds.css"><style>*{box-sizing:border-box}html,body{margin:0;height:auto;overflow:auto}</style><section id="tab-builds"></section>'+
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
const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
try{
 for(const width of[390,1280]){
  answers=true;finished=broken=noDetail=split=partDetail=stuck=withCheck=false;badFile=true;asked=[];
  const page=await browser.newPage({viewport:{width,height:900}}),errors=[];page.on('pageerror',error=>errors.push(error.message));
  await page.clock.install({time:Date.now()});
  const card=page.locator('.task-panel'),chip=page.locator('.qchip[data-job="'+GROUP+'"]'),text=async()=>(await card.innerText()).replace(/\s+/g,' ');
  const shot=async name=>{if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/merged-'+name+'-'+width+'.png',fullPage:true});};
  await page.goto(base+'/fixture?job_id='+GROUP);
  if(!await card.count())await chip.click();
  await page.waitForFunction(()=>/2 files/.test(document.querySelector('.bc-inside')?.textContent||''));
  // Its real steps, asked for under its job ID.
  assert.ok(asked.length);
  await page.waitForFunction(()=>/Optimized compile/.test(document.querySelector('.task-panel').textContent));
  // A file list that could not be read is asked for again.
  assert.equal(badFile,false);await page.clock.fastForward(11000);await page.waitForFunction(()=>/Docs \(1 file\)/.test(document.querySelector('.bc-inside').textContent));
  let said=await text();
  assert.doesNotMatch(said,/No step timings recorded|no session known|Its files are not listed/);
  assert.match(said,/shared by 2 releases/);
  // The releases inside, each with its session and files.
  const rows=await page.locator('.bc-inside li').allInnerTexts();
  assert.match(rows[0],/^automation-overdue-wait \(Night D\): Overdue automations wait\. Changes: Docs \(1 file\)\.$/);
  assert.match(rows[1],/^issue-fix-13-empty-step \(Issue fix 13\): .*Changes: App module engine \(2 files\)\.$/);
  assert.equal(await card.getAttribute('data-card'),GROUP);
  assert.match(await chip.getAttribute('aria-label'),/on track$/);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  // The build's chip stands left of its releases' chips, and all of them show its progress: colour, fill, time and flashing dot.
  const lane=lane=>page.evaluate(lane=>[...document.querySelectorAll('.qstrip[data-lane="'+lane+'"] .qchip')].map(node=>({job:node.dataset.job,left:node.getBoundingClientRect().left,shows:[node.dataset.tone,node.querySelector('.qchip-time').textContent,node.querySelector('.is-fill').getAttribute('style'),node.querySelector('.tone-icon').className].join('|')})),lane);
  const together=[GROUP,...members.map(([id])=>id)];
  const same=chips=>{assert.deepEqual(chips.slice(0,3).map(item=>item.job),together);assert.ok(chips[0].left<chips[1].left&&chips[1].left<chips[2].left);assert.equal(new Set(chips.slice(0,3).map(item=>item.shows)).size,1,JSON.stringify(chips));return chips[0].shows;};
  const first=same(await lane('full'));assert.match(first,/^running\|/);
  assert.notEqual((await lane('full'))[3].shows,first);
  await page.clock.fastForward(60000);await page.waitForTimeout(50);assert.notEqual(same(await lane('full')),first,'they move together');
  await shot('running');
  // A release's chip still opens its own card, with the same progress on it.
  await page.locator('.qchip[data-job="'+members[0][0]+'"]').click();await page.waitForFunction(id=>document.querySelector('.task-panel')?.dataset.card===id,members[0][0]);
  assert.equal(await page.locator('.task-panel .bc-strip').getAttribute('data-tone'),'running');assert.match(await page.locator('.task-panel .bc-strip').innerText(),/on track/i);
  assert.ok((await text()).includes(await page.evaluate(at=>'Started '+new Date(at*1000).toLocaleTimeString([],{hour:'numeric',minute:'2-digit'}).replace(/ ?[AP]M/i,''),began)),'the card says when the build started');
  await shot('member');
  // The same with the step detail of each release read, also beside a newer check of one of them.
  partDetail=withCheck=true;await page.clock.fastForward(11000);await page.locator('.qchip[data-job=job-check]').waitFor();await page.waitForTimeout(100);same(await lane('full'));
  // Stuck: all of them red, and no dot flashes.
  stuck=true;await page.clock.fastForward(11000);await page.waitForFunction(()=>document.querySelector('.task-panel .bc-strip').dataset.tone==='danger');
  assert.match(same(await lane('full')),/^danger\|/);assert.equal(await page.locator('.task-panel .bc-strip .is-live').count(),0);
  stuck=withCheck=false;
  // The build failed and split: its releases wait again, each for itself.
  split=true;await page.clock.fastForward(11000);await page.waitForFunction(id=>!document.querySelector('.qchip[data-job="'+id+'"]'),GROUP);
  assert.deepEqual((await lane('full')).filter(item=>members.some(([id])=>id===item.job)).map(item=>item.shows.split('|')[0]),['warning','warning']);
  split=false;await page.clock.fastForward(11000);await chip.waitFor();await chip.click();await page.waitForFunction(()=>document.querySelectorAll('.bc-inside li').length===2);
  // The broker stops answering: nothing is said or counted as if it were now.
  answers=false;
  await page.clock.fastForward(60000);
  await page.waitForFunction(()=>/The broker has not answered since/.test(document.querySelector('.task-panel').textContent));
  const strip=page.locator('.task-panel .bc-strip');
  assert.match(await strip.innerText(),/last known at/i);assert.equal(await strip.getAttribute('data-tone'),'idle');
  assert.match(await chip.getAttribute('aria-label'),/last known at/);
  assert.doesNotMatch(await text(),/on track/i);
  const before=[await text(),await chip.innerText()];
  await page.clock.fastForward(120000);
  assert.deepEqual([await text(),await chip.innerText()],before,'nothing counts on');
  await shot('old');
  // A waiting release and one in its audit stand still too.
  for(const job of['job-waits','job-parked']){
   await page.locator('.qchip[data-job="'+job+'"]').click();await page.waitForFunction(id=>document.querySelector('.task-panel')?.dataset.card===id,job);
   assert.match(await strip.innerText(),/last known at/i,job);const face=()=>page.evaluate(id=>document.querySelector('.task-panel').innerText+document.querySelector('.qchip[data-job="'+id+'"]').outerHTML+document.querySelector('.task-panel .bc-strip').outerHTML,job).then(all=>all.match(/\d[\d.:]*/g).join(' '));
   await page.waitForFunction(()=>!/Reading /.test(document.querySelector('.task-panel').textContent));const then=await face();await page.clock.fastForward(180000);assert.equal(await face(),then,job+' stands still');
  }
  const asks=asked.length,stood=await page.evaluate(()=>JSON.parse(sessionStorage.getItem('v3-builds-last-answer')).at);
  // Coming back later draws the kept copy first, and says what it is.
  await page.goto(base+'/fixture?again');await chip.waitFor();await chip.click();
  await page.waitForFunction(()=>/This is how it stood at .* The broker is being asked for a fresh answer/.test(document.querySelector('.task-panel')?.textContent||''));
  assert.match(await strip.innerText(),/last known at/i);
  // The step read answers, the list does not: no fresh steps on the old copy, and the copy keeps its own time.
  await page.clock.fastForward(12000);assert.equal(asked.length,asks);assert.equal(await page.evaluate(()=>JSON.parse(sessionStorage.getItem('v3-builds-last-answer')).at),stood);
  // Without the step read or the record: no invented count, and the stand-in steps stand still on an old copy as well.
  answers=noDetail=true;await page.evaluate(()=>sessionStorage.clear());await page.goto(base+'/fixture?bare');await chip.click();
  await page.waitForFunction(()=>/No step timings recorded/.test(document.querySelector('.task-panel').textContent));said=await text();assert.doesNotMatch(said,/shared by/);assert.match(said,/not known yet/);
  answers=false;await page.clock.fastForward(60000);await page.waitForFunction(()=>/The broker has not answered since/.test(document.querySelector('.task-panel').textContent));
  const bare=await text();await page.clock.fastForward(180000);assert.equal(await text(),bare);noDetail=false;
  // Finished: the job record tells the steps and the releases.
  answers=true;finished=true;
  await page.goto(base+'/fixture?job_id='+GROUP);await page.waitForFunction(()=>document.querySelectorAll('.bc-inside li').length===2);
  await page.waitForFunction(()=>/Live and committed/.test(document.querySelector('.task-panel').textContent));
  said=await text();assert.match(said,/Merged build \(live and committed\)/);assert.match(said,/Each release has its own commit/);assert.match(said,/Commit 5e5f971b\./);assert.match(said,/Compile 14 min/);assert.doesNotMatch(said,/Running for|Since its last output/);
  assert.doesNotMatch(said,/no session known|stages follow/);
  assert.deepEqual((await lane('recent')).map(item=>item.job).slice(0,3),together);
  await shot('finished');
  // Failed: red, with the step that failed and the releases inside.
  broken=true;await page.goto(base+'/fixture?job_id='+GROUP+'&failed');await page.waitForFunction(()=>document.querySelectorAll('.bc-inside li').length===2&&/Release failed/.test(document.querySelector('.task-panel').textContent));
  said=await text();assert.equal(await strip.getAttribute('data-tone'),'danger');assert.match(said,/create_guest_account/);assert.match(said,/issue-fix-13-empty-step/);assert.doesNotMatch(said,/Commit /);
  await page.waitForFunction(()=>document.querySelector('.bc-tab[data-state=failed]'));
  await shot('failed');
  assert.deepEqual(errors,[]);await page.close();
 }
 console.log('builds merged card: real steps, releases inside with session and files, an old copy never says on track or counts on; phone and desktop pass');
}finally{await browser.close();server.closeAllConnections();server.close();}
