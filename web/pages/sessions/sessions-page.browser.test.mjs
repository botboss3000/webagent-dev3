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
 // Chats with others in them: the server's row of a joined chat has no counts and no usage.
 for(const [viewport,label] of [[{width:1200,height:800},'desktop'],[{width:360,height:740},'phone']]){
  await page.setViewportSize(viewport);
  await page.evaluate(async()=>{
   document.getElementById('together-look')?.remove();const look=document.createElement('style');look.id='together-look';look.textContent='@import "/web/shell/tokens.css";@import "/web/shell/shell.css";@import "/web/chat/controls/session-dropdown/row.css";body{background:var(--bg-0);color:var(--fg-1);font-family:sans-serif}';document.head.append(look);
   document.body.innerHTML='<div id="tab-agents" class="active"><div id="sessions-region"><section id="sessions-section" style="height:600px;display:flex;flex-direction:column"></section></div></div>';
   const host=document.getElementById('sessions-section');host.innerHTML=await(await fetch('/web/pages/sessions/sessions.html')).text();
   const own={agent_id:'one',status:'active',metadata_revision:0,created_at:1};
   const rows=[{...own,id:'theirs',title:'Chat with Ann <b>Lee</b>',last_active_at:9,shared:true,owner_id:'ann',owner_name:'Ann <b>Lee</b>',can_delete:false,usage:null},{...own,id:'mine',title:'My shared chat',last_active_at:8,shared_with:true,message_count:4},{...own,id:'alone',title:'Mine alone',last_active_at:7,message_count:2}];
   const {mountSessions}=await import('/web/pages/sessions/js/sessions-page.js');
   window.together={opens:[],controller:mountSessions(host,{request:async url=>({sessions:url.includes('status=active')?rows:[],next_offset:null}),userId:'together',roster:[{id:'one',name:'One'}],getSessionId:()=>null,open:id=>together.opens.push(id),changed:()=>{}})};
  });
  const row=id=>page.locator('tr[data-session-id="'+id+'"]');
  await row('theirs').waitFor();
  assert.equal(await row('theirs').locator('.srow-shared').innerText(),'Shared');
  assert.equal(await row('theirs').locator('.srow-shared').getAttribute('title'),'Shared by Ann <b>Lee</b>');
  assert.equal(await row('theirs').locator('b').count(),0);
  assert.equal(await row('theirs').locator('td.col-msgs').textContent(),'—');
  assert.equal(await row('mine').locator('.srow-shared').isVisible(),true);assert.equal(await row('alone').locator('.srow-shared').isVisible(),false);
  assert.equal(await row('theirs').locator('.sessions-check-cell').count(),0,'a joined chat is not picked for archiving');
  if(process.env.SHOTS)for(const theme of ['dark','light']){await page.evaluate(light=>document.body.classList.toggle('light-mode',light),theme==='light');await page.waitForTimeout(100);await page.screenshot({path:process.env.SHOTS+'/all-sessions-'+label+'-'+theme+'.png'});}
  await row('theirs').locator('[data-session-row-more]').click();await page.locator('.popover [data-action="leave"]').waitFor();
  assert.equal(await page.locator('.popover :is([data-action="archive"],[data-action="delete"],[data-action="rename"])').count(),0);
  if(process.env.SHOTS){await page.waitForTimeout(300);await page.screenshot({path:process.env.SHOTS+'/all-sessions-menu-'+label+'.png'});}
  await page.keyboard.press('Escape');await page.waitForTimeout(450);
  await row('mine').locator('[data-session-row-more]').click();await page.locator('.popover [data-action="rename"]').waitFor();
  assert.equal(await page.locator('.popover [data-action="leave"]').count(),0);
  await page.keyboard.press('Escape');await page.waitForTimeout(450);
  await page.evaluate(()=>{window.__webagentLeftChat=true;window.dispatchEvent(new Event('v3-chat-left'));});await page.getByText('You left the chat.').waitFor();
  await page.evaluate(()=>{together.controller.destroy();document.getElementById('together-look').remove();document.body.classList.remove('light-mode');});
 }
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
 // Only the rows near the scroll point are drawn; the table still reports all 200 (+ header).
 await page.locator('#sessions-table-body tr[data-session-id="long-0"]').waitFor({state:'attached'});
 assert.equal(await page.locator('#sessions-table').getAttribute('aria-rowcount'),'201');
 assert.ok(await page.locator('#sessions-table-body tr[data-session-id]').count()<200);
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
 // Windowed table: selection, filters, bulk actions, focus, row menu and keyboard over 150 rows.
 await page.setViewportSize({width:1200,height:850});
 await page.evaluate(async()=>{
  document.body.innerHTML='<div id="tab-agents" class="active"><div id="sessions-region"><section id="sessions-section" style="height:700px;display:flex;flex-direction:column"></section></div></div>';
  const host=document.getElementById('sessions-section');host.innerHTML=await(await fetch('/web/pages/sessions/sessions.html')).text();
  const rows=Array.from({length:150},(_,i)=>({id:'w-'+i,title:'Window '+i,agent_id:'one',status:'active',metadata_revision:0,created_at:1,last_active_at:1000-i,message_count:0}));
  const writes=[];
  const request=async(url,method='GET',body)=>{const parsed=new URL(url,location.origin);
   if(url.startsWith('/sessions/stats'))return {sessions:rows.filter(r=>r.status===parsed.searchParams.get('status')),next_offset:null};
   if(url.startsWith('/sessions/search'))return {results:[],continuation:null};
   const id=decodeURIComponent(parsed.pathname.split('/')[2]),row=rows.find(r=>r.id===id);
   if(method!=='GET'&&row){writes.push({id,method,path:parsed.pathname});if(method==='DELETE'){rows.splice(rows.indexOf(row),1);return {};}if(parsed.pathname.endsWith('/archive'))row.status='archived';row.metadata_revision++;return {session:structuredClone(row)};}
   throw Error('Unexpected '+url);};
  const {mountSessions}=await import('/web/pages/sessions/js/sessions-page.js');
  window.win={rowIndex:id=>[...document.querySelectorAll('#sessions-table-body tr[data-session-id]')].findIndex(r=>r.dataset.sessionId===id)+Number(document.querySelector('#sessions-table-body tr[data-session-id]')?.getAttribute('aria-rowindex')||2)-2,rows,writes,controller:mountSessions(host,{request,userId:'window',roster:[{id:'one',name:'One'}],getSessionId:()=>null,open:()=>{},changed:()=>{}})};
  await new Promise(r=>setTimeout(r,400));
 });
 const drawn=()=>page.locator('#sessions-table-body tr[data-session-id]').evaluateAll(rows=>rows.map(r=>r.dataset.sessionId));
 const wrap=page.locator('#sessions-table-wrap');
 const scrollTo=async top=>{await wrap.evaluate((n,t)=>{n.scrollTop=t==='end'?n.scrollHeight:t;},top);await page.waitForTimeout(200);};
 const count=()=>page.locator('#sessions-selection-count').innerText();
 let ids=await drawn();
 assert.ok(ids.length<100&&ids.includes('w-0')&&!ids.includes('w-149'),JSON.stringify(ids.length));
 assert.equal(await page.locator('#sessions-table').getAttribute('aria-rowcount'),'151');
 assert.equal(await page.locator('tr[data-session-id="w-0"]').getAttribute('aria-rowindex'),'2');
 await scrollTo('end');ids=await drawn();
 assert.ok(ids.includes('w-149')&&!ids.includes('w-0'));
 assert.equal(await page.locator('tr[data-session-id="w-149"]').getAttribute('aria-rowindex'),'151');
 // The sticky header (its th cells are the sticky boxes) stays on screen at the end of the scroll.
 assert.ok(await page.evaluate(()=>{const h=document.querySelector('#sessions-table thead th').getBoundingClientRect(),w=document.getElementById('sessions-table-wrap').getBoundingClientRect();return h.top>=w.top-1&&h.bottom<=w.bottom;}));
 if(await page.locator('[data-sessions-footer-gutter]').first().getAttribute('aria-pressed')!=='true')await page.locator('[data-sessions-footer-gutter]').first().click();
 // A selection survives a scroll away and back.
 await scrollTo(0);await page.locator('tr[data-session-id="w-0"] .sessions-check-cell').click();
 await scrollTo('end');assert.equal(await count(),'1 session selected');
 await scrollTo(0);assert.equal(await page.locator('tr[data-session-id="w-0"] .sessions-check-cell.checked').count(),1);
 // Select all covers rows that are not drawn.
 await page.locator('[data-sessions-footer-checkall]').first().click();
 assert.equal(await count(),'150 sessions selected');
 // A filter that hides rows takes them out of the selection: "all" never includes hidden rows.
 await page.locator('#sessions-search-input').fill('Window 1');await page.waitForTimeout(600);
 const shown=Array.from({length:150},(_,i)=>'w-'+i).filter(id=>('Window '+id.slice(2)).toLowerCase().includes('window 1'));
 assert.equal(await count(),shown.length+' sessions selected');
 // The bulk archive acts on exactly the selected ids, drawn or not.
 await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(500);
 await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(800);
 assert.deepEqual((await page.evaluate(()=>win.writes.filter(w=>w.path.endsWith('/archive')).map(w=>w.id))).sort(),shown.slice().sort());
 await page.locator('#sessions-search-input').fill('');await page.waitForTimeout(600);
 const reload=async()=>{await page.evaluate(()=>window.dispatchEvent(new Event('v3:sessions-changed')));await page.waitForTimeout(600);};
 // A row changed while it is outside the window shows its current data when it comes back.
 await scrollTo('end');assert.equal(await page.locator('tr[data-session-id="w-0"]').count(),0);
 await page.evaluate(()=>{win.rows.find(r=>r.id==='w-0').title='Window 0 renamed';});await reload();
 await scrollTo(0);assert.match(await page.locator('tr[data-session-id="w-0"] .session-row-title-label').innerText(),/Window 0 renamed/);
 // A re-slice in the middle keeps the scroll position and the two spacer nodes.
 const rowPx=await page.locator('tr[data-session-id="w-0"]').evaluate(r=>r.getBoundingClientRect().height);
 await scrollTo(Math.round(30*rowPx));
 await page.evaluate(()=>{document.querySelector('#sessions-table-body [data-spacer="top"]').__kept=1;document.querySelector('#sessions-table-body [data-spacer="bottom"]').__kept=1;});
 const target=Math.round(45*rowPx);await scrollTo(target);
 const slice=await page.evaluate(()=>({top:document.getElementById('sessions-table-wrap').scrollTop,keptTop:document.querySelector('#sessions-table-body [data-spacer="top"]')?.__kept===1,keptBottom:document.querySelector('#sessions-table-body [data-spacer="bottom"]')?.__kept===1,spacerHover:getComputedStyle(document.querySelector('#sessions-table-body [data-spacer="top"]')).cursor}));
 assert.ok(Math.abs(slice.top-target)<=1&&slice.keptTop&&slice.keptBottom&&slice.spacerHover==='default',JSON.stringify(slice));
 // A selected row that leaves the data is not sent by a bulk action.
 await scrollTo(0);
 await page.locator('tr[data-session-id="w-2"] .sessions-check-cell').click();await page.locator('tr[data-session-id="w-3"] .sessions-check-cell').click();
 assert.equal(await count(),'2 sessions selected');
 await page.evaluate(()=>{const rows=win.rows;rows.splice(rows.findIndex(r=>r.id==='w-3'),1);});await reload();
 assert.equal(await count(),'1 session selected');
 const writesBefore=await page.evaluate(()=>win.writes.length);
 await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(500);await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(800);
 assert.deepEqual(await page.evaluate(b=>win.writes.slice(b).map(w=>w.id),writesBefore),['w-2']);
 // Permanent delete over more rows than the window: select all archived, filter, delete exactly those.
 await page.locator('[data-sessions-footer-view="archived"]').first().click();await page.waitForTimeout(600);
 await page.locator('[data-sessions-footer-checkall]').first().click();
 const archivedNow=await page.evaluate(()=>win.rows.filter(r=>r.status==='archived').map(r=>r.id));
 // Only archived rows are selected here, so the panel counts them as archived sessions.
 assert.equal(await count(),archivedNow.length+' Session'+(archivedNow.length===1?'':'s')+' archived');
 await page.locator('#sessions-search-input').fill('Window 11');await page.waitForTimeout(600);
 const doomed=archivedNow.filter(id=>('window '+id.slice(2)).includes('window 11'));
 assert.equal(await count(),doomed.length+' Session'+(doomed.length===1?'':'s')+' archived');
 const beforeDelete=await page.evaluate(()=>win.writes.length);
 await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(500);await page.locator('#sessions-archive-btn').click();await page.waitForTimeout(800);
 assert.deepEqual((await page.evaluate(b=>win.writes.slice(b).filter(w=>w.method==='DELETE').map(w=>w.id),beforeDelete)).sort(),doomed.slice().sort());
 await page.locator('#sessions-search-input').fill('');await page.waitForTimeout(600);
 // Leave the archived view the way the first scenario does (the merged view).
 await page.locator('[data-sessions-footer-view="both"]').first().click();await page.waitForTimeout(600);
 // The focused row stays drawn however far the table scrolls.
 const first=(await drawn())[0];
 await page.locator('tr[data-session-id="'+first+'"]').focus();await scrollTo('end');
 assert.equal(await page.locator('tr[data-session-id="'+first+'"]').count(),1);
 assert.equal(await page.evaluate(()=>document.activeElement?.closest('tr')?.dataset.sessionId),first);
 // An open row menu holds the drawn rows as they are.
 await page.locator('#sessions-search-input').focus();await scrollTo(0);
 const menuRow=(await drawn())[3];
 await page.locator('tr[data-session-id="'+menuRow+'"]').click({button:'right',position:{x:90,y:12}});await page.locator('.popover').waitFor();
 const held=await drawn();await scrollTo('end');
 // While the menu is open its row and the slice stay; a menu that closes on scroll holds nothing.
 if(await page.locator('.popover').count())assert.deepEqual(await drawn(),held);
 await page.keyboard.press('Escape');await page.waitForTimeout(450);
 // Tab moves on past the last row drawn at the start.
 await scrollTo(0);const edge=(await drawn()).length;
 await page.locator('tr[data-session-id="'+(await drawn())[0]+'"]').focus();
 let reached=-1;
 for(let i=0;i<900&&reached<edge+3;i++){await page.keyboard.press('Tab');reached=await page.evaluate(()=>{const id=document.activeElement?.closest('#sessions-table-body tr')?.dataset.sessionId;return id?win.rowIndex(id):-1;});if(reached<0&&i>5)break;}
 assert.ok(reached>=edge+3,'Tab reached row '+reached+' of a window of '+edge);
 await page.evaluate(()=>win.controller.destroy());
 assert.deepEqual(errors,[]);
 console.log('PASS reference renderer: zero statistics, selection, confirmation, partial batch, stable retry receipt, unarchive, two-step permanent deletion, server search, narrow layout, teardown, long catalog scrolling and docked footer');
}finally{await browser?.close();server.close();}
