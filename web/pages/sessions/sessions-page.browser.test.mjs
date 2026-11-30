const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{try{const file=path.resolve(root,'.'+new URL(req.url,'http://localhost').pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
let browser;try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 const page=await browser.newPage({viewport:{width:1200,height:850}});const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
 await page.goto('http://127.0.0.1:'+server.address().port+'/web/pages/sessions/sessions.html');
 const result=await page.evaluate(async()=>{
  const html=await(await fetch('/web/pages/sessions/sessions.html')).text();document.body.innerHTML='<div id="tab-agents" class="active"><div id="sessions-region"><section id="sessions-section"></section></div></div>';
  const style=document.createElement('link');style.rel='stylesheet';style.href='/web/pages/sessions/sessions.css';document.head.append(style);
  const host=document.getElementById('sessions-section');host.innerHTML=html;
  const rows=[{id:'a',agent_id:'one',title:'Alpha',status:'active',metadata_revision:0,created_at:1,last_active_at:10,is_unread:true,unread_count:1,read_through_seq:0,last_public_seq:3,message_count:3,usage:{input_tokens:0,output_tokens:0,reported_calls:1,unreported_calls:0,known_cost_usd:0,unknown_cost_calls:0}},{id:'b',agent_id:'two',title:'Beta',status:'active',metadata_revision:0,created_at:1,last_active_at:9,is_unread:false,message_count:0},{id:'c',agent_id:'one',title:'Archived',status:'archived',metadata_revision:0,created_at:1,last_active_at:8,is_unread:false,message_count:0}];
  const writes=[],opens=[],calls=[];let failB=true;
  const request=async(url,method='GET',body)=>{
   calls.push(url);const parsed=new URL(url,location.origin);
   if(url.startsWith('/sessions/stats'))return {sessions:rows.filter(r=>r.status===parsed.searchParams.get('status')),next_offset:null};
   if(url.startsWith('/sessions/search'))return {results:[{session_id:'b',kind:'message',snippet:'needle <script> bad'}],continuation:null};
   const id=decodeURIComponent(parsed.pathname.split('/')[2]),row=rows.find(r=>r.id===id);if(method!=='GET'){writes.push({id,method,path:parsed.pathname,body:structuredClone(body)});if(id==='b'&&parsed.pathname.endsWith('/archive')&&failB){const e=Error('fixture network failure');throw e;}if(method==='DELETE'){rows.splice(rows.indexOf(row),1);return {};}if(parsed.pathname.endsWith('/archive'))row.status='archived';if(parsed.pathname.endsWith('/unarchive'))row.status='active';if(method==='PATCH')Object.assign(row,body);if(method==='PUT')row.is_unread=false;row.metadata_revision++;return {session:structuredClone(row)};}
   throw Error('Unexpected '+url);
  };
  const {mountSessions}=await import('/web/pages/sessions/js/sessions-page.js');
  window.fixture={host,rows,writes,opens,calls,setFailB:v=>{failB=v;},controller:mountSessions(host,{request,userId:'fixture',roster:[{id:'one',name:'Agent One',avatar_color:'#B91C1C'},{id:'two',name:'Agent Two',avatar_color:'#15803D'}],getSessionId:()=>null,open:id=>opens.push(id),changed:()=>{}})};
  await new Promise(r=>setTimeout(r,300));
  return {titles:[...host.querySelectorAll('.session-row-title-label')].map(n=>n.textContent),display:getComputedStyle(host).display};
 });
 assert.deepEqual(result.titles,['Alpha','Beta']);assert.equal(result.display,'flex');
 // The session's title and agent cells draw the same stored placeholder.
 const titleAvatar=page.locator('tr[data-session-id="a"] .session-row-agent-icon .agent-placeholder-avatar');
 assert.equal(await titleAvatar.innerText(),'A');
 assert.equal(await titleAvatar.evaluate(el=>getComputedStyle(el).backgroundColor),'rgb(185, 28, 28)');
 assert.equal(await page.locator('tr[data-session-id="b"] .session-row-agent-icon .agent-placeholder-avatar').innerText(),'A');
 assert.equal(await page.locator('td.col-tokens_in').first().innerText(),'0');assert.equal(await page.locator('td.col-cost').first().innerText(),'$0.000000');
 if(await page.locator('[data-sessions-footer-gutter]').getAttribute('aria-pressed')!=='true')await page.locator('[data-sessions-footer-gutter]').click();
 // Keyboard select must not open a chat or write a read cursor.
 await page.locator('.sessions-check-cell').first().focus();await page.keyboard.press('Space');
 assert.equal(await page.evaluate(()=>fixture.opens.length),0);assert.equal(await page.evaluate(()=>fixture.writes.length),0);
 await page.locator('[data-sessions-footer-checkall]').click();
 await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(500);
 assert.equal(await page.evaluate(()=>fixture.writes.length),0);
 await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(300);
 assert.equal(await page.locator('.sessions-check-cell.checked').count(),1);
 const receipt=await page.evaluate(()=>fixture.writes.find(w=>w.id==='b').body.client_request_id);
 await page.evaluate(()=>fixture.setFailB(false));await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(500);await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(300);
 const retries=await page.evaluate(()=>fixture.writes.filter(w=>w.id==='b'&&w.path.endsWith('/archive')));assert.equal(retries.length,2);assert.equal(retries[1].body.client_request_id,receipt);
 // Unarchive the retained context, then permanently delete from the archived view.
 await page.locator('#sessions-undo-btn').click();await page.waitForTimeout(500);await page.locator('#sessions-undo-btn').click();await page.waitForTimeout(300);
 assert.deepEqual(await page.evaluate(()=>fixture.writes.filter(w=>w.path.endsWith('/unarchive')).map(w=>w.id)),['b'],'unarchive acts on the retained just-archived context');
 await page.locator('[data-sessions-footer-view="archived"]').click();await page.waitForTimeout(300);
 const archivedRow=page.locator('tr[data-session-id="c"]'),archivedBox=await archivedRow.boundingBox(),opensBefore=await page.evaluate(()=>fixture.opens.length);
 await archivedRow.click({button:'right',position:{x:90,y:12}});
 const rightMenu=page.locator('.popover');await rightMenu.waitFor();await page.waitForTimeout(450);
 const rightBox=await rightMenu.boundingBox(),rightPoint={x:archivedBox.x+90,y:archivedBox.y+12};
 assert.ok(Math.abs(rightBox.x-rightPoint.x)<=2&&Math.abs(rightBox.y-rightPoint.y)<=2,JSON.stringify({rightBox,rightPoint}));
 assert.equal(await page.evaluate(()=>fixture.opens.length),opensBefore,'a right-click must not open the session');
 await page.keyboard.press('Escape');await page.waitForTimeout(450);assert.equal(await page.locator('.popover').count(),0);
 await page.locator('tr[data-session-id="c"] [data-session-row-more]').click();const remove=page.locator('.popover [data-action="delete"]');assert.equal(await remove.isDisabled(),false);
 await remove.click();await page.waitForTimeout(500);assert.equal(await page.evaluate(()=>fixture.writes.some(w=>w.method==='DELETE')),false,'the first press only arms the permanent delete');
 await remove.click();await page.waitForTimeout(300);
 assert.deepEqual(await page.evaluate(()=>fixture.writes.filter(w=>w.method==='DELETE').map(w=>[w.path,w.body.expected_revision])),[['/sessions/c',0]]);
 await page.locator('#sessions-heading').click();await page.waitForTimeout(450);
 assert.equal(await page.locator('.popover').count(),0);
 await page.locator('[data-sessions-footer-view="both"]').click();await page.waitForTimeout(300);
 await page.locator('#sessions-search-input').fill('needle');await page.waitForTimeout(500);
 assert.equal(await page.locator('.session-row-title-label').first().innerText(),'Beta');
 assert.equal(await page.evaluate(()=>fixture.calls.some(p=>p.includes('/api/v1'))),false);
 await page.setViewportSize({width:390,height:780});await page.waitForTimeout(100);
 // Narrow: the title fills the view and the data columns sit to its right, reached by scrolling sideways.
 const narrow=await page.locator('#sessions-table-wrap').evaluate(n=>({narrow:n.classList.contains('narrow'),scroll:n.scrollWidth,client:n.clientWidth,title:n.querySelector('th.col-title').offsetWidth,cost:getComputedStyle(n.querySelector('td.col-cost')).display}));
 assert.ok(narrow.narrow&&narrow.scroll>narrow.client+2&&narrow.title<=narrow.client+2&&narrow.cost==='table-cell',JSON.stringify(narrow));
 await page.evaluate(()=>document.body.classList.add('light-mode'));
 await page.locator('#sessions-search-input').fill('');await page.waitForTimeout(250);
 await page.evaluate(()=>fixture.controller.destroy());const before=await page.evaluate(()=>fixture.calls.length);await page.evaluate(()=>window.dispatchEvent(new Event('v3:sessions-changed')));await page.waitForTimeout(100);assert.equal(await page.evaluate(()=>fixture.calls.length),before);

 await page.evaluate(async()=>{
  const host=document.getElementById('sessions-section');host.innerHTML=await(await fetch('/web/pages/sessions/sessions.html')).text();
  const {mountSessions}=await import('/web/pages/sessions/js/sessions-page.js');
  const main={id:'main-protected',title:'Renamed coordinator',agent_id:'one',status:'active',metadata_revision:3,main_chat:true,can_delete:false,message_count:0};
  window.protectedPage=mountSessions(host,{request:async()=>({sessions:[{...main,id:'pin',main_chat:false,can_delete:true,pinned:true,title:'A pinned',last_active_at:900},{...main,id:'recent',main_chat:false,can_delete:true,title:'Main Chat',last_active_at:999},main,{...main,id:'main-other',agent_id:'two',title:'Z another agent',last_active_at:100}],next_offset:null}),userId:'protected-fixture',roster:[{id:'one',name:'One'}],getSessionId:()=>null,open:()=>{},changed:()=>{}});
  const {createSessionAdapter}=await import('/web/pages/sessions/js/adapter.js');let writes=0;const adapter=createSessionAdapter({request:async()=>{writes++;},roster:[],userId:'protected',changed:()=>{}});adapter.project(main);let blocked=false;try{await adapter.mutate(main.id,'archive');}catch(error){blocked=error.message.includes('cannot be archived');}window.protectedResult={blocked,writes};
 });
 await page.locator('tr[data-session-id="main-protected"]').waitFor();
 assert.deepEqual(await page.locator('#sessions-table-body tr[data-session-id]').evaluateAll(rows=>rows.map(r=>r.dataset.sessionId)),['main-other','main-protected','pin','recent']);
 await page.locator('th[data-sort-key="title"]').click();
 assert.deepEqual(await page.locator('#sessions-table-body tr[data-session-id]').evaluateAll(rows=>rows.map(r=>r.dataset.sessionId)),['main-other','main-protected','pin','recent']);
 assert.equal(await page.locator('tr[data-session-id="main-protected"] .session-row-agent-main').count(),1);
 assert.equal(await page.locator('tr[data-session-id="pin"] .sess-title-agent-warning').count(),1);
 const mask=await page.locator('tr[data-session-id="main-protected"] .session-row-agent-main').evaluate(n=>getComputedStyle(n,'::after').maskImage);assert.match(mask,/data:image\/svg\+xml/);
assert.equal(await page.locator('tr[data-session-id="main-protected"] .sessions-check-cell').count(),0);
 await page.locator('tr[data-session-id="main-protected"] [data-session-row-more]').click();assert.equal(await page.locator('.popover :is([data-action="archive"],[data-action="delete"])').count(),0);assert.equal(await page.locator('.popover [data-action="rename"]').count(),1);assert.deepEqual(await page.evaluate(()=>protectedResult),{blocked:true,writes:0});await page.evaluate(()=>protectedPage.destroy());
 assert.deepEqual(errors,[]);
 // Exercise the public page mount with a long catalog and its docked footer.
 await page.evaluate(async()=>{
  document.body.innerHTML='<main id="main-panel"><section id="tab-agents" class="active sessions-view"><div id="agents-grid"><div class="agents-top-row">Sessions</div><div id="sessions-region"><div class="agent-row"><div class="agent-card-tabs-only">Sessions</div><div class="agent-detail-panel"><div class="agent-detail-content"><section id="sessions-section"></section></div></div></div></div></div></section></main>';
  const style=document.createElement('style');style.textContent='html,body{height:100%;margin:0}#main-panel{height:100%;overflow:auto}#agents-grid{display:flex;flex-direction:column} .agents-top-row{height:148px} .agent-card-tabs-only{min-height:39px} .sessions-footer{display:flex;min-height:32px} .agent-detail-content{height:520px;flex-direction:column}';
  document.head.append(style);
  const appStyle=document.createElement('link');appStyle.rel='stylesheet';appStyle.href='/web/shared-assets/shell/app.css';document.head.append(appStyle);
  const {mountSessionsPage}=await import('/web/pages/sessions/mount.js');
  const rows=Array.from({length:200},(_,i)=>({id:'long-'+i,title:'Long catalog '+i,agent_id:'one',status:'active',metadata_revision:0,created_at:1,last_active_at:200-i,message_count:0}));
  window.longPage=await mountSessionsPage(document.getElementById('sessions-section'),{isCurrent:()=>true,request:async()=>({sessions:rows,next_offset:null}),userId:'long-fixture',roster:[{id:'one',name:'One'}],getSessionId:()=>null,open:()=>{},changed:()=>{}});
 });
 await page.locator('#sessions-table-body tr').nth(199).waitFor({state:'attached'});
 for(const viewport of [{width:1200,height:720},{width:390,height:780}]){
  await page.setViewportSize(viewport);
  const layout=await page.evaluate(()=>{const table=document.getElementById('sessions-table-wrap'),footer=document.getElementById('sessions-footer-dock'),panel=document.getElementById('main-panel');return {client:table.clientHeight,scroll:table.scrollHeight,tableBottom:table.getBoundingClientRect().bottom,footerTop:footer.getBoundingClientRect().top,footerBottom:footer.getBoundingClientRect().bottom,panelBottom:panel.getBoundingClientRect().bottom,touch:getComputedStyle(table).touchAction,footerParent:footer.parentElement.id};});
  assert.ok(layout.scroll>layout.client);assert.ok(layout.client>100);assert.equal(layout.footerParent,'tab-agents');assert.ok(layout.tableBottom<=layout.footerTop+1);assert.ok(Math.abs(layout.footerBottom-layout.panelBottom)<=2);assert.equal(layout.touch,'auto');
  await page.locator('#sessions-table-wrap').hover();await page.mouse.wheel(0,10000);await page.waitForTimeout(150);
  assert.ok(await page.locator('#sessions-table-wrap').evaluate(e=>e.scrollTop>0));
  assert.ok(await page.locator('#sessions-footer-dock').isVisible());
  // Footer controls still operate from outside the renderer's host.
  await page.locator('#sessions-footer-dock [data-sessions-footer-gutter]').click();
 }
 await page.evaluate(()=>longPage.destroy());assert.equal(await page.locator('#sessions-footer-dock').count(),0);
 assert.deepEqual(errors,[]);
 console.log('PASS reference renderer: zero statistics, selection, confirmation, partial batch, stable retry receipt, unarchive, two-step permanent deletion, server search, narrow layout, teardown, long catalog scrolling and docked footer');
}finally{await browser?.close();server.close();}
