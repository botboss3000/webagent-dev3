import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The Auditors section: a collapsed heading with the saved count and an unsaved note, four dropdowns
// over the signed-in user's agents, warnings for a missing audit ability or a shared model family,
// and one save through the admin config route.
const agents=[
 {id:'aud-a',name:'Preflight reviewer',description:'',status:'active',revision:1,avatar_color:'#888888',can_manage:true,is_owner:true},
 {id:'aud-b',name:'Release reviewer',description:'',status:'active',revision:1,avatar_color:'#888888',can_manage:true,is_owner:true},
 {id:'aud-c',name:'Second reviewer',description:'',status:'active',revision:1,avatar_color:'#888888',can_manage:true,is_owner:true},
 {id:'aud-d',name:'Docs helper',description:'',status:'active',revision:1,avatar_color:'#888888',can_manage:true,is_owner:true},
 {id:'aud-e',name:'Independent reviewer',description:'',status:'active',revision:1,avatar_color:'#888888',can_manage:true,is_owner:true}
];
const granted={
 'aud-a':['prebuild_audit'],
 'aud-b':['postbuild_audit'],
 'aud-c':[],
 'aud-d':[],
 'aud-e':['postbuild_audit']
};
const models={
 'aud-a':{provider:'openai_api',model:'gpt-6.3-astra'},
 'aud-b':{provider:'openai_api',model:'gpt-6.3-astra'},
 'aud-c':{provider:'openai_api',model:'gpt-6.3-mini'},
 'aud-d':{provider:'openai_api',model:'gpt-6.3-mini'},
 'aud-e':{provider:'anthropic_api',model:'claude-opus-5-5'}
};
let config={_instructions:'Auditor roles for the build audit pipeline.',prebuild:'aud-a',postbuild:'aud-b',second:'aud-c',docs:''};
let digest='digest-1';
// The Steward lane's data: one open incident, one waiting on the user, one closed, and repeats.
const cleared=[];let refuseClear=false;
const steward={summary:{open:2,longest_wait_seconds:3900,runs_active:1,waiting_on_user:1},
 open:[{id:1,rule:'stage_stalled',title:'Compile stage silent for 40 min with a long title that must wrap on a phone',task:'very-long-task-label-for-wrapping-checks',task_session:'Build chat',waited_seconds:3900,waiting_on_user:false,steward_action:'Nudged the owner',steward_session_id:'st-1'},
  {id:2,rule:'approval_waiting',title:'Approval card open',task:'task-b',task_session:'Other chat',waited_seconds:120,waiting_on_user:true,steward_action:null,steward_session_id:null}],
 recent_closed:[{id:'i-c',rule:'queued_idle',title:'Idle queue',task:'task-c',waited_seconds:600,cause:'stale claim',fix_task:'fix-claims',fix_commit:'abcdef0123456789'}],
 repeats:{queued_idle:3,stage_stalled:1}};
const puts=[];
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
 if(url.pathname==='/api/v3/models/agents'){reply({agents,caller_id:'admin',can_create_agent:true});return;}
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
 const abilityMatch=/^\/api\/v3\/agents\/([^/]+)\/abilities$/.exec(url.pathname);
 if(abilityMatch){
  const id=decodeURIComponent(abilityMatch[1]);const list=granted[id]||[];
  reply({agent_id:id,abilities:[
   {id:'prebuild_audit',available:list.includes('prebuild_audit')},
   {id:'postbuild_audit',available:list.includes('postbuild_audit')},
   {id:'base',available:true}
  ]});return;
 }
 // The agent roster: the auto chat mode's model wins over the Default, as the auditor's chat runs.
 const modelMatch=/^\/api\/v3\/models\/agents\/([^/]+)\/model-draft$/.exec(url.pathname);
 if(modelMatch){
  const id=decodeURIComponent(modelMatch[1]);const model=models[id]||{provider:'openai_api',model:'gpt-6.3-astra'};
  reply({agent_id:id,draft:{roster:{roles:{standard:{entry_id:'entry-default'}},mode_models:{auto:'entry-auto'}}},
   models:{'entry-default':{name:'other/never-used'},'entry-auto':{name:model.model}}});return;
 }
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<link rel="stylesheet" href="/web/components/option-list/option-list.css">'+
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

// Change one auditor dropdown the way the custom control does: set the value, fire change.
async function choose(page,index,value){
 await page.evaluate(({index,value})=>{
  const select=document.querySelectorAll('#tab-builds .build-auditors select')[index];
  select.value=value;select.dispatchEvent(new Event('change',{bubbles:true}));
 },{index,value});
}
const warnings=page=>page.evaluate(()=>[...document.querySelectorAll('#tab-builds .build-auditor-warning')]
 .map(warning=>warning.hidden?'':warning.textContent));
const auditStyle=page=>page.evaluate(()=>{
 const rows=[...document.querySelectorAll('#tab-builds .build-auditors .cfr-row')];
 const selects=[...document.querySelectorAll('#tab-builds .build-auditors select')];
 const save=document.querySelector('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary');
 // Each control is scrolled into view first, so what stands above it never pushes it off screen.
 const box=element=>{element.scrollIntoView({block:'center'});const r=element.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height,
  hit:(()=>{const x=r.left+r.width/2,y=r.top+r.height/2;const found=document.elementFromPoint(x,y);return found===element||element.contains(found);})()};};
 const warning=[...document.querySelectorAll('#tab-builds .build-auditor-warning')].find(w=>!w.hidden);
 const offenders=[...document.querySelectorAll('#tab-builds *')].filter(el=>{const r=el.getBoundingClientRect();return r.width>0&&(r.right>innerWidth+0.5||r.left<-0.5);})
  .slice(0,12).map(el=>{const r=el.getBoundingClientRect();return {tag:el.tagName,cls:String(el.className).slice(0,80),left:Math.round(r.left),right:Math.round(r.right),width:Math.round(r.width)};});
 return {innerWidth,scrollWidth:document.documentElement.scrollWidth,offenders,
  rows:rows.map(box),selects:selects.map(box),save:box(save),
  warning:warning?{...box(warning),color:getComputedStyle(warning).color}:null,
  fg:getComputedStyle(document.body).getPropertyValue('--fg-1').trim()};
});

let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  for(const light of[false,true]){
   config={_instructions:'Auditor roles for the build audit pipeline.',prebuild:'aud-a',postbuild:'aud-b',second:'aud-c',docs:''};
   digest='digest-1';puts.length=0;
   const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:900},isMobile:mobile,hasTouch:mobile,
    colorScheme:light?'light':'dark'});
   const page=await context.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
   await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditors .cfr-row').length===6);
   if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
   // The Auditors section starts collapsed; its heading counts the saved auditors.
   const heading=()=>page.evaluate(()=>{const d=document.querySelector('#tab-builds .build-auditors');
    return {open:d.open,text:d.querySelector('.build-auditors-summary').textContent,unsaved:!d.querySelector('.build-auditors-unsaved').hidden};});
   let head=await heading();
   assert.equal(head.open,false);
   assert.match(head.text,/Auditors.*3\/6 enabled/);
   assert.equal(head.unsaved,false);
   await page.locator('#tab-builds .build-auditors-summary').click();
   assert.equal((await heading()).open,true);
   // The dropdowns start at the saved roles; every one lists None and the user's agents.
   assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('#tab-builds .build-auditors select')].map(s=>s.value)),
    ['aud-a','aud-b','aud-c','','','']);
   // The docs auditor and the Broker Steward are the last roles on the page.
   assert.match(await page.locator('#tab-builds .build-auditors').innerText(),/Broker Steward/);
   assert.match(await page.locator('#tab-builds .build-auditors').innerText(),/Docs auditor/);
   assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('#tab-builds .build-auditors select')].map(s=>[...s.options].map(o=>o.textContent))),
    [['None','Preflight reviewer','Release reviewer','Second reviewer','Docs helper','Independent reviewer'],
     ['None','Preflight reviewer','Release reviewer','Second reviewer','Docs helper','Independent reviewer'],
     ['None','Preflight reviewer','Release reviewer','Second reviewer','Docs helper','Independent reviewer'],
     ['None','Preflight reviewer','Release reviewer','Second reviewer','Docs helper','Independent reviewer'],
     ['None','Preflight reviewer','Release reviewer','Second reviewer','Docs helper','Independent reviewer'],
     ['None','Preflight reviewer','Release reviewer','Second reviewer','Docs helper','Independent reviewer']]);
   // The second auditor shares the post-build auditor's model family and lacks post-build_audit.
   await page.waitForFunction(()=>[...document.querySelectorAll('#tab-builds .build-auditor-warning')].some(w=>!w.hidden&&w.textContent.includes('Same model family')));
   const initial=await warnings(page);
   assert.equal(initial[0],'');
   assert.equal(initial[1],'');
   assert.match(initial[2],/lacks the post-build audit ability \(postbuild_audit\)/i);
   assert.match(initial[2],/Same model family as the post-build auditor \(gpt\)/);
   // Dark or light: the warning is painted, the layout fits the viewport, and the controls are
   // the elements at their own centres (a real tap reaches them at phone width).
   const style=await auditStyle(page);
   assert.equal(style.scrollWidth<=style.innerWidth+1,true,'the page does not scroll sideways at '+style.innerWidth+'px: '+JSON.stringify(style.offenders));
   for(const row of [...style.rows,...style.selects,style.save])
    assert.equal(row.left>=-0.5&&row.right<=style.innerWidth+0.5,true,'the auditor controls stay inside the viewport');
   assert.equal(style.selects.every(s=>s.hit),true,'each auditor dropdown is the element at its own centre');
   assert.equal(style.save.hit,true,'the save button is the element at its own centre');
   assert.ok(style.warning&&style.warning.width>0&&style.warning.height>0,'the warning is visible');
   assert.ok(style.warning.color&&style.warning.color!=='rgba(0, 0, 0, 0)'&&style.warning.color!=='transparent','the warning has a painted colour');
   assert.equal(style.warning.left>=-0.5&&style.warning.right<=style.innerWidth+0.5,true,'the warning wraps inside the viewport');
   assert.ok(style.fg,'the design tokens are loaded');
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
   const past=page.locator('#tab-builds .build-retained',{hasText:'Steward, last 24 hours'});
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
   // Save is disabled until a choice changes.
   assert.equal(await page.locator('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary').isDisabled(),true);
   // Choosing an agent without the matching ability warns beside that choice.
   await choose(page,0,'aud-d');
   await page.waitForFunction(()=>{const w=document.querySelectorAll('#tab-builds .build-auditor-warning')[0];return !w.hidden&&w.textContent.includes('pre-build audit ability');});
   assert.match((await warnings(page))[0],/lacks the pre-build audit ability \(prebuild_audit\)/i);
   // A second auditor in another model family with the ability clears the second row's warnings.
   await choose(page,2,'aud-e');
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditor-warning')[2].hidden);
   // An unsaved choice shows the note; the count stays at the saved value.
   head=await heading();
   assert.equal(head.unsaved,true);
   assert.match(head.text,/3\/6 enabled/);
   assert.equal((await warnings(page))[2],'');
   await choose(page,0,'aud-a');
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditor-warning')[0].hidden);
   assert.equal(await page.locator('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary').isDisabled(),false);
   // Save writes the whole setting with the digest it was read at and the CSRF token.
   const savePoint=await page.evaluate(()=>{const b=document.querySelector('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary');
    b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};});
   if(mobile)await page.evaluate(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary').click());
   else await page.mouse.click(savePoint.x,savePoint.y);
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-state')?.textContent==='Saved');
   assert.deepEqual(puts,[{body:{expected_digest:'digest-1',config:{_instructions:'Auditor roles for the build audit pipeline.',prebuild:'aud-a',postbuild:'aud-b',second:'aud-e',docs:'',steward:'',report:''}},csrf:'fixture-csrf'}]);
   assert.equal((await heading()).unsaved,false);
   assert.equal(await page.locator('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary').isDisabled(),true);
   // The next save uses the digest the first save returned.
   await choose(page,0,'');
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditor-warning')[0].hidden);
   assert.equal(await page.locator('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary').isDisabled(),false);
   await page.locator('#tab-builds .build-auditors .cfr-form-bar .ac-btn-primary').click();
   await page.waitForFunction(()=>document.querySelector('#tab-builds .build-auditors .cfr-form-state')?.textContent==='Saved');
   assert.equal(puts.length,2);
   assert.deepEqual(puts[1].body,{expected_digest:'digest-2',config:{_instructions:'Auditor roles for the build audit pipeline.',prebuild:'',postbuild:'aud-b',second:'aud-e',docs:'',steward:'',report:''}});
   head=await heading();
   assert.match(head.text,/2\/6 enabled/);
   assert.equal(head.unsaved,false);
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
 console.log('builds auditors: collapsed heading with saved count and unsaved note, four role dropdowns, skipped-audit line, ability and model-family warnings, digest-fenced save, desktop and phone, dark and light; direct job links (listed and older) pass');
}finally{
 await browser?.close();server.close();
}
