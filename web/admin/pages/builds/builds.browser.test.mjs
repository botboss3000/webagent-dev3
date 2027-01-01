import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The Auditors section: a collapsed heading with the saved mode and an unsaved note; one row with the three choices
// Off / Report only / Blocking as plain radio lines (no agent menus: the Build Auditor and the Broker Steward are fixed
// agents); and one digest-fenced save through the admin config route that keeps the agent ids already saved.
// An old file without `auditor`: the report-only auditor runs, and retired roles still name agents.
const oldConfig=()=>({_instructions:'Auditor roles for the build audit pipeline.',prebuild:'',postbuild:'aud-b',second:'aud-c',docs:'',report:'aud-a'});
let config=oldConfig();
let digest='digest-1';
// The Steward lane's data: one open incident, one waiting on the user, one closed, and repeats.
const cleared=[];let refuseClear=false;
const steward={summary:{open:2,longest_wait_seconds:3900,runs_active:1,waiting_on_user:1},
 open:[{id:1,rule:'stage_stalled',title:'Compile stage silent for 40 min with a long title that must wrap on a phone',task:'very-long-task-label-for-wrapping-checks',task_session:'Build chat',waited_seconds:3900,waiting_on_user:false,steward_action:'Nudged the owner',steward_session_id:'st-1'},
  {id:2,rule:'approval_waiting',title:'Approval card open',task:'task-b',task_session:'Other chat',waited_seconds:120,waiting_on_user:true,steward_action:null,steward_session_id:null}],
 recent_closed:[{id:'i-c',rule:'queued_idle',title:'Idle queue',task:'task-c',waited_seconds:600,cause:'stale claim',fix_task:'fix-claims',fix_commit:'abcdef0123456789'}],
 repeats:{queued_idle:3,stage_stalled:1}};
const puts=[];
let limits={text:JSON.stringify({_instructions:'Limits.',check_compile_minutes:20,audit_minutes:15}),digest:'l-1'};
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply({jobs:[{job_id:'job-skip-1',task_id:'task-skip',operation:'deploy',status:'completed',phase:'finished',created_at:1,started_at:1,finished_at:2,
  summary:'Skipped audit fixture',audit_skipped:['prebuild','docs'],log:'compile output line',session_name:'Owner chat',session_id:'sess-owner-1'}],resources:{},leftovers:[],board:{notes:[]},synchronization:null,steward:{...steward,open:steward.open.filter(i=>!cleared.includes(i.id))}});return;}
 if(url.pathname==='/api/v3/admin/builds/steward/dismiss'){
  let raw='';for await(const chunk of req)raw+=chunk;
  if(refuseClear){res.statusCode=409;reply({error:'The broker is busy'});return;}
  assert.equal(req.headers['x-csrf-token'],'fixture-csrf');
  const {incident_ids}=JSON.parse(raw);cleared.push(...incident_ids);reply({cleared:incident_ids});return;
 }
 if(url.pathname==='/api/v3/admin/system/loops'){reply({loops:[]});return;}
 // An older job, outside the list: the direct link reads its receipt.
 if(url.pathname==='/api/v3/admin/builds/job-old-9/result'){reply({job:{job_id:'job-old-9',task_id:'task-old',operation:'ui_deploy',status:'failed',
  phase:'finished',created_at:1,started_at:1,finished_at:5,summary:'Old linked release',reason:'UI tests failed twice: v3/web/a.test.mjs',session_name:'Old chat'}});return;}
 if(url.pathname==='/api/v3/admin/config-files/config/system/build-limits.json'){
  if(req.method==='PUT'){
   let raw='';for await(const chunk of req)raw+=chunk;
   const body=JSON.parse(raw);assert.equal(req.headers['x-csrf-token'],'fixture-csrf');
   if(body.expected_digest!==limits.digest){res.statusCode=409;reply({error:'File changed; reload before saving'});return;}
   limits={text:body.text,digest:limits.digest+'x'};
  }
  reply({...limits});return;
 }
 if(url.pathname==='/api/v3/admin/configuration/build_audit'){
  if(req.method==='PUT'){
   const body=await new Promise((resolve,reject)=>{let raw='';req.on('data',chunk=>raw+=chunk);req.on('end',()=>resolve(JSON.parse(raw)));req.on('error',reject);});
   puts.push({body,csrf:req.headers['x-csrf-token']});
   if(body.expected_digest!==digest){res.statusCode=409;reply({error:'Configuration changed; reload it first'});return;}
   config=body.config;digest=digest==='digest-1'?'digest-2':'digest-3';
   reply({id:'build_audit',digest,restart_required:false});return;
  }
  reply({id:'build_audit',config,digest});return;
 }
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   // The app shell's own stylesheets (web/index.html), so the page is checked with its real styles.
   '<link rel="stylesheet" href="/web/boot/boot.css"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/scrollbars/scrollbars.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/components/page-compat/page-compat.css"><link rel="stylesheet" href="/web/components/models/models-base.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/model-analytics.css"><link rel="stylesheet" href="/web/components/models/model-menu.css"><link rel="stylesheet" href="/web/components/models/save-indicator.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/models/delete-control.css"><link rel="stylesheet" href="/web/components/search-field/search-field.css"><link rel="stylesheet" href="/web/components/plan-panel/plan-panel.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/subpage-list/subpage-list.css"><link rel="stylesheet" href="/web/content/content.css"><link rel="stylesheet" href="/web/components/badge/badge.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/card/card.css"><link rel="stylesheet" href="/web/components/confirm-dialog/confirm-dialog.css"><link rel="stylesheet" href="/web/components/grid/grid.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/chat/controls/session-title/session-title.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/session/shelf.css"><link rel="stylesheet" href="/web/chat/controls/session-dropdown/row.css"><link rel="stylesheet" href="/web/chat/composer-above.css"><link rel="stylesheet" href="/web/chat/composer/composer.css"><link rel="stylesheet" href="/web/chat/controls/input/input.css"><link rel="stylesheet" href="/web/components/refresh/refresh.css"><link rel="stylesheet" href="/web/components/control-box/control-box.css"><link rel="stylesheet" href="/web/components/press/press.css">'+
   '<link rel="stylesheet" href="/web/components/list/list.css">'+
   '<link rel="stylesheet" href="/web/components/config-controls/config-controls.css">'+
   '<link rel="stylesheet" href="/web/components/config-rows/config-rows.css">'+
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

// The build-audit choice that is checked, and which choices are disabled.
const modes=page=>page.evaluate(()=>{const inputs=[...document.querySelectorAll('#tab-builds .build-auditors input[type=radio]')];
 return {count:inputs.length,checked:inputs.find(i=>i.checked)?.value||'',disabled:inputs.filter(i=>i.disabled).map(i=>i.value)};});
const pick=(page,value)=>page.evaluate(value=>document.querySelector('#tab-builds .build-auditors input[type=radio][value='+value+']').click(),value);
const auditStyle=page=>page.evaluate(()=>{
 const rows=[...document.querySelectorAll('#tab-builds .build-auditors .cfr-row')];
 const choices=[...document.querySelectorAll('#tab-builds .build-auditors .ctl-choice')];
 const save=document.querySelector('#tab-builds .build-auditors .cfr-form-bar .btn-primary');
 // Each control is scrolled into view first, so what stands above it never pushes it off screen.
 const box=element=>{element.scrollIntoView({block:'center'});const r=element.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height,
  hit:(()=>{const x=r.left+r.width/2,y=r.top+r.height/2;const found=document.elementFromPoint(x,y);return found===element||element.contains(found);})()};};
 const offenders=[...document.querySelectorAll('#tab-builds *')].filter(el=>{const r=el.getBoundingClientRect();return r.width>0&&(r.right>innerWidth+0.5||r.left<-0.5);})
  .slice(0,12).map(el=>{const r=el.getBoundingClientRect();return {tag:el.tagName,cls:String(el.className).slice(0,80),left:Math.round(r.left),right:Math.round(r.right),width:Math.round(r.width)};});
 const borders=element=>['Top','Right','Bottom','Left'].map(side=>parseFloat(getComputedStyle(element)['border'+side+'Width'])||0);
 return {innerWidth,scrollWidth:document.documentElement.scrollWidth,offenders,
  rows:rows.map(box),choices:choices.map(box),save:box(save),
  // The radio lines are plain: no frame around the three, none between them, none on the list holding the row.
  frames:{choices:borders(document.querySelector('#tab-builds .build-auditors .ctl-choices')),list:borders(document.querySelector('#tab-builds .build-auditors .list')),
   lines:choices.map(borders)},
  fg:getComputedStyle(document.body).getPropertyValue('--fg-1').trim()};
});

let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  for(const light of[false,true]){
   config=oldConfig();
   digest='digest-1';puts.length=0;
   const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:900},isMobile:mobile,hasTouch:mobile,
    colorScheme:light?'light':'dark'});
   const page=await context.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
   await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditors .cfr-row').length===1);
   if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
   // The Auditors section starts collapsed; its heading says the saved mode only.
   const heading=()=>page.evaluate(()=>{const d=document.querySelector('#tab-builds .build-auditors');
    return {open:d.open,text:d.querySelector('.build-auditors-summary').textContent,unsaved:!d.querySelector('.build-auditors-unsaved').hidden};});
   let head=await heading();
   assert.equal(head.open,false);
   assert.match(head.text,/^Auditors\s*Report only/);
   assert.ok(!/enabled|\//.test(head.text),'the heading says the mode only: '+head.text);
   assert.equal(head.unsaved,false);
   await page.locator('#tab-builds .build-auditors-summary').click();
   assert.equal((await heading()).open,true);
   // With the app's real styles: the Save button's label shows, every heading and help line starts on one edge,
   // and help lines wrap instead of ending in "…".
   const look=await page.evaluate(()=>{const save=document.querySelector('#tab-builds .build-auditors .cfr-form-bar .btn-primary');const c=getComputedStyle(save);
     const left=e=>Math.round(e.getBoundingClientRect().left);const rows=[...document.querySelectorAll('#tab-builds .build-auditors .cfr-row')];
     return {label:save.textContent.trim(),fg:c.color,bg:c.backgroundColor,visible:save.getBoundingClientRect().width>0,
      names:rows.map(r=>left(r.querySelector('.list-title'))),hints:rows.map(r=>r.querySelector('.list-hint')).filter(Boolean).map(left),
      clipped:rows.map(r=>r.querySelector('.list-hint')).filter(d=>d&&d.scrollHeight>d.clientHeight+1).map(d=>d.textContent)};});
   assert.equal(look.label,'Save auditors');
   assert.ok(look.visible&&look.fg!==look.bg,'the Save label differs from its background: '+look.fg+' on '+look.bg);
   assert.equal(new Set([...look.names,...look.hints]).size,1,'headings and help lines share one left edge: '+JSON.stringify(look));
   assert.deepEqual(look.clipped,[]);
   // One row of three choices with Report only checked, nothing disabled, and no agent menus.
   assert.equal(await page.locator('#tab-builds .build-auditors select').count(),0);
   assert.deepEqual(await modes(page),{count:3,checked:'report',disabled:[]});
   const text=await page.locator('#tab-builds .build-auditors').innerText();
   assert.match(text,/Build audits[\s\S]*Off[\s\S]*Report only[\s\S]*Blocking/);
   for(const gone of ['Build Auditor','Broker Steward','Pre-build auditor','Post-build auditor','Second auditor','Report-only auditor','Docs auditor','None','lacks'])assert.ok(!text.includes(gone),gone);
   // Dark or light: the choices are plain lines, the layout fits the viewport, and the controls are
   // the elements at their own centres (a real tap reaches them at phone width).
   const style=await auditStyle(page);
   assert.deepEqual(style.frames.choices,[0,0,0,0],'no frame around the three choices');
   assert.deepEqual(style.frames.list,[0,0,0,0],'no frame around the list holding the row');
   assert.deepEqual(style.frames.lines,[[0,0,0,0],[0,0,0,0],[0,0,0,0]],'no line around or between the choices');
   assert.equal(style.scrollWidth<=style.innerWidth+1,true,'the page does not scroll sideways at '+style.innerWidth+'px: '+JSON.stringify(style.offenders));
   for(const row of [...style.rows,...style.choices,style.save])
    assert.equal(row.left>=-0.5&&row.right<=style.innerWidth+0.5,true,'the auditor controls stay inside the viewport');
   assert.equal(style.save.hit,true,'the save button is the element at its own centre');
   assert.equal(style.choices.length,3);
   assert.equal(style.choices.every(c=>c.hit&&c.height>=44),true,'each build-audit choice is reachable and at least 44 px high');
   assert.ok(style.fg,'the design tokens are loaded');
   // The chosen line is still clear: bold title.
   assert.equal(await page.evaluate(()=>getComputedStyle(document.querySelector('#tab-builds .build-auditors .ctl-choice:has(input:checked) .ctl-choice-title')).fontWeight),'700');
   // The Steward lane: waiting on the user first; its name opens every card, with the steward's chat, and shuts them again.
   await page.waitForSelector('#tab-builds .qstrip[data-lane=steward]');
   assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('#tab-builds .qstrip[data-lane=steward] .qchip')].map(c=>c.dataset.job+' '+c.dataset.tone)),['steward:2 danger','steward:1 warning']);
   await page.locator('#tab-builds .qlane[data-all=steward]').click();
   const stuck=await page.evaluate(()=>[...document.querySelectorAll('#tab-builds .bq-steward')].map(c=>{const r=c.getBoundingClientRect();
    return {text:c.innerText,href:c.querySelector('.bq-link')?.getAttribute('href')||'',left:r.left,right:r.right,inner:c.scrollWidth<=c.clientWidth+1};}));
   assert.equal(stuck.length,2);
   assert.match(stuck[0].text,/Waiting on you[\s\S]*Awaiting approval[\s\S]*Nothing yet/);
   assert.match(stuck[1].text,/Blocked for[\s\S]*Stage stalled[\s\S]*by Build chat[\s\S]*Nudged the owner[\s\S]*Compile stage silent/);
   assert.deepEqual(stuck.map(card=>card.href),['','/app?session=st-1']);
   for(const card of stuck)assert.equal(card.left>=-0.5&&card.right<=style.innerWidth+0.5&&card.inner,true,'a Steward card stays inside the viewport');
   await page.locator('#tab-builds .qlane[data-all=steward]').click();
   assert.equal(await page.locator('#tab-builds .bq-steward').count(),0);
   assert.equal(await page.locator('#tab-builds .bq-steward-all').count(),0);
   // The closed ones and the repeats fold at the bottom.
   const past=page.locator('#tab-builds .build-retained',{hasText:'Steward, Last 24 Hours'});
   await past.locator('summary').click();
   assert.match(await past.innerText(),/stale claim[\s\S]*abcdef01[\s\S]*Queued but idle ×3/);
   await past.locator('summary').click();
   // A finished release is a chip of the Recent lane; tapping it opens the full card.
   await page.locator('#tab-builds .qstrip[data-lane=recent] .qchip').first().click();
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-card.task-panel'));
   // A stage with no auditor leaves no mark on the task card, even from an older job that carries one.
   assert.equal(await page.locator('#tab-builds .tp-audit-skipped').count(),0);
   // The card names its owning session from the job's session fields and links to it.
   const sessionLink=await page.evaluate(()=>{const a=document.querySelector('#tab-builds .build-card.task-panel .tp-session-link');
    return a?{text:a.textContent,href:a.getAttribute('href')}:null;});
   assert.deepEqual(sessionLink,{text:'Owner chat',href:'/app?session_id=sess-owner-1'});
   // Pressing the name shows the session's details, inside the window, and Escape closes them.
   await page.locator('#tab-builds .build-card.task-panel .tp-session-link').first().click();
   await page.waitForFunction(()=>document.querySelector('.popover .session-panel'));
   const panel=await page.evaluate(()=>{const p=document.querySelector('.popover'),r=p.getBoundingClientRect(),a=p.querySelector('a.session-panel-id'),named=p.querySelector('a.session-panel-name'),copy=p.querySelector('.session-panel-copy');
    return {text:p.innerText,href:a.getAttribute('href'),inside:r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight,same:named.href===a.href,copy:copy.getAttribute('aria-label'),tall:copy.offsetHeight};});
   assert.match(panel.text,/Owner chat[\s\S]*Runs in[\s\S]*This app[\s\S]*Session ID[\s\S]*sess-owner-1/);
   assert.equal(panel.href,'/app?session_id=sess-owner-1');assert.ok(panel.inside&&panel.same&&panel.copy==='Copy the session ID'&&panel.tall>=(mobile?44:24),JSON.stringify(panel));
   if(process.env.SHOTS){await page.waitForTimeout(400);await page.screenshot({path:process.env.SHOTS+'/session-'+(mobile?'phone':'desktop')+(light?'-light':'-dark')+'.png'});}
   await page.keyboard.press('Escape');
   await page.waitForFunction(()=>!document.querySelector('.popover'));
   // Time limits stand in the lower list beside the auditors, and one save changes both.
   assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('.bq-more>details')].slice(-2).map(d=>d.querySelector('h3').textContent)),['Auditors','Time Limits']);
   const limitsRow=page.locator('#tab-builds .build-limits');
   await limitsRow.locator('summary').click();
   assert.equal(await page.evaluate(()=>document.querySelectorAll('#tab-builds .build-limits .cfr-row').length),5);
   assert.equal(await limitsRow.locator('input').nth(2).inputValue(),'10','the minutes the broker uses while none are saved');
   assert.equal(await limitsRow.locator('.btn-primary').isDisabled(),true);
   const field=limitsRow.locator('input').nth(1),extra=limitsRow.locator('input').nth(2),tries=limitsRow.locator('input').nth(3),pause=limitsRow.locator('input').nth(4);
   assert.deepEqual([await tries.inputValue(),await pause.inputValue()],['3','3']);
   await field.fill('25');await field.press('Tab');await extra.fill('0');await extra.press('Tab');await tries.fill('5');await tries.press('Tab');await pause.fill('4');await pause.press('Tab');
   await limitsRow.locator('.btn-primary').click();
   await page.waitForFunction(()=>/audit 25 min/.test(document.querySelector('#tab-builds .build-limits summary').textContent));
   assert.deepEqual(JSON.parse(limits.text),{_instructions:'Limits.',check_compile_minutes:20,audit_minutes:25,audit_extra_minutes:0,audit_tries:5,audit_pause_failures:4});
   if(process.env.SHOTS){await page.evaluate(()=>document.querySelector('#tab-builds .build-auditors').scrollIntoView());await page.screenshot({path:process.env.SHOTS+'/limits-'+(mobile?'phone':'desktop')+(light?'-light':'-dark')+'.png'});}
   await limitsRow.locator('summary').click();
   limits={text:JSON.stringify({_instructions:'Limits.',check_compile_minutes:20,audit_minutes:15}),digest:'l-1'};
   // Save is disabled until a choice changes.
   assert.equal(await page.locator('#tab-builds .build-auditors .cfr-form-bar .btn-primary').isDisabled(),true);
   // Choosing a mode shows "Unsaved changes" in the heading, which keeps saying the saved mode.
   await pick(page,'off');
   assert.equal((await heading()).unsaved,true);
   assert.match((await heading()).text,/^Auditors\s*Report only/);
   await pick(page,'report');
   assert.equal((await heading()).unsaved,false);
   // Blocking, saved: the whole setting with the digest it was read at and the CSRF token; retired roles empty.
   await pick(page,'blocking');
   const savePoint=await page.evaluate(()=>{const b=document.querySelector('#tab-builds .build-auditors .cfr-form-bar .btn-primary');
    b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};});
   if(mobile)await page.evaluate(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-bar .btn-primary').click());
   else await page.mouse.click(savePoint.x,savePoint.y);
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-state')?.textContent==='Saved');
   assert.deepEqual(puts,[{body:{expected_digest:'digest-1',config:{_instructions:'Auditor roles for the build audit pipeline.',prebuild:'aud-a',steward:'',report:'',auditor:'aud-a'}},csrf:'fixture-csrf'}]);
   head=await heading();
   assert.match(head.text,/^Auditors\s*Blocking/);
   assert.equal(head.unsaved,false);
   assert.equal(await page.locator('#tab-builds .build-auditors .cfr-form-bar .btn-primary').isDisabled(),true);
   // Off, saved with the next digest: nothing runs, the agent is kept.
   await pick(page,'off');
   await page.locator('#tab-builds .build-auditors .cfr-form-bar .btn-primary').click();
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-state')?.textContent==='Saved');
   assert.equal(puts.length,2);
   assert.deepEqual(puts[1].body,{expected_digest:'digest-2',config:{_instructions:'Auditor roles for the build audit pipeline.',prebuild:'',steward:'',report:'',auditor:'aud-a'}});
   head=await heading();
   assert.match(head.text,/^Auditors\s*Off/);
   assert.equal(head.unsaved,false);
   // After a reload the audits stay Off.
   await page.reload();
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditors .cfr-row').length===1);
   assert.equal((await modes(page)).checked,'off');
   // A mode save writes the agent ids already saved back unchanged, whichever they are (and the steward's).
   config={prebuild:'',report:'agent-elsewhere',auditor:'agent-elsewhere',steward:'steward-elsewhere'};
   puts.length=0;
   await page.reload();
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditors .cfr-row').length===1);
   assert.equal((await modes(page)).checked,'report');
   await page.locator('#tab-builds .build-auditors-summary').click();
   await pick(page,'blocking');
   await page.evaluate(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-bar .btn-primary').click());
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-state')?.textContent==='Saved');
   assert.deepEqual(puts.map(put=>put.body.config),[{prebuild:'agent-elsewhere',steward:'steward-elsewhere',report:'',auditor:'agent-elsewhere'}]);
   // No auditor saved: the built-in Build Auditor is named. Nothing is saved until Save is pressed.
   config={};
   puts.length=0;
   await page.reload();
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditors .cfr-row').length===1);
   assert.equal((await modes(page)).checked,'off');
   assert.equal(puts.length,0,'reading the setting saves nothing');
   await page.locator('#tab-builds .build-auditors-summary').click();
   await pick(page,'report');
   await page.evaluate(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-bar .btn-primary').click());
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-state')?.textContent==='Saved');
   assert.deepEqual(puts.map(put=>put.body.config),[{prebuild:'',steward:'',report:'build_auditor',auditor:'build_auditor'}]);
   assert.equal(errors.length,0);
   await context.close();
  }
 }
 // Clearing Steward problems, on a phone and a desktop.
 for(const viewport of [{width:390,height:844},{width:1280,height:900}]){
  const phone=viewport.width<768,context=await browser.newContext({viewport,isMobile:phone,hasTouch:phone});
  const page=await context.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
  await page.waitForSelector('#tab-builds .qstrip[data-lane=steward]');
  // One chip's card has its own Clear and no Clear all; the opened lane starts with the small Clear all card.
  await page.locator('#tab-builds .qstrip[data-lane=steward] .qchip').first().click();
  assert.equal(await page.locator('#tab-builds .bq-steward-all').count(),0);
  refuseClear=true;
  await page.locator('#tab-builds .bq-steward [data-queue=clear]').click();
  await page.locator('#tab-builds .bq-steward .tp-queue-note',{hasText:'The broker is busy'}).waitFor();
  refuseClear=false;
  await page.locator('#tab-builds .bq-steward [data-queue=clear]').click();
  await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .qstrip[data-lane=steward] .qchip').length===1&&!document.querySelector('#tab-builds .bq-steward'));
  assert.deepEqual(cleared,[2]);
  cleared.length=0;
  await page.reload();
  await page.waitForSelector('#tab-builds .qlane[data-all=steward]');
  await page.locator('#tab-builds .qlane[data-all=steward]').click();
  const first=await page.evaluate(()=>{const cards=[...document.querySelectorAll('#tab-builds .bq-steward-all,#tab-builds .bq-steward')],all=cards[0].getBoundingClientRect(),next=cards[1].getBoundingClientRect();
   return {count:cards.length,first:cards[0].classList.contains('bq-steward-all'),text:cards[0].innerText,small:all.height<next.height,above:all.bottom<=next.top+0.5,fits:all.left>=-0.5&&all.right<=innerWidth+0.5};});
  assert.deepEqual({...first,text:null},{count:3,first:true,text:null,small:true,above:true,fits:true});
  assert.match(first.text,/2 problems[\s\S]*Clear all/);
  await page.locator('#tab-builds .bq-steward-all button').click();
  await page.waitForFunction(()=>!document.querySelector('#tab-builds .qstrip[data-lane=steward]')&&!document.querySelector('#tab-builds .bq-steward-all,#tab-builds .bq-steward'));
  assert.deepEqual(cleared.slice().sort(),[1,2]);
  cleared.length=0;
  assert.equal(errors.length,0);
  await context.close();
 }
 // Direct job links: a job in the list opens its full card; an older one is read from its receipt and shown first.
 {
  const context=await browser.newContext({viewport:{width:390,height:844},isMobile:true,hasTouch:true});
  const page=await context.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const base='http://127.0.0.1:'+server.address().port+'/fixture';
  await page.goto(base+'?job_id=job-skip-1');
  await page.waitForFunction(()=>document.querySelector('#tab-builds .build-card.task-panel.linked'));
  assert.match(await page.locator('#tab-builds .build-card.task-panel.linked .tp-name').textContent(),/Skipped audit fixture/);
  await page.goto(base+'?job_id=job-old-9');
  await page.waitForFunction(()=>document.querySelector('#tab-builds .bq-linked .build-card.task-panel.linked'));
  assert.match(await page.locator('#tab-builds .bq-linked .tp-name').textContent(),/Old linked release/);
  // The linked card comes before the Now part, and the kept list in this tab holds no log text.
  assert.equal(await page.evaluate(()=>{const linked=document.querySelector('#tab-builds .bq-linked');
   const head=document.querySelector('#tab-builds .bq-head');return Boolean(linked.compareDocumentPosition(head)&Node.DOCUMENT_POSITION_FOLLOWING);}),true);
  assert.equal(await page.evaluate(()=>/"log"/.test(sessionStorage.getItem('v3-builds-last-answer')||'')),false);
  assert.equal(errors.length,0);
  await context.close();
 }
 console.log('builds page: collapsed Auditors heading with the saved mode only, one row of three plain radio choices, mode save keeping the agent ids, steward clearing, direct job links');
}finally{
 await browser?.close();server.close();
}
