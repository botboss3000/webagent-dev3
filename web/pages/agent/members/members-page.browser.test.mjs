// The Members and access page: one row per group with its state, the two choices, the open link,
// the help requests and chats staff may join, people, the member levels with the Visitor fields greyed under Registered, the
// limits, and the built-in private agent. Phone and desktop.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','pages/agent/agents.css','shared-assets/shell/app.css','components/list/list.css','components/models/save-indicator.css','components/skeleton/skeleton.css','components/button/button.css', 'components/config-controls/config-controls.css','components/config-rows/config-rows.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px;max-width:750px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":true,"duration_ms":17}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
CSS.push('shell/tokens.css');
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();await page.clock.install();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {renderMembers}=await import('/web/pages/agent/members/page.js');
   const level=(id,name,more={})=>({id,name,revision:1,...more});
   const agent={id:'one',short_name:'basil',revision:3,private:false,can_manage:true,owner_limits:{agent_users:50,agent_users_at_once:3,visitor_daily_turns:30,guest_retention_days:365},
    member_access:{visitor_access:false,share_link:false,conversation_privacy:'operator_reviewable'},
    capability_levels:{revision:1,order:['operator','member','visitor'],levels:{operator:level('operator','Operator'),member:level('member','Member'),visitor:level('visitor','Visitor',{daily_turns:50})}}};
   const embed={revision:5,config:{enabled:true,allowed_origins:['https://example.com'],new_guests_per_day:25}};
   window.fixture={agent,embed,paying:false,sent:[],joins:[],denied:false,list:{requests:[],chats:[],next:null},older:null,lists:[],joined:null};
   const refuse=()=>{throw Object.assign(Error('changed elsewhere'),{status:409});};
   const request=async(url,method='GET',sent)=>{
    const body=sent&&JSON.parse(JSON.stringify(sent)); // as on the wire: an emptied field is left out
    if(method!=='GET')fixture.sent.push({url,body:structuredClone(body)});
    if(url==='/models/agents/one/identity'){
     if(method==='PUT'){if(body.revision!==agent.revision)refuse();if('app_login_members' in body.member_access)throw Error('retired switch');agent.member_access=structuredClone(body.member_access);agent.revision++;}
     // The server's number: a paying owner's own one counts, anyone else's is capped by the plan.
     const own=agent.capability_levels.levels.visitor.daily_turns,plan=agent.owner_limits.visitor_daily_turns;
     return {...structuredClone(agent),visitor_messages:'messages' in fixture?fixture.messages:{paying:fixture.paying,now:fixture.paying?own??plan:Math.min(own??plan,plan)},new_guests:agent.member_access.visitor_access?{per_day:Math.min(10,embed.config.new_guests_per_day??10),plan_limit:10,own_limit:embed.config.new_guests_per_day??null,last_24_hours:4,retention_days:365,archive_days:365}:null};
    }
    if(url==='/agents/one/embed'){if(method==='PUT'){if(body.expected_revision!==embed.revision)refuse();embed.config=structuredClone(body.config);embed.revision++;}return structuredClone(embed);}
    if(url==='/agents/one/capability-ladder'){if(body.expected_revision!==agent.capability_levels.revision)refuse();agent.capability_levels={...structuredClone(body.ladder),revision:body.expected_revision+1};agent.revision++;return {capability_levels:agent.capability_levels};}
    if(url==='/agents/one/members')return {capability_levels:structuredClone(agent.capability_levels),owner_id:'owner',members:[{user_id:'owner',username:'owner',capability_level_id:'operator',relationship:'owner'},{user_id:'gone',username:'gone',capability_level_id:'visitor',relationship:'caller',access_origin:'none'}]};
    if(url==='/agents/one/shared-sessions'){fixture.lists.push(url);if(fixture.denied)throw Error('No access');return structuredClone(fixture.list);}
    if(url==='/agents/one/shared-sessions?before=c%2F1'){fixture.lists.push(url);return structuredClone(fixture.older);}
    if(url==='/agents/one/actions')return {actions:[{id:'a1',tool:'source_publish',state:'uncertain',attempt:1,critical:true,requester:'gone',session_id:'help',created_at:1793440000}]};
    if(url.endsWith('/join')&&method==='POST'){fixture.joins.push(url);if(fixture.gone)throw Object.assign(Error('Not found'),{status:404});for(const row of [...fixture.list.requests,...fixture.list.chats])if(url==='/sessions/'+encodeURIComponent(row.session_id)+'/join')row.in_chat=true;return {joined:true,already:false};}
    throw Error('Unscoped route '+url);
   };
   window.remount=()=>renderMembers(document.querySelector('#host'),request,{agentId:'one'});await remount();
  });
  const row=id=>page.locator('[data-register-for="'+id+'"]'),state=id=>row(id).locator('.spl-hint');
  const until=(id,text)=>page.waitForFunction(([id,text])=>document.querySelector('[data-register-for="'+id+'"] .spl-hint')?.textContent===text,[id,text]);
  const settled=()=>page.waitForFunction(()=>{const menu=document.querySelector('.spl-menu'),detail=document.querySelector('.spl-detail');return menu.hidden!==detail.hidden&&!detail.className.includes('is-')&&!menu.className.includes('is-out')&&!menu.className.includes('is-in-');});
  const open=async id=>{await row(id).click();await page.waitForFunction(()=>document.querySelector('.spl-menu').hidden);};
  const back=async()=>{await page.locator('.spl-back').click();await page.waitForFunction(()=>document.querySelector('.spl-detail').hidden);await settled();};
  const fits=async()=>assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'nothing spills sideways');
  const detail=page.locator('.spl-detail');

  // Every group is a row, in this order, with its state.
  assert.deepEqual(await page.locator('.spl-title').allTextContents(),['Who can use this agent','Help requests and chats','People','Member levels','Limits','Conversation privacy','Actions']);
  await until('people','1 person');await until('actions','1 recorded');await until('chats','Nobody is waiting');
  assert.equal(await state('access').textContent(),'Registered: people with an account');
  assert.equal(await state('levels').textContent(),'Operator, Member, Visitor');
  assert.equal(await state('limits').textContent(),'Up to 50 people in 30 days, 3 at once');
  assert.equal(await state('privacy').textContent(),'New conversations: operator-reviewable');
  await fits();

  // Registered: the link row says it matters only for visitors, and the Visitor fields are greyed.
  await open('access');
  assert.equal(await page.getByRole('radio').count(),2);
  assert.equal(await page.getByRole('radio',{name:/^Registered/}).isChecked(),true);
  assert.match(await detail.innerText(),/Matters only when visitors can use this agent/);
  await fits();await back();
  await open('levels');
  const closed='Visitors can’t use this agent. To set up the Visitor level, change who can use this agent to Visitors.';
  assert.equal(await detail.getByText(closed).count(),1);
  for(const title of ['messages per 24 hours','messages per 7 days','messages per 30 days','runs at once']){
   assert.equal(await page.getByLabel('Visitor '+title,{exact:true}).isDisabled(),true);
   assert.equal(await page.getByLabel('Member '+title,{exact:true}).isDisabled(),false);
  }
  await fits();await back();

  // Visitors: saved as one switch, even when the agent changed in another tab meanwhile.
  await open('access');
  await page.evaluate(()=>{fixture.agent.revision++;fixture.agent.member_access.max_users=40;});
  await page.getByRole('radio',{name:/^Visitors/}).check();
  await page.waitForFunction(()=>fixture.agent.member_access.visitor_access===true);
  assert.equal(await page.evaluate(()=>fixture.agent.member_access.max_users),40,'the other tab\'s change is kept');
  await detail.getByText(/Visitors can chat through the link below/).waitFor();
  await detail.locator('.conn-toggle-track').click();
  await page.waitForFunction(()=>fixture.agent.member_access.share_link===true);
  assert.match(await detail.innerText(),/\/app#\/chat\/basil\b/,'the link carries the short name');
  await back();
  assert.equal(await state('access').textContent(),'Visitors: anyone, open link on');
  assert.equal(await state('limits').textContent(),'Up to 40 people in 30 days, 3 at once');

  // The Visitor level can be set up now; a wrong number is refused and put back.
  await open('levels');
  assert.equal(await detail.getByText(closed).count(),0);
  const visitor=page.getByLabel('Visitor messages per 24 hours',{exact:true});
  await visitor.fill('0');await visitor.blur();
  await detail.getByText(/Use a whole number of at least 1/).waitFor();assert.equal(await visitor.inputValue(),'50');
  await visitor.fill('20');await visitor.blur();
  await page.waitForFunction(()=>fixture.agent.capability_levels.levels.visitor.daily_turns===20);
  await visitor.fill('');await visitor.blur();
  await page.waitForFunction(()=>fixture.agent.capability_levels.levels.visitor.daily_turns===undefined);
  // A level of one's own: added, moved, renamed, and deleted with a level for its people.
  await page.getByLabel('New level name').fill('Staff');await page.getByRole('button',{name:'Add level'}).click();
  await detail.getByRole('heading',{name:'Staff'}).waitFor();
  assert.equal(await page.evaluate(()=>fixture.agent.capability_levels.order.length),4);
  const staff=page.locator('.member-level',{hasText:'Staff'});
  assert.equal(await staff.getByRole('button',{name:'Move up'}).count(),0,'nothing goes above Operator');
  await staff.getByRole('button',{name:'Move down'}).click();
  await page.getByRole('dialog').getByRole('button',{name:'Change order'}).click();
  await page.waitForFunction(()=>fixture.agent.capability_levels.order[1]==='member');
  await staff.getByLabel('Name',{exact:true}).fill('Crew');await staff.getByLabel('Name',{exact:true}).blur();
  const crew=page.locator('.member-level',{hasText:'Crew'});await crew.getByRole('heading',{name:'Crew'}).waitFor();
  await fits();
  await crew.getByRole('button',{name:'Delete level'}).click();await crew.getByRole('button',{name:'Delete',exact:true}).click();
  await page.waitForFunction(()=>fixture.agent.capability_levels.order.length===3);
  assert.deepEqual(await page.evaluate(()=>Object.values(fixture.sent.filter(s=>s.body?.reassignments).at(-1).body.reassignments)),['member']);
  await back();assert.equal(await state('levels').textContent(),'Operator, Member, Visitor');

  // Limits: the day's numbers, and New guests per day saved without touching the widget's settings.
  await open('limits');
  const text=await detail.innerText();
  assert.match(text,/anyone else waits in line/);assert.match(text,/Higher plans allow more people at once/);
  assert.match(text,/New guests allowed now: 10 per day \(the lower of the owner's plan \(10\) and this agent's own number \(25\)\)\./);
  assert.match(text,/New guests in the last 24 hours: 4\./);
  assert.match(text,/Messages per visitor per 24 hours: 30 \(the Visitor level, capped by the owner's plan at 30\)\./);
  assert.match(text,/Guest chats are kept 365 days after their last use \(the owner's plan\), then kept for the owner 365 more days in the Guest archive, then deleted\./);
  assert.match(text,/This agent is busy, try later/);
  assert.equal(await page.getByLabel('People at once',{exact:true}).getAttribute('placeholder'),'Plan limit: 3');
  // An owner who pays: the plan's number is a start they may raise, and the page says so.
  await page.evaluate(async()=>{fixture.paying=true;await remount();});
  if(await page.locator('.spl-back').isVisible())await back();
  await open('levels');
  const raised=page.getByLabel('Visitor messages per 24 hours',{exact:true});
  assert.equal(await detail.getByText('Starts at 30 with your plan. You can raise it.').count(),1);
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/levels-'+(touch?'phone':'desktop')+'.png',fullPage:true});
  await fits();await raised.fill('200');await raised.blur();
  await page.waitForFunction(()=>fixture.agent.capability_levels.levels.visitor.daily_turns===200);
  await back();await open('limits');
  await detail.getByText(/Messages per visitor per 24 hours: 200 \(set on the Visitor level; the owner's plan starts it at 30\)\./).waitFor();
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/limits-'+(touch?'phone':'desktop')+'.png',fullPage:true});
  // Numbers that are missing: the plan has none, the reader may not know who pays, or nothing could be read.
  for(const [messages,shown,noPlan] of [[{paying:true,now:200},'200 (set on the Visitor level).',true],[{paying:false,now:50},'50 (the Visitor level).',true],
   [{now:200},"200 (the Visitor level and the owner's plan)."],[{now:null},'no limit from this agent (set one on the Visitor level).'],[null,'unknown.']]){
   await page.evaluate(async([messages,noPlan])=>{const plan=fixture.agent.owner_limits,kept=plan.visitor_daily_turns;if(noPlan)delete plan.visitor_daily_turns;fixture.messages=messages;await remount();plan.visitor_daily_turns=kept;},[messages,noPlan]);
   if(await page.locator('.spl-back').isVisible())await back();
   await open('limits');
   await detail.getByText('Messages per visitor per 24 hours: '+shown,{exact:true}).waitFor();
   assert.doesNotMatch(await detail.innerText(),/null|undefined/);
  }
  await page.evaluate(async()=>{delete fixture.messages;fixture.paying=false;delete fixture.agent.capability_levels.levels.visitor.daily_turns;await remount();});
  if(await page.locator('.spl-back').isVisible())await back();
  await open('limits');
  const guests=page.getByLabel('New guests per day',{exact:true});
  await guests.fill('6');await guests.blur();await detail.getByText(/New guests allowed now: 6 per day/).waitFor();
  assert.deepEqual(await page.evaluate(()=>fixture.embed.config),{enabled:true,allowed_origins:['https://example.com'],new_guests_per_day:6});
  const once=page.getByLabel('People at once',{exact:true});await once.fill('2');await once.blur();
  await page.waitForFunction(()=>fixture.agent.member_access.max_users_at_once===2);
  await once.fill('');await once.blur();await page.waitForFunction(()=>!('max_users_at_once' in fixture.agent.member_access));
  await fits();await back();

  await open('privacy');assert.match(await detail.innerText(),/People see a short line about this when they open a chat\. While Request help is on, they can also read it there\./);
  await page.getByLabel('Conversation privacy',{exact:true}).selectOption('private');
  await page.waitForFunction(()=>fixture.agent.member_access.conversation_privacy==='private');await back();
  assert.equal(await state('privacy').textContent(),'New conversations: private');

  // People: removed entries stay hidden until asked for.
  await open('people');
  const sections=page.locator('.members-section:visible');
  assert.deepEqual(await sections.locator('.members-section-title').allTextContents(),['All members']);
  assert.equal(await sections.locator('tbody tr:visible').count(),1);
  await sections.getByRole('button',{name:'Show inactive (1)'}).click();
  assert.equal(await sections.locator('tbody tr:visible').count(),2);
  await fits();await back();

  // Help requests and chats: the empty texts first.
  await open('chats');
  assert.deepEqual(await sections.locator('.members-section-title').allTextContents(),['Help requests','Chats']);
  await detail.getByText('People waiting for someone from the team.').waitFor();await detail.getByText('Chats you can join. Everyone in a chat sees when you join.').waitFor();
  await detail.getByText('Nobody is waiting.',{exact:true}).waitFor();
  await detail.getByText('No chats you can join. Private chats appear here only while someone asks for help.').waitFor();
  assert.equal(await detail.getByRole('button',{name:'Show more'}).count(),0);
  // The minute's refresh, only while the page is on screen, brings a request and the first chats.
  await page.evaluate(()=>{
   const now=Math.floor(Date.now()/1000),chat=(session_id,person,days,more={})=>({session_id,person,started_at:now-days*86400,last_active_at:now-3600*days,in_chat:false,request:null,...more});
   const asked={id:'r1',status:'pending',requested_at:now-300,reason:'<b>Refund</b> over the limit of 40 euros, the customer waits for an answer'};
   fixture.chat=chat;
   fixture.list={requests:[chat('help/1','Maria Holm',2,{request:asked})],chats:[chat('help/1','Maria Holm',2,{request:asked}),chat('c2','Tom',3,{in_chat:true}),chat('c3','',4)],next:'c/1'};
   fixture.older={requests:[],chats:[chat('c4','Ines',9)],next:null};
   Object.defineProperty(document,'hidden',{configurable:true,value:true});
  });
  const reads=()=>page.evaluate(()=>fixture.lists.length),before=await reads();
  await page.clock.runFor(61000);assert.equal(await reads(),before,'not read while hidden');
  await page.evaluate(()=>{delete document.hidden;});await page.clock.runFor(61000);
  const requests=sections.first().locator('.staff-chat'),chats=sections.nth(1).locator('.staff-chat');
  await requests.first().waitFor();
  assert.match(await requests.innerText(),/Maria Holm\s+asked \dm ago\s+Reason: <b>Refund<\/b> over the limit/);assert.equal(await detail.locator('.staff-chat b').count(),0);
  assert.deepEqual(await chats.locator('strong').allTextContents(),['Maria Holm','Tom','Someone']);
  assert.match(await chats.nth(1).innerText(),/started .+, last active \dh ago\s+You're in this chat\s+Open chat/);
  assert.deepEqual(await chats.getByRole('button').allTextContents(),['Join chat','Open chat','Join chat']);
  assert.equal(await sections.nth(1).locator('.members-empty').isHidden(),true);
  // On a phone each row is a card with the button under the text; beside it on a computer.
  const [words,button]=[await requests.locator('.staff-chat-text').boundingBox(),await requests.getByRole('button').boundingBox()];
  if(touch){assert.ok(button.y>=words.y+words.height);assert.ok(button.height>=44);}else assert.ok(button.x>=words.x+words.width);
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:process.env.SHOTS+'/members-'+(touch?'phone':'desktop')+'.png',fullPage:true});
  // Show more adds the older chats once, and they stay at the next refresh; a closed one goes.
  await detail.getByRole('button',{name:'Show more'}).click();await chats.nth(3).waitFor();
  assert.equal(await detail.getByRole('button',{name:'Show more'}).count(),0);
  await page.evaluate(()=>{fixture.list.chats=fixture.list.chats.filter(chat=>chat.session_id!=='c2');fixture.list.chats.unshift(fixture.chat('c0','New one',0));});
  await page.clock.runFor(61000);await chats.getByText('New one').waitFor();
  assert.deepEqual(await chats.locator('strong').allTextContents(),['New one','Maria Holm','Someone','Ines']);
  // Join chat joins and opens it, with no second question; the row then offers to open it.
  await requests.getByRole('button',{name:'Join chat with Maria Holm'}).click();
  await page.waitForFunction(()=>window.__webagentOpenSession==='help/1');
  assert.deepEqual(await page.evaluate(()=>[fixture.joins,fixture.sent.at(-1).body]),[['/sessions/help%2F1/join'],{}]);
  await requests.getByRole('button',{name:'Open chat with Maria Holm'}).click();
  assert.equal(await page.evaluate(()=>fixture.joins.length),1,'opening does not join again');
  // A chat that closed meanwhile says so, and the list is read again.
  await page.evaluate(()=>{fixture.gone=true;window.__webagentOpenSession=null;fixture.list={requests:[],chats:[],next:null};});
  await chats.filter({hasText:'Someone'}).getByRole('button').click();
  await detail.getByText('This chat can\'t be joined any more.').waitFor();
  assert.equal(await chats.count(),0);assert.equal(await page.evaluate(()=>window.__webagentOpenSession),null);
  await page.evaluate(()=>{location.hash='';});
  await fits();await back();assert.equal(await state('chats').textContent(),'Nobody is waiting');

  // Operators read everyone's actions without being able to settle them.
  await open('actions');
  const action=detail.locator('.xl-task').first();await action.waitFor();
  assert.match(await action.textContent(),/User gone/);assert.equal(await detail.locator('.actions-btn').count(),0);
  await back();

  // A plan without visitors through a link: the switch cannot be turned on, visitors stay possible.
  await page.evaluate(async()=>{fixture.denied=true;fixture.agent.owner_limits.public_visitors=false;fixture.agent.member_access.share_link=false;await remount();});
  await until('people','1 person');await until('chats','Unavailable');
  await open('access');
  assert.equal(await detail.locator('input.conn-toggle').isDisabled(),true);
  assert.equal(await page.getByRole('radio',{name:/^Visitors/}).isDisabled(),false);
  assert.match(await detail.innerText(),/plan does not include visitors through a link/);await back();
  await open('chats');await detail.getByText('Help requests and chats unavailable: No access').waitFor();await back();

  // Without manage rights everything is shown and nothing can be changed.
  await page.evaluate(async()=>{fixture.agent.can_manage=false;await remount();});
  await open('access');assert.equal(await page.getByRole('radio',{name:/^Registered/}).isDisabled(),true);await back();
  await open('levels');assert.equal(await page.getByLabel('Member runs at once',{exact:true}).isDisabled(),true);assert.equal(await page.getByLabel('New level name').count(),0);await back();
  await open('privacy');assert.equal(await page.getByLabel('Conversation privacy',{exact:true}).isDisabled(),true);await back();

  // The built-in Designer has no choice to make.
  await page.evaluate(async()=>{fixture.agent.can_manage=true;fixture.agent.private=true;await remount();});
  assert.equal(await state('access').textContent(),'Private: only people you add');
  await open('access');assert.equal(await page.getByRole('radio').count(),0);assert.equal(await detail.locator('input.conn-toggle').count(),0);
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Members and access: groups with states, two choices, link and plan, Visitor fields greyed under Registered, own levels, limits, privacy, people, help requests, actions, read-only and private agents, phone and desktop.');
}finally{await browser?.close();await new Promise(r=>server.close(r));}
