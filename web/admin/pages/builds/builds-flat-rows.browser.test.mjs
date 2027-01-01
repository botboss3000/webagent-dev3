import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The rows under the lanes (Unfinished source tasks, Board notes, Retained tasks, Archived tasks, Steward, Auditors, Time
// limits) show their content directly in the open row: no bordered or tinted box inside it, a thin line between one item and
// the next. Real controls (buttons, fields, choices) keep their own look.
const now=Math.floor(Date.now()/1000);
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply({jobs:[],resources:{},
  leftovers:[{id:'l1',notification:'Retained work of task one',origin:'build',task_id:'one',retained_bytes:2097152,session_id:'s1',job_id:'j1'},
   {id:'l2',notification:'Retained work of task two',origin:'build',task_id:'two',retained_bytes:1048576}],
  board:{notes:[{id:'n1',text:'First note',from_task:'a',to_task:'b',author:'t480',session:'Chat',at:now,verified:true},{id:'n2',text:'Second note',from_task:'b',to_task:'b',author:'broker',at:now}]},
  archived_tasks:[{id:'arch-one-aaaaaaaaaaaa',task:'arch-one',summary:'Archived summary one',archived_at:now-100,files:2,restore:'buildctl restore-task arch-one-aaaaaaaaaaaa'},
   {id:'arch-two-bbbbbbbbbbbb',task:'arch-two',summary:'Archived summary two',archived_at:now-200,restored_as:'arch-two-r1',restored_open:true,files:1,restore:'buildctl restore-task arch-two-bbbbbbbbbbbb'}],
  synchronization:null,
  steward:{summary:{open:0,longest_wait_seconds:0,runs_active:0,waiting_on_user:0},open:[],
   recent_closed:[{id:'i-1',rule:'queued_idle',title:'Idle queue',task:'task-c',waited_seconds:600,cause:'stale claim',fix_task:'fix-claims',fix_commit:'abcdef0123456789'},
    {id:'i-2',rule:'stage_stalled',title:'Stalled',task:'task-d',waited_seconds:900,cause:'slow disk'}],repeats:{queued_idle:3,stage_stalled:1}},
  scheduler:{tasks:[{label:'sched-one',id:'1'.padStart(64,'0'),state:'owned',scopes:['path:docs/a.md'],requested:[],revision:1,epoch:1,created:now-400,summary:'Scheduler one',session:'Chat one'},
   {label:'sched-two',id:'2'.padStart(64,'0'),state:'owned',scopes:['module:backend:x'],requested:[],revision:1,epoch:1,created:now-500,summary:'Scheduler two',session:'Chat two'}],total:2,offset:0,next_offset:null}});return;}
 if(url.pathname==='/api/v3/admin/builds/scheduler'&&req.method==='POST'){reply({tasks:[],phases:{}});return;}
 if(url.pathname==='/api/v3/admin/configuration/build_audit'){reply({id:'build_audit',config:{report:'a',auditor:'a'},digest:'d'});return;}
 if(url.pathname==='/api/v3/admin/config-files/config/system/build-limits.json'){reply({text:JSON.stringify({check_compile_minutes:20,audit_minutes:15}),digest:'l'});return;}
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

// For each open row: the elements in it, other than its header and real controls, that have a frame on every side or a tint.
const boxes=page=>page.evaluate(()=>{
 const out={},sides=['Top','Right','Bottom','Left'];
 for(const row of document.querySelectorAll('#tab-builds .bq-more>details')){
  const title=row.querySelector('summary h3')?.textContent||'';
  const found=[];
  for(const el of row.querySelectorAll('*')){
   if(el.closest('summary')||el.matches('button,input,select,textarea,label,.btn,.ctl-select,.ctl-choices,.ctl-choice,code')||el.closest('button,.ctl-choices,.cfr-form-bar'))continue;
   const style=getComputedStyle(el);
   const framed=sides.every(side=>parseFloat(style['border'+side+'Width'])>0&&style['border'+side+'Style']!=='none');
   const tinted=style.backgroundColor!=='rgba(0, 0, 0, 0)'&&style.backgroundColor!=='transparent';
   // The count pills of a header are the header's; the list frame of a settings row is checked by its own test.
   if(framed||tinted)found.push(el.tagName.toLowerCase()+'.'+String(el.className).split(' ').join('.')+(framed?' framed':'')+(tinted?' tinted':''));
  }
  out[title]=found;
 }
 return out;
});
// Separators: the second and later items of a list have a line above them and none around them.
const separators=page=>page.evaluate(()=>{
 const items=[...document.querySelectorAll('#tab-builds .bq-more .build-retained-list>article')];
 const top=el=>parseFloat(getComputedStyle(el).borderTopWidth)||0;
 const sides=el=>['Right','Bottom','Left'].map(side=>parseFloat(getComputedStyle(el)['border'+side+'Width'])||0);
 const later=items.filter(el=>el.previousElementSibling?.matches('article'));
 return {count:items.length,later:later.length,laterLines:later.every(el=>top(el)>0),firstLines:items.filter(el=>!el.previousElementSibling?.matches('article')).map(top),noSides:items.every(el=>sides(el).every(width=>width===0))};
});
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  for(const light of[false,true]){
   const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:900},isMobile:mobile,hasTouch:mobile,colorScheme:light?'light':'dark'});
   const page=await context.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
   await page.goto(base+'/fixture');
   await page.waitForFunction(()=>document.querySelectorAll('#tab-builds .build-auditors .cfr-row').length===1&&document.querySelectorAll('#tab-builds .build-limits .cfr-row').length===3);
   if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
   await page.evaluate(()=>document.querySelectorAll('#tab-builds .bq-more>details').forEach(d=>{d.open=true;}));
   await new Promise(resolve=>setTimeout(resolve,300));
   const shown=await boxes(page);
   const titles=Object.keys(shown);
   for(const need of ['Unfinished source tasks','Board notes','Retained tasks needing investigation','Archived tasks','Steward, last 24 hours','Auditors','Time limits'])
    assert.ok(titles.includes(need),'the row '+need+' is on the page: '+titles);
   for(const [title,found] of Object.entries(shown))assert.deepEqual(found,[],'no box inside the open row '+title);
   const lines=await separators(page);
   assert.ok(lines.count>=6,'items to check: '+lines.count);
   assert.equal(lines.noSides,true,'no frame round an item');
   assert.ok(lines.later>=4,'later items to check: '+lines.later);
   assert.equal(lines.laterLines,true,'a thin line above each later item');
   assert.deepEqual(lines.firstLines.filter(width=>width>0),[],'no line above the first item of a list');
   if(process.env.SHOTS){await page.evaluate(()=>document.querySelector('#tab-builds .bq-more').scrollIntoView());await page.screenshot({path:process.env.SHOTS+'/flat-rows-'+(mobile?'phone':'desktop')+(light?'-light':'-dark')+'.png'});}
   assert.equal(errors.length,0);
   await context.close();
  }
 }
 console.log('builds flat rows: no boxed content inside any open lower row, hairlines between items, desktop and phone, dark and light');
}finally{
 await browser?.close();server.close();
}
