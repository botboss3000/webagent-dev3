import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The build card through a task's whole life and for every kind of build (issue #539): what its strip, its box and its lane
// say, in which one place it stands, and that only what is finished and live is green. The broker update that holds the queue
// is issue-fix-12-pending-record as the live answers had it on 12-23. SHOTS=<folder> saves a picture of every card.
const now=Date.now()/1000,HOLDER='issue-fix-12-pending-record';
const HELD='waits for the maintenance drain of the broker install of task '+HOLDER+' (session Issue fix 12: stale tasks) since 11:31; it starts when that install finishes';
const timings=[['fetching_dependencies',12],['building_tests',410],['running_tests',190]].map(([phase,seconds])=>({phase,seconds,outcome:'completed'}));
const job=(id,task,operation,status,more={})=>({job_id:id,task_id:task,operation,status,phase:status==='running'?'building_api':'finished',created_at:now-1800,started_at:status==='queued'?null:now-1700,
 finished_at:['running','queued'].includes(status)?null:now-600,phase_history:[],summary:'What '+task+' changes',session_name:'Chat of '+task,session_id:'app-'+task,...more});
const check=(id,task,kind,status,more={})=>job(id,task,'check',status,{check_task:kind,summary:'Isolated Cargo '+kind,...more});
const task=(label,paths=[],more={})=>({label,id:label.padEnd(64,'x'),state:'owned',scopes:paths.map(p=>'path:'+p),requested:[],revision:1,epoch:1,created:now-9000,last_activity_at:now-600,session:'Chat of '+label,...more});
const RUST=['crates/modules/chat/src/lib.rs','web/chat/chat.js'],PAGE=['web/admin/pages/usage/usage.js','docs/usage.md'],BROKER=['build-service/host.py','build-service/scheduler.py','tests/test_build_service.py'];
const install=(id,label,state,more={})=>({id,action:'broker_install',state,args:{task_id:label,tree_hash:'9'.repeat(64)},preview:'Install the build broker of '+label,requester:{channel:'ssh',identity:'ar'},undo:'exact',created_at:now-1000,decided_at:state==='pending'?null:now-990,finished_at:null,...more});
// task: [lane, tone, word, what its box or card says]
const EXPECT={
 'draft-task':['idle','idle','draft',/Draft[\s\S]*Being written since[\s\S]*Page usage \(1 file\), Docs \(1 file\)/],
 'checked-task':['idle','ready','ready to release',/Ready to release[\s\S]*Its 2 checks passed[\s\S]*Checks: Combined check passed ✓ [\d:]+, Page test check passed ✓/],
 'half-checked':['idle','danger','check failed',/Broker Python check failed[\s\S]*test_queue_order failed/],
 'failed-release':['idle','danger','release failed',/Release failed[\s\S]*UI tests failed twice/],
 [HOLDER]:['broker','warning','broker update waits',/Broker update by [\s\S]*Broker update waits[\s\S]*Waits for 1 running build and 1 running check to end: run-task[^,]*, check-task[^.]*\. Holds 2 releases since[\s\S]*Test[\s\S]*Checks: Broker Python check passed ✓/],
 'behind-update':['broker','warning','broker update waits',/Another host change goes first: the broker update of task issue-fix-12-pending-record/],
 'asks-update':['host','warning','needs approval',/Broker update needs approval[\s\S]*Approve[\s\S]*Deny/],
 'installed-task':['broker','ready','live, not committed',/Live, not committed[\s\S]*The new broker runs since/],
 'failed-update':['idle','danger','broker update failed',/the trial broker did not start/],
 'uncommitted':['full','ready','live, not committed',/Live, not committed[\s\S]*Its commit is not known here yet/],
 'held-files':['recent','success','live and committed',/Live and committed[\s\S]*file reservations are still held; other work isn’t blocked[\s\S]*in step with the source/],
 'named-commit':['recent','success','live and committed',/Commit d3019eeb\.[\s\S]*file reservations are still held/],
 'closing-failed':['full','danger','live, closing failed',/its closing step failed[\s\S]*the source files changed after the release[\s\S]*Whether it is committed is not known here/],
 'run-task':['full','running','on track',/App release with Rust compile by/],
 'check-task':['checks','running','checking',/Page and asset release \(expected\) by Chat of check-task\. Now: Page test check/],
 'held-task':['full','warning','held',/Held[\s\S]*Waits for the broker update of task issue-fix-12-pending-record \(Chat of issue-fix-12-pending-record\), since/],
 'held-page':['ui','warning','held',/Page and asset release by[\s\S]*Waits for the broker update of task/],
 'done-app':['recent','success','live and committed',/App release with Rust compile[\s\S]*Commit abcdef01/],
 'done-page':['recent','success','live and committed',/Page and asset release/],
 // Two releases went live without an audit (late_audit): a line under Changes, and a warning on the chip only.
 'done-ability':['recent','success','live and committed',/Ability, settings and docs release[\s\S]*A late audit found proven faults; each one is an entry in the issue tracker\./],
 'done-broker':['recent','success','live and committed',/Broker update by/],
 // A continued task: its older release went live unaudited, its newer one was audited. The card speaks of the newer one only.
 'continued-task':['recent','success','live and committed',/^(?![\s\S]*never audited)[\s\S]*Changes: /],
 'done-stable':['recent','success','live and committed',/Stable rebuild of the app[\s\S]*Changes: [^\n]*\n+This release was never audited\./],
 'stopped-task':['recent','idle','release cancelled',/Release was cancelled/],
 'moon-task':['recent','idle','finished',/Unknown kind of build \(moon deploy\)[\s\S]*cannot say whether anything went live/]};
const done=(id,label,operation,more={})=>job(id,label,operation,'completed',{phase_timings:timings,changed_paths:['v3/web/admin/pages/usage/usage.js','v3/docs/usage.md'],rebuild_closeout:{commit:'abcdef0123456789',status:'complete'},...more});
const receipts=[check('c-old','checked-task','ui_test','completed',{created_at:now-4000,finished_at:now-3500}),
 check('c-bad','half-checked','python_test','failed',{created_at:now-4000,finished_at:now-3500,reason:'test_queue_order failed'}),
 done('d-app','done-app','build_deploy'),done('d-page','done-page','ui_deploy'),done('d-ability','done-ability','plugin_deploy',{late_audit:'faults'}),done('d-broker','done-broker','host_service_deploy'),
 ...[['held-files','Current synchronized completed release required'],['named-commit','boom','d3019eeb2abc'],['closing-failed','Checkout differs from the released files; release left uncommitted']].map(([label,reason,commit])=>done('d-'+label,label,'build_deploy',{rebuild_closeout:{status:'failed',reason,...(commit&&{commit})}})),
 done('d-stable','done-stable','build_deploy',{release_mode:'stable',late_audit:'never'}),
 done('d-cont-old','continued-task','build_deploy',{late_audit:'never',created_at:now-5000,started_at:now-4900,finished_at:now-4600}),done('d-cont-new','continued-task','build_deploy'),done('d-moon','moon-task','moon_deploy',{rebuild_closeout:null}),job('d-stop','stopped-task','build_deploy','cancelled')];
const jobs=[...receipts.slice(2).map(({phase_timings,changed_paths,rebuild_closeout,...row})=>row),
 check('c-new','checked-task','combined','completed',{check_parts_result:[{part:'fmt',status:'passed',seconds:3},{part:'ui_test',status:'passed',seconds:80}]}),check('c-fmt','half-checked','fmt','completed'),
 job('r-bad','failed-release','ui_deploy','failed',{reason:'UI tests failed twice: a.mjs'}),check('c-hold',HOLDER,'python_test','completed'),check('c-inst','installed-task','python_test','completed',{finished_at:now-1200}),
 check('c-fail','failed-update','python_test','completed',{finished_at:now-1200}),job('r-live','uncommitted','build_deploy','completed'),
 job('r-run','run-task','build_deploy','running'),check('c-run','check-task','ui_test','running'),
 job('r-held','held-task','build_deploy','queued',{waiting_reason:HELD}),job('r-page','held-page','ui_deploy','queued',{waiting_reason:HELD})];
receipts.push(...jobs.filter(row=>!receipts.some(other=>other.job_id===row.job_id)&&row.finished_at));
const tasks=[task('draft-task',PAGE,{summary:'Usage page: the monthly total stands first [origin=claude-code; session=Chat of draft-task]',audit:{state:'intent_frozen'}}),task('checked-task',PAGE),task('half-checked',BROKER),task('failed-release',PAGE),
 task(HOLDER,BROKER),task('behind-update',BROKER),task('asks-update',BROKER),task('installed-task',BROKER),task('failed-update',BROKER),task('uncommitted',RUST),task('held-files',RUST),task('named-commit',RUST),task('closing-failed',RUST),task('run-task',RUST),task('check-task',PAGE),task('held-task',RUST),task('held-page',PAGE)];
const decisions=[];
const pending=[install('i-ask','asks-update','pending',{preview:'Install broker tree 0123456789ab for task asks-update (stale-tree override).',undo:'exact',passphrase:true,root:true,expires_at:now+3000})];
const recent=[install('i-hold',HOLDER,'running',{install_wait:{phase:'draining',gap:false,since:now-960,at:now-5}}),install('i-behind','behind-update','approved',{waiting_for:'i-hold'}),
 install('i-done','installed-task','done',{finished_at:now-300}),install('i-fail','failed-update','failed',{finished_at:now-300,error:'Traceback\nthe trial broker did not start'}),
 {...install('i-super','','running'),action:'supervisor_update',args:{},preview:'Update the host helper'}];
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>res.end(JSON.stringify(body));
 let body='';for await(const part of req)body+=part;
 if(url.pathname==='/api/v3/auth/me')return reply({is_admin:true,csrf_token:'fixture-csrf'});
 if(url.pathname==='/api/v3/admin/builds')return reply({now:Date.now()/1000,jobs,resources:{},leftovers:[],synchronization:null,board:{notes:[]},scheduler:{tasks,total:tasks.length,offset:0,next_offset:null}});
 if(url.pathname==='/api/v3/admin/host/requests')return reply({pending,recent,windows:{},file_grants:{},terminal_grants:{},window_openers:['app'],approvers:['app']});
 if(url.pathname==='/api/v3/admin/host/requests/i-ask/decision'){decisions.push(JSON.parse(body));return reply({state:'approved'});}
 if(url.pathname==='/api/v3/admin/production')return reply({releases:[],published_version:null});
 if(url.pathname==='/api/v3/admin/builds/scheduler'){
  const asked=JSON.parse(body||'{}');
  if(asked.action==='takeover_preview')return reply({task:tasks.find(item=>item.label===asked.task_id),jobs:[...new Map([...jobs,...receipts].map(row=>[row.job_id,row])).values()].filter(row=>row.task_id===asked.task_id).map(row=>({job_id:row.job_id,status:row.status}))});
  return reply({tasks:[],phases:{}});
 }
 const result=/^\/api\/v3\/admin\/builds\/([^/]+)\/result$/.exec(url.pathname);
 if(result){const row=receipts.find(item=>item.job_id===result[1]);res.statusCode=row?200:404;return reply(row?{job:row}:{});}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  return res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<link rel="stylesheet" href="/web/admin/pages/builds/builds.css"><style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0;background:var(--bg-0);color:var(--fg-1);font-family:system-ui,sans-serif}#tab-builds{padding:12px}</style>'+
   '<section id="tab-builds"></section><script type="module">import {mountBuilds} from "/web/admin/pages/builds/builds.js";mountBuilds(document.querySelector("#tab-builds"));</script>');
 }
 try{
  const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
  res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('{}');}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
if(process.env.FIXTURE_ONLY){console.log('http://127.0.0.1:'+server.address().port+'/fixture');await new Promise(()=>{});}
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const viewport of [{width:390,height:844},{width:1280,height:900}])for(const light of [false,true]){
  const context=await browser.newContext({viewport,colorScheme:light?'light':'dark',reducedMotion:'reduce'}),page=await context.newPage(),errors=[];
  page.on('pageerror',error=>errors.push(error.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
  if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
  await page.waitForSelector('[data-lane=broker] .qchip[data-job="task:'+HOLDER+'"]');
  const shot=async name=>{if(process.env.SHOTS)await page.locator('#tab-builds').screenshot({path:path.join(process.env.SHOTS,name+'-'+viewport.width+(light?'-light':'-dark')+'.png')});};
  // The receipts are read one task at a time: until then a chip says what the list alone tells.
  await page.waitForFunction(()=>['half-checked','closing-failed'].every(id=>document.querySelector('.qchip[data-job="task:'+id+'"]')?.dataset.tone==='danger')
   &&['held-files','named-commit'].every(id=>document.querySelector('[data-lane=recent] .qchip[data-job="task:'+id+'"]')),null,{timeout:15000});
  await shot('lanes');
  // Every unfinished task stands in exactly one place, and a host action that belongs to no open task in the Host lane.
  const chips=await page.evaluate(()=>[...document.querySelectorAll('.qchip')].map(chip=>({task:chip.querySelector('.qchip-name').textContent,lane:chip.closest('.qstrip').dataset.lane,tone:chip.dataset.tone,icon:chip.querySelector('.tone-icon').textContent,job:chip.dataset.job})));
  assert.deepEqual(chips.filter(chip=>chip.lane==='host').map(chip=>chip.task),['asks-update','Update the host helper']);
  for(const [label,[lane,tone,word,says]] of Object.entries(EXPECT)){
   const mine=chips.filter(chip=>chip.task===label);
   assert.deepEqual(mine.map(chip=>chip.lane),[lane],label+' stands in one lane');
   assert.ok(mine[0].icon,label+' has a symbol');
   // A late audit's warning shows on the chip; the card keeps its live tone and says why in its line.
   assert.equal(mine[0].tone,['done-ability','done-stable'].includes(label)?'warning':tone,label+' has its color before its card is opened');
   await page.evaluate(id=>document.querySelector('.qchip[data-job="'+CSS.escape(id)+'"]').click(),mine[0].job);
   const seen=await page.waitForFunction(([label,word,says])=>{const card=document.querySelector('.task-panel');return card?.dataset.taskId===label&&card.querySelector('.bc-face .bc-word').textContent==='('+word+')'&&new RegExp(says).test(card.innerText)?{tone:card.querySelector('.bc-strip').dataset.tone,text:card.innerText,count:document.querySelectorAll('.task-panel').length,session:card.querySelector('.tp-session,.tp-session-link')?.textContent}:null;},[label,word,says.source],{timeout:8000})
    .then(handle=>handle.jsonValue()).catch(async()=>{throw Error(label+' never said ('+word+'): '+await page.evaluate(()=>document.querySelector('.task-panel')?.innerText));});
   assert.equal(seen.tone,tone,label);assert.equal(seen.count,1);assert.match(seen.text,says,label);assert.equal(seen.session,'Chat of '+label);
   assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,label+' runs past the side');
   await shot(label);
   await page.evaluate(()=>document.querySelector('.tp-close').click());
  }
  // The chip of a release never audited says so in its spoken name, not by colour alone.
  const spokenName=await page.evaluate(()=>{const chip=[...document.querySelectorAll('[data-lane=recent] .qchip')].find(node=>node.querySelector('.qchip-name')?.textContent==='done-stable');return [chip.getAttribute('aria-label'),chip.title,chip.innerText].join(' ');});
  assert.match(spokenName,/never audited/);
  // The task's own words come first; a card whose request waits for a decision takes it.
  await page.click('.qchip[data-job="task:draft-task"]');
  assert.equal(await page.textContent('.tp-name'),'Usage page: the monthly total stands first');
  await page.click('.qchip[data-job="task:asks-update"]');
  // Approve and Deny stand on the task's own card, reachable, and nothing else is needed to decide.
  await page.waitForSelector('.task-panel[data-task-id=asks-update] .ha-approval [data-queue=approve]:not(:disabled)');
  await page.waitForSelector('.task-panel[data-task-id=asks-update] .ha-approval [data-queue=deny]:not(:disabled)');
  assert.equal(await page.evaluate(()=>{const b=document.querySelector('.ha-approval [data-queue=approve]');b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();return document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)===b;}),true);
  // The card says exactly what is approved, above the buttons; without the password nothing is sent.
  const shown=await page.innerText('.ha-approval');
  assert.match(shown,/\(stale-tree override\)[\s\S]*Expires[\s\S]*Host password[\s\S]*Approve/);
  await shot('approval');
  decisions.length=0;
  await page.click('.ha-approval [data-queue=approve]');
  await page.waitForFunction(()=>document.activeElement?.id==='ha-password-i-ask');
  assert.equal(decisions.length,0);
  await page.fill('#ha-password-i-ask','synthetic');
  await page.click('.ha-approval [data-queue=approve]');
  await page.waitForFunction(()=>!document.querySelector('.ha-approval [data-queue=approve]')?.disabled);
  assert.deepEqual(decisions.map(row=>row.decision),['approve']);
  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('build card: every state and kind says what it is, in one lane, green only when live; phone and desktop, dark and light pass');
}finally{await browser?.close();server.close();}
