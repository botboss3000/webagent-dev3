import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The Live preview lane: chips for the state, a clash and each task shown; the panel is hidden until its name or a chip is
// pressed; the switch, a task's check and a group's pick each send one change with the CSRF header; the panel then shows
// the answer. At phone and desktop width, with nothing wider than the page and no control covered.
let on,out,picked,posts,down=false,missed=0,own=false;
const task=(key,task_id,more={})=>({key,task_id,state:'editing',summary:'Edits '+task_id,session:'Chat '+task_id,session_link:'https://example.test/'+key,
 files:['web/a.js','web/b.js'],shown:on&&!out.has(key),left_out:out.has(key)?'left_out':null,misfits:[],...more});
const view=()=>{
 const tasks=[task('k1','header-a',{state:'queued',queue_place:1,alternative:{version:'A'}}),task('k2','header-b',{alternative:{version:'B'}}),task('k3','embedded-chat-2'),
  task('k4','messages-long-name-of-a-task-that-goes-on',{state:'failed'}),task('k5','account-ability',out.has('k5')?{left_out:'back_end'}:{})];
 const other=picked.v==='k1'?'k2':'k1';
 Object.assign(tasks.find(t=>t.key===other),{shown:false,left_out:'version'});
 const member=(key,shown,version)=>({key,task_id:tasks.find(t=>t.key===key).task_id,shown,version,state:'editing'});
 return {on,tasks,groups:on?[{id:'v',kind:'versions',name:'chat header',files:[],members:[member('k1',picked.v==='k1','A'),member('k2',picked.v==='k2','B')]},
  {id:'c',kind:'conflict',files:['web/chat/messages/messages.js'],members:[member('k3',picked.c==='k3'),member('k4',picked.c==='k4')]}]:[],built_at:on?1000+posts.length:null,now:1004+posts.length,behind_since:null,error:null};
};
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 const reply=body=>{res.end(JSON.stringify(body));};
 if(url.pathname==='/api/v3/auth/me'){reply({is_admin:true,csrf_token:'fixture-csrf'});return;}
 if(url.pathname==='/api/v3/admin/live-preview/bar'){reply({on,own});return;}
 if(url.pathname==='/api/v3/admin/live-preview'){
  if(req.method==='GET'&&(down||missed-->0)){res.statusCode=503;reply({error:'The build broker does not answer; try again in a moment'});return;}
  if(req.method==='GET'){reply(view());return;}
  const body=await new Promise(resolve=>{let raw='';req.on('data',c=>raw+=c);req.on('end',()=>resolve(JSON.parse(raw)));});
  posts.push({...body,csrf:req.headers['x-csrf-token']});
  if(body.action==='switch')on=body.on;
  if(body.action==='leave_out')body.out?out.add(body.task):out.delete(body.task);
  if(body.action==='leave_out'&&!body.out)missed=1; // the first read after it fails
  if(body.action==='pick')picked[body.group]=body.task;
  reply({});return;}
 if(url.pathname==='/api/v3/admin/builds'){reply({jobs:[],resources:{},leftovers:[],board:{notes:[]},synchronization:null,scheduler:{tasks:[{label:'embedded-chat-2',session:'Chat embedded-chat-2',state:'owned',summary:'Edits'}],total:1,offset:0,next_offset:null}});return;}
 if(url.pathname.startsWith('/api/')){reply({});return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+
   '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
   '<link rel="stylesheet" href="/web/components/config-controls/config-controls.css">'+
   '<link rel="stylesheet" href="/web/admin/pages/builds/builds.css">'+
   '<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0}body{background:var(--bg-0);color:var(--fg-1);font-family:sans-serif}</style>'+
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

async function until(check,what,ms=8000){
 for(let i=0;i<ms/50;i++){if(await check().catch(()=>false))return;await new Promise(resolve=>setTimeout(resolve,50));}
 assert.fail('timed out waiting for '+what);
}
const press=async(page,selector)=>{const p=await page.evaluate(sel=>{const b=document.querySelector(sel);b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();
 const x=r.x+r.width/2,y=r.y+r.height/2,hit=document.elementFromPoint(x,y);return {x,y,hit:hit===b||b.contains(hit)};},selector);assert.equal(p.hit,true,selector);await page.mouse.click(p.x,p.y);};
const chips=page=>page.evaluate(()=>[...document.querySelectorAll('.qstrip[data-lane=live-preview] .qchip')].map(c=>c.querySelector('.qchip-name').textContent));
const chip=key=>'.qchip[data-job="live-preview:'+key+'"]';
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  on=false;out=new Set(['k5']);picked={v:'k1',c:'k3'};posts=[];
  const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:800},isMobile:mobile,hasTouch:mobile}),page=await context.newPage(),errors=[];
  page.on('pageerror',error=>errors.push(String(error)));
  await page.goto(base+'/fixture');
  await until(async()=>(await chips(page)).join()==='Off','the Off chip');
  assert.equal(await page.locator('.lp-panel').count(),0,'the panel is hidden');
  await press(page,chip('state'));
  await until(()=>page.locator('.lp-switch').isVisible(),'the panel');
  assert.equal(await page.locator('.lp-row').count(),0,'nothing to choose while off');
  // Switching on loads the page again, now from the preview.
  await Promise.all([page.waitForEvent('load'),press(page,'.lp-switch')]);
  assert.deepEqual(posts,[{action:'switch',on:true,csrf:'fixture-csrf'}]);
  await until(async()=>(await chips(page)).join('|')==='On · 3 tasks|Conflict: messages-long-name-of-a-task-that-goes-on|header-a|embedded-chat-2|messages-long-name-of-a-task-that-goes-on','the chips while on');
  await press(page,chip('group:c'));
  await until(()=>page.locator('.lp-group').first().isVisible(),'the groups');
  if(process.env.SHOT_DIR)await page.screenshot({path:process.env.SHOT_DIR+'/live-preview-'+(mobile?'phone':'desktop')+'.png',fullPage:true});
  const state=await page.evaluate(()=>({wide:document.documentElement.scrollWidth<=innerWidth,low:[...document.querySelectorAll('.lp-row,.lp-switch,.lp-off')].map(e=>e.getBoundingClientRect().height).sort((a,b)=>a-b)[0],
   legends:[...document.querySelectorAll('.lp-group legend')].map(e=>e.textContent),checks:[...document.querySelectorAll('.lp-tasks input')].map(e=>e.checked),tags:[...document.querySelectorAll('.lp-tag')].map(e=>e.textContent)}));
  assert.equal(state.wide,true,'nothing is wider than the page');
  assert.ok(state.low>=(mobile?44:24),'the smallest control is '+state.low+' px high');
  assert.deepEqual(state.legends,['Versions of chat header: pick one','Conflict in web/chat/messages/messages.js']);
  assert.deepEqual(state.checks,[true,false,true,true,false]);
  assert.deepEqual(state.tags,['queued #1','editing','editing','failed, open for a fix','needs back-end not live: left out']);
  const names=await page.evaluate(()=>[...document.querySelectorAll('.lp-tasks .lp-row')].slice(1,3).map(row=>row.textContent.split('Chat ').length-1));
  assert.deepEqual(names,[1,1],'each session is named once, also where the page adds it');
  await press(page,'[data-choice="lp-ck4"]');
  await until(()=>page.evaluate(()=>document.querySelector('[data-choice="lp-ck4"]').checked&&!document.querySelector('[data-choice="lp-ck4"]').disabled),'the picked task');
  await press(page,'[data-choice="lp-taskk5"]');
  await until(()=>page.evaluate(()=>document.querySelector('[data-choice="lp-taskk5"]').checked&&!document.querySelector('[data-choice="lp-taskk5"]').disabled),'the included task');
  assert.equal(await page.locator('.lp-panel [role=alert]').count(),0,'a read that failed after the change left no message');
  await press(page,'[data-choice="lp-taskk2"]');
  await until(()=>page.evaluate(()=>document.querySelector('[data-choice="lp-vk2"]').checked&&!document.querySelector('[data-choice="lp-vk2"]').disabled),'the other version');
  assert.deepEqual(posts.slice(1).map(({csrf,...body})=>body),[{action:'pick',group:'c',task:'k4'},{action:'leave_out',task:'k5',out:false},{action:'pick',group:'v',task:'k2'}]);
  // The keyboard keeps its place through the redraws of a change.
  await page.evaluate(()=>document.querySelector('[data-choice="lp-taskk3"]').focus());
  await page.keyboard.press('Space');
  const kept=()=>page.evaluate(()=>{const e=document.activeElement;return e?.dataset.choice==='lp-taskk3'&&!e.disabled&&!e.checked;});
  await until(kept,'the focus back on the unchecked task');
  // A failed read says so, and the next good one takes it back. The reads are 10 s apart: one width shows it.
  if(!mobile){
   // A link keeps it too when a read draws the row again: the session's own and one the page made of the task ID.
   for(const[key,link]of[['k5','a[href="https://example.test/k5"]'],['k3','a.task-link']]){
    const at='.lp-tasks [data-at="task:'+key+'"] '+link;
    await page.evaluate(sel=>{window.before=document.querySelector(sel);window.before.focus();},at);
    down=!down;await until(()=>page.evaluate(()=>!window.before.isConnected),'the row drawn again',15000);
    assert.equal(await page.evaluate(sel=>document.activeElement===document.querySelector(sel),at),true,'the focus on the same link of '+key);
   }
   await page.evaluate(()=>document.querySelector('[data-choice="lp-taskk3"]').focus());
   down=true;await until(async()=>await page.locator('.lp-panel [role=alert]').count()===1,'the failed read',15000);
   down=false;own=true;
   await until(()=>page.getByText('shows one task on its own').isVisible(),'the task view named',15000);
   assert.equal(await page.locator('.lp-panel [role=alert]').count(),0,'the message is gone');
   assert.equal(await kept(),true,'the reads leave the focus alone');
   own=false;
  }
  await Promise.all([page.waitForEvent('load'),press(page,'.lp-off')]);
  assert.equal(on,false);
  await until(async()=>(await chips(page)).join()==='Off','off again');
  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('live-preview browser test passed');
}finally{
 await browser?.close();
 server.close();
}
