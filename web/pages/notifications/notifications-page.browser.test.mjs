// The Notifications page (web/pages/notifications/notifications-page.js): device entries get
// their label, and the entry this browser caused (turning notifications on here, kept by
// web/push/caused.js) shows as read and does not count as unread here, only here. People asking
// for help come first until their request is gone. The number beside the sidebar link is the
// shell's (web/shell/notification-count.browser.test.mjs); the page only says when to read it again.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const FIXTURE='<!doctype html><html><head><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/pages/notifications/notifications.css"><link rel="stylesheet" href="/web/pages/notifications/conversation.css"></head><body><meta name="viewport" content="width=device-width,initial-scale=1"><main id="tab-notifications"><div id="mount"></div></main></body></html>';
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end(FIXTURE);return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));

// The page part: the server's answers, what this browser keeps, then the page. `caused` is
// stored for `causedBy` (the person whose browser this is).
async function setup({caused,causedBy='u1',notices,help={requests:[],count:0},news=[],agents=[],choices={revision:0,types:{},agents:{},stay:{},sound:null}}){
 localStorage.clear();
 if(caused)localStorage.setItem('webagent.push.caused.'+causedBy,JSON.stringify(caused));
 const list=notices.map(n=>({severity:'info',created_at:1766400000,read_at:null,...n}));
 window.fixture={reads:0,list,help,checks:[],refuseCheck:false,news,asked:[],marked:[],choices,saves:[],conflict:null};
 const known=[['needs',true,true,true,true],['resumed',true,true,false,false],['model',false,true,true,true],['security',false,'always',true,'never']].map(([id,agent,page,popup,phone])=>({id,agent,page,popup,phone}));
 const defaults={stay:{answer:0,rest:8},sound:'chime',quiet:{on:false,from:'22:00',to:'07:00',urgent:true}};
 window.fetch=async(url,options={})=>{
  if(url==='/api/v3/auth/me')return new Response(JSON.stringify({user_id:'u1',csrf_token:'c',is_admin:false,role:'user'}));
  if(url==='/api/v3/notices'){fixture.reads+=1;return new Response(JSON.stringify({notices:list,unread:list.filter(n=>n.read_at===null).length}));}
  if(url==='/api/v3/staff-requests')return fixture.help?new Response(JSON.stringify(fixture.help)):new Response('{}',{status:503});
  if(url==='/api/v3/models/agents')return new Response(JSON.stringify({agents}));
  if(url.startsWith('/api/v3/notifications/agents?')||url==='/api/v3/notifications/agents'){
   const q=new URL(url,location.href).searchParams;fixture.asked.push(q.toString());
   const all=fixture.news.filter(n=>(!q.get('agent')||n.agent.id===q.get('agent'))&&(!q.get('type')||n.type===q.get('type'))&&(!q.get('before')||n.id<Number(q.get('before'))));
   const entries=all.slice(0,2);return new Response(JSON.stringify({entries,next:all.length>2?entries.at(-1).id:null,unread:fixture.news.filter(n=>n.read_at===null).length}));}
  if(url==='/api/v3/notifications/agents/read'){const b=JSON.parse(options.body);fixture.marked.push(b);for(const n of fixture.news)if(!b.id||b.id===n.id)n.read_at=1766400200;return new Response('{"marked":1}');}
  if(url==='/api/v3/notifications/choices'){
   if(options.method==='PUT'){const b=JSON.parse(options.body);fixture.saves.push(b);
    if(fixture.conflict){fixture.choices=fixture.conflict;fixture.conflict=null;return new Response('{"error":"changed"}',{status:409});}
    fixture.choices={...b,revision:b.revision+1};}
   return new Response(JSON.stringify({...fixture.choices,quiet_now:Boolean(fixture.choices.quiet?.on),time_zone:'America/New_York',known,defaults}));}
  if(url==='/api/v3/notices/read'){for(const n of list)n.read_at=1766400200;return new Response('{"marked":1}');}
  if(url==='/api/v3/notices/check'&&(options.method||'GET')==='POST'){
   if(fixture.refuseCheck)return new Response('{}',{status:500});
   fixture.checks.push({body:JSON.parse(options.body),csrf:options.headers['x-csrf-token']});
   return new Response(JSON.stringify({requested:true}));
  }
  throw Error('Unexpected '+(options.method||'GET')+' '+url);
 };
 const {start}=await import('/web/pages/notifications/notifications-page.js');
 start(document.getElementById('mount'));
 await new Promise(r=>setTimeout(r,300));
}
// End of the page part.

const read=page=>page.evaluate(()=>({
 heading:document.querySelector('#mount h2')?.textContent,
 rows:[...document.querySelectorAll('#mount .alert-item')].map(row=>({read:row.dataset.read,button:Boolean(row.querySelector('button')),meta:row.querySelector('.alert-meta').textContent.split(' · ').pop()})),
 empty:document.querySelector('#mount .alerts-news .alerts-empty')?.textContent||null,
 links:[...document.querySelectorAll('#mount .alerts-chat-news a')].map(a=>a.getAttribute('href')),
 key:Boolean(document.querySelector('#mount .alerts-push-key')),
}));
const AGENTS=[{id:'a1',name:'Basil'},{id:'b:2',name:'Cedar <b>'}];
const entry=(id,type,agent,more={})=>({id,type,session_id:'chat '+id,agent,title:'Chat '+id,text:'Text '+id,severity:'info',created_at:1766400000+id,read_at:null,...more});
const DEVICE={id:40,kind:'device',message:'Notifications were turned on for Chrome on Linux.'};
const STORAGE={id:39,kind:'storage_level',message:'Storage is nearly full.'};
let browser;const errors=[];
async function open(options,viewport={width:1000,height:700},isMobile=false){
 const page=await browser.newPage({viewport,isMobile,hasTouch:isMobile});
 if(options.help)await page.clock.install();
 page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
 await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
 const ready=page.evaluate(setup,options);if(options.help)await page.clock.runFor(400);await ready;
 return page;
}
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});

 // The browser that turned notifications on: its entry is read here and not counted.
 let page=await open({caused:[40],notices:[DEVICE,STORAGE]});
 let seen=await read(page);
 assert.equal(seen.heading,'Your notifications (1 unread)');
 assert.deepEqual(seen.rows,[{read:'true',button:false,meta:'Device'},{read:'false',button:true,meta:'Storage'}]);
 // A new entry found by web/push/caused.js redraws the page at once.
 const before=await page.evaluate(()=>fixture.reads);
 await page.evaluate(()=>window.dispatchEvent(new CustomEvent('v3-notices-changed')));await page.waitForTimeout(200);
 assert.equal(await page.evaluate(()=>fixture.reads),before+1);
 await page.close();

 // Another browser, or another person's entries kept here: counted as unread.
 for(const options of [{notices:[DEVICE,STORAGE]},{caused:[40],causedBy:'u2',notices:[DEVICE,STORAGE]}]){
  page=await open(options);seen=await read(page);
  assert.equal(seen.heading,'Your notifications (2 unread)',JSON.stringify(options));
  assert.deepEqual(seen.rows.map(r=>[r.read,r.button,r.meta]),[['false',true,'Device'],['false',true,'Storage']]);
  await page.close();
 }

 // Marking read tells the shell, once the server has it.
 page=await open({notices:[STORAGE]});
 await page.evaluate(()=>{fixture.told=0;window.addEventListener('v3-notices-read',()=>{fixture.told+=1;});});
 await page.getByRole('button',{name:'Mark read',exact:true}).click();
 await page.waitForFunction(()=>document.querySelector('#mount h2').textContent==='Your notifications');
 assert.equal(await page.evaluate(()=>fixture.told),1);
 await page.close();

 // Already read on another device: nothing changes.
 page=await open({caused:[40],notices:[{...DEVICE,read_at:1766400100}]});
 seen=await read(page);assert.equal(seen.heading,'Your notifications');
 await page.close();

 // Nothing yet: the empty text names device changes too.
 page=await open({notices:[]});
 seen=await read(page);
 assert.equal(seen.empty,'Nothing new. What your agents did, security warnings about your account, storage warnings, automatic cleanups and changes to your devices appear here.');
 assert.deepEqual(seen.links,['#/notifications/settings','#/account']);
 // The new-key button is for administrators only.
 assert.equal(seen.key,false);
 await page.close();

 // People asking for help: first on the page, text shown as text.
 const requests=[{session_id:'chat 1',agent:{id:'a1',name:'Basil'},person:'Maria Holm',requested_at:1766400000,reason:'<b>Refund</b> over the limit'},
  {session_id:'chat 2',agent:{id:'a1',name:'Basil'},person:'Tom',requested_at:1766300000,reason:null}];
 for(const mobile of [false,true]){
  page=await open({notices:[STORAGE],help:{requests,count:2}},mobile?{width:390,height:844}:{width:1200,height:800},mobile);
  const titles=()=>page.locator('#mount h2').allTextContents();
  assert.deepEqual(await titles(),['People Asking For Help (2)','Your notifications (1 unread)']);
  const rows=page.locator('.alerts-help-requests .alert-item');
  assert.deepEqual(await rows.locator('.alert-message').allTextContents(),['Maria Holm asks for help with Basil','Tom asks for help with Basil']);
  assert.equal(await rows.first().locator('.alert-reason').textContent(),'Reason: <b>Refund</b> over the limit');assert.equal(await rows.locator('b').count(),0);
  assert.equal(await rows.nth(1).locator('.alert-reason').count(),0);
  assert.equal(await rows.getByRole('button',{name:'Mark read'}).count(),0);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'nothing spills sideways');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/notifications-'+(mobile?'phone':'desktop')+'.png',fullPage:true});
  // The ordinary opening of a chat; the join question belongs to it.
  await rows.first().getByRole('button',{name:'Open chat'}).click();
  assert.equal(await page.evaluate(()=>window.__webagentOpenSession),'chat 1');
  // Hidden: nothing is read. Back on screen: read at once. A failed read keeps what is known.
  const hide=hidden=>page.evaluate(hidden=>{Object.defineProperty(document,'hidden',{configurable:true,value:hidden});document.dispatchEvent(new Event('visibilitychange'));},hidden);
  const reads=()=>page.evaluate(()=>fixture.reads);
  await hide(true);const count=await reads();await page.clock.runFor(61000);assert.equal(await reads(),count);
  await page.evaluate(()=>{fixture.help=null;});await hide(false);await page.waitForFunction(n=>fixture.reads===n+1,count);
  assert.deepEqual(await titles(),['People Asking For Help (2)','Your notifications (1 unread)']);
  // Someone joined: gone at the next minute.
  await page.evaluate(()=>{fixture.help={requests:[],count:0};});await page.clock.runFor(61000);
  await page.waitForFunction(()=>!document.querySelector('.alerts-help-requests'));
  await page.close();
 }
 // Model problems: Check now is on the inactive entry only, and calls the server once.
 const modelRows=[
  {id:41,kind:'model_inactive',severity:'warning',message:'Default subscription is not working (usage limit reached).',action:'check_model'},
  {id:42,kind:'model_closed',severity:'info',message:'Default subscription was revoked. It is no longer checked.',read_at:1766400100},
  {id:43,kind:'model_recovered',severity:'info',message:'Default subscription is working again.',read_at:1766400100},
 ];
 page=await open({notices:modelRows});
 const kinds=await page.locator('#mount .alert-item .alert-meta').allTextContents();
 assert.deepEqual(kinds.map(t=>t.split(' · ').pop()),['Model inactive','Model closed','Model recovered']);
 assert.equal(await page.getByRole('button',{name:'Check now'}).count(),1);
 await page.locator('#mount .alert-item').first().getByRole('button',{name:'Check now'}).click();
 await page.waitForFunction(()=>fixture.checks.length===1);
 assert.deepEqual(await page.evaluate(()=>fixture.checks),[{body:{id:41},csrf:'c'}]);
 assert.equal(await page.locator('#mount .alert-item').first().getByRole('button',{name:'Checking…'}).isDisabled(),true);
 await page.close();
 // A refused check brings the button back with its error.
 page=await open({notices:[modelRows[0]]});
 await page.evaluate(()=>{fixture.refuseCheck=true;});
 await page.getByRole('button',{name:'Check now'}).click();
 await page.waitForFunction(()=>[...document.querySelectorAll('button')].some(b=>b.textContent==='Could not check the model'));
 assert.equal(await page.getByRole('button',{name:'Could not check the model'}).isDisabled(),false);
 await page.close();

 // What agents did stands with the app's own entries by time; filters, older ones and reading.
 const NEWS=[entry(90,'needs',AGENTS[0],{severity:'warning',text:'<i>Refund?</i>'}),entry(80,'finished',AGENTS[1]),entry(70,'failed',AGENTS[0]),entry(60,'finished',AGENTS[0],{read_at:1766400100})];
 const MODEL={...modelRows[0],created_at:1766400085,agents:[AGENTS[1]],agents_more:2};
 for(const mobile of [false,true]){
  page=await open({notices:[MODEL],news:NEWS,agents:AGENTS},mobile?{width:390,height:844}:{width:1200,height:800},mobile);
  const messages=()=>page.locator('#mount .alerts-news .alert-message').allTextContents();
  const shows=texts=>page.waitForFunction(t=>JSON.stringify([...document.querySelectorAll('#mount .alerts-news .alert-message')].map(n=>n.textContent))===t,JSON.stringify(texts));
  await shows(['Chat 90',MODEL.message,'Chat 80']);
  assert.equal(await page.locator('#mount .alerts-news h2').textContent(),'Your notifications (4 unread)');
  assert.equal(await page.locator('#mount .alerts-news i, #mount .alerts-news b').count(),0,'text is shown as text');
  assert.equal(await page.locator('.alert-item').nth(1).locator('.alert-reason').textContent(),'Affects Cedar <b> and 2 other agents');
  assert.equal(await page.locator('.alert-item').nth(1).locator('.alert-reason a').getAttribute('href'),'#/notifications/settings/b%3A2');
  assert.match(await page.locator('.alert-item').first().locator('.alert-meta').first().textContent(),/ · Basil · Needs you$/);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'nothing spills sideways');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/news-'+(mobile?'phone':'desktop')+'.png',fullPage:true});
  await page.getByRole('button',{name:'Show older'}).click();
  await shows(['Chat 90',MODEL.message,'Chat 80','Chat 70','Chat 60']);
  assert.equal(await page.getByRole('button',{name:'Show older'}).count(),0);
  await page.getByRole('button',{name:'App',exact:true}).click();await shows([MODEL.message]);
  await page.getByRole('button',{name:'Agents',exact:true}).click();await shows(['Chat 90','Chat 80']);
  await page.getByRole('button',{name:'All',exact:true}).click();await shows(['Chat 90',MODEL.message,'Chat 80']);
  await page.locator('select[aria-label="Type"]').selectOption('finished');await shows(['Chat 80','Chat 60']);
  // An agent's own list holds the model problem that affects it.
  await page.locator('select[aria-label="Type"]').selectOption('');await page.locator('select[aria-label="Agent"]').selectOption('b:2');
  await shows([MODEL.message,'Chat 80']);
  assert.equal(await page.getByRole('button',{name:'Mark all read'}).count(),0);
  await page.locator('select[aria-label="Agent"]').selectOption('');await shows(['Chat 90',MODEL.message,'Chat 80']);
  await page.locator('.alert-item').first().getByRole('button',{name:'Open chat'}).click();
  await page.waitForFunction(()=>fixture.marked.length===1);
  assert.deepEqual(await page.evaluate(()=>[fixture.marked,window.__webagentOpenSession]),[[{id:90}],'chat 90']);
  await page.waitForFunction(()=>document.querySelector('.alerts-news h2').textContent==='Your notifications (3 unread)');
  await page.getByRole('button',{name:'Mark all read'}).click();
  await page.waitForFunction(()=>document.querySelector('.alerts-news h2').textContent==='Your notifications');
  await page.close();

  // Settings: each type's places, each agent on or off, and the agent's own page.
  page=await open({notices:[],agents:AGENTS},mobile?{width:390,height:844}:{width:1200,height:800},mobile);
  const go=hash=>page.evaluate(hash=>{location.hash=hash;},hash);
  const settings=page.locator('.alerts-settings');
  const press=name=>settings.getByRole('checkbox',{name,exact:true}).evaluate(box=>box.click());
  const saved=count=>page.waitForFunction(count=>fixture.saves.length===count,count).then(()=>page.evaluate(()=>{const {types,agents}=fixture.choices;return{types,agents};}));
  await go('#/notifications/settings');await settings.locator('[data-type="needs"]').waitFor();
  assert.equal(await page.locator('.alerts-lists').isVisible(),false);
  assert.deepEqual(await settings.locator('h2').allTextContents(),['Pop-Ups In The Open App','Quiet Hours','On Your Phone','From Your Agents','From The App','Agents']);
  assert.deepEqual(await settings.locator('[data-type="security"] .alerts-way-fixed').allTextContents(),['Always','Not sent']);
  assert.equal(await settings.getByRole('checkbox',{name:'Continued by itself: Phone'}).isChecked(),false);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'settings do not spill sideways');
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/settings-'+(mobile?'phone':'desktop')+'.png',fullPage:true});
  await press('Needs you: Phone');assert.deepEqual(await saved(1),{types:{needs:{phone:false}},agents:{}});
  // Changed elsewhere meanwhile: made again on what is there now.
  await page.evaluate(()=>{fixture.conflict={revision:9,types:{model:{page:false}},agents:{},stay:{},sound:null};});
  await press('Basil');assert.deepEqual(await saved(3),{types:{model:{page:false}},agents:{a1:{on:false}}});
  // Not kept on the page: nothing to pop up either.
  assert.equal(await settings.getByRole('checkbox',{name:'Model problems: Pop-Up'}).isDisabled(),false);
  const choices=()=>page.evaluate(()=>{const {stay,sound,types}=fixture.choices;return{stay,sound,types};});
  // How long pop-ups stay, the app's sound, and a type with its own.
  const rest=settings.locator('[data-stay="rest"]');
  assert.equal(await rest.locator('select').inputValue(),'time');await rest.locator('select').selectOption('close');await saved(4);
  assert.deepEqual((await choices()).stay,{rest:0});assert.equal(await rest.getByRole('spinbutton').isVisible(),false);
  await settings.getByLabel('App sound',{exact:true}).selectOption('bell');await saved(5);assert.equal((await choices()).sound,'bell');
  const own=settings.getByLabel('Needs you: sound',{exact:true});
  await page.waitForFunction(()=>document.querySelector('.alerts-settings [data-type="needs"] select').options[0].textContent==='Same as the app (Bell)');
  await own.selectOption('none');await saved(6);assert.deepEqual((await choices()).types.needs,{sound:'none'});
  await own.selectOption('');await saved(7);
  await settings.getByRole('link',{name:'Basil'}).click();
  await settings.getByText('Notifications From Basil').waitFor();
  assert.equal(await settings.locator('section').nth(1).evaluate(node=>node.inert),true);
  await press('Notifications');await saved(8);await page.waitForFunction(()=>!document.querySelectorAll('.alerts-settings section')[1].inert);
  await press('Needs you: Phone');assert.deepEqual((await saved(9)).agents.a1.types,{needs:{phone:false}});
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/agent-'+(mobile?'phone':'desktop')+'.png',fullPage:true});
  await settings.getByRole('button',{name:'Use the general choices'}).click();await saved(10);
  await page.waitForFunction(()=>document.querySelector('.alerts-settings [data-type="needs"] input[aria-label$="Phone"]').checked);
  await go('#/notifications/settings');await settings.getByRole('heading',{name:'Quiet Hours'}).waitFor();
  // Quiet hours: off until switched on, then from when until when; approving on the phone itself is off at first.
  const last=()=>page.evaluate(()=>fixture.saves.at(-1));
  const from=settings.getByLabel('Quiet hours: From');assert.equal(await from.isVisible(),false);
  assert.match(await settings.textContent(),/America\/New York/);
  await press('Quiet hours');await from.waitFor();
  assert.deepEqual((await last()).quiet,{on:true,from:'22:00',to:'07:00',urgent:true});
  await from.fill('21:15');await page.waitForFunction(()=>fixture.saves.at(-1).quiet.from==='21:15');
  await press('Let through what waits for your answer');await page.waitForFunction(()=>fixture.saves.at(-1).quiet.urgent===false);
  const lock=settings.getByRole('checkbox',{name:'Approve from the lock screen'});assert.equal(await lock.isChecked(),false);
  await press('Approve from the lock screen');await page.waitForFunction(()=>fixture.saves.at(-1).lock_approve===true);
  assert.equal((await last()).quiet.from,'21:15','one choice keeps the others');
  if(process.env.SHOTS){await settings.getByRole('heading',{name:'Quiet Hours'}).scrollIntoViewIfNeeded();await page.screenshot({path:`${process.env.SHOTS}/quiet-${page.viewportSize().width}.png`});}
  await go('#/notifications/settings/gone');await settings.getByText('This agent is not in your list of agents.').waitFor();
  await go('#/notifications');await page.waitForFunction(()=>!document.querySelector('.alerts-lists').hidden&&document.querySelector('.alerts-settings').hidden);
  await page.getByText('Quiet hours until 07:00. New notifications wait here.').waitFor();
  await page.close();
 }
 assert.deepEqual(errors,[]);
 console.log('notifications page fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
