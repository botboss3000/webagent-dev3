// The Members & Access page: Access & Limits, Help & Chats, People and, for the owner,
// the Guest Archive, as cards. Setting edits wait for the save pill and go out as one save per kind,
// also when the agent changed in another tab; the Visitor level is refused under Registered; people,
// help requests and archived chats; the built-in private agent. Phone and desktop, dark and light.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','shared-assets/shell/app.css','components/card/card.css','components/grid/grid.css','components/list/list.css',
 'components/button/button.css','components/config-controls/config-controls.css','components/config-rows/config-rows.css','components/models/save-indicator.css','components/save-pill/save-pill.css',
 'components/confirm-dialog/confirm-dialog.css','components/data-table/data-table.css','components/popover/popover.css','pages/shared/agents.css','pages/shared/settings-look/settings-look.css','pages/shared/settings-look/records.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;

async function mount({owned=false,isPrivate=false,accounts=null,named=null}={}){
 const {renderMembers}=await import('/web/pages/agent/members/page.js');
 const level=(id,name,more={})=>({id,name,revision:1,...more});
 const agent={id:'one',short_name:'basil',revision:3,private:isPrivate,can_manage:true,owner_limits:{agent_users:50,agent_users_at_once:3,visitor_daily_turns:30},
  member_access:{visitor_access:false,share_link:false,conversation_privacy:'operator_reviewable'},
  capability_levels:{revision:1,order:['operator','member','visitor'],levels:{operator:level('operator','Operator'),member:level('member','Member',{daily_turns:20}),visitor:level('visitor','Visitor',{daily_turns:50})}}};
 const embed={revision:5,config:{enabled:true,allowed_origins:['https://example.com'],new_guests_per_day:25}};
 const now=Math.floor(Date.now()/1000),chat=(session_id,person,days,more={})=>({session_id,person,started_at:now-days*86400,last_active_at:now-3600*days,in_chat:false,request:null,...more});
 const asked={id:'r1',status:'pending',requested_at:now-300,reason:'<b>Refund</b> over the limit'};
 window.fixture={agent,embed,sent:[],joins:[],elsewhere:false,list:{requests:[chat('help/1','Maria Holm',2,{request:asked})],chats:[chat('help/1','Maria Holm',2,{request:asked}),chat('c2','Tom',3)],next:null}};
 const refuse=()=>{throw Object.assign(Error('changed elsewhere'),{status:409});};
 const request=async(url,method='GET',sent)=>{
  const body=sent&&JSON.parse(JSON.stringify(sent));
  if(method!=='GET')fixture.sent.push({url,body:structuredClone(body)});
  if(url==='/models/agents/one/identity'){
   if(method==='PUT'){
    // Another tab saved first: the page rereads and sends again on the new revision.
    if(fixture.elsewhere){fixture.elsewhere=false;agent.revision++;refuse();}
    if(body.revision!==agent.revision)refuse();agent.member_access=structuredClone(body.member_access);agent.revision++;}
   return {...structuredClone(agent),visitor_messages:{paying:false,now:30},new_guests:agent.member_access.visitor_access?{per_day:10,plan_limit:10,own_limit:25,last_24_hours:4,retention_days:30,archive_days:60}:null};
  }
  if(url==='/agents/one/embed'){if(method==='PUT'){if(body.expected_revision!==embed.revision)refuse();embed.config=structuredClone(body.config);embed.revision++;}return structuredClone(embed);}
  if(url==='/agents/one/capability-ladder'){if(body.expected_revision!==agent.capability_levels.revision)refuse();agent.capability_levels={...structuredClone(body.ladder),revision:body.expected_revision+1};return {capability_levels:agent.capability_levels};}
  if(url==='/agents/one/members')return {costs:true,capability_levels:structuredClone(agent.capability_levels),owner_id:'owner',members:[
   ...(named?[{user_id:'named',username:'client-1',display_name:named,capability_level_id:'member',relationship:'caller',access_origin:'explicit',revision:1}]:[]),
   {user_id:'owner',username:'owner',capability_level_id:'operator',relationship:'owner'},{user_id:'ann',username:'ann',capability_level_id:'member',relationship:'caller',access_origin:'explicit',revision:4,session_count:2,
    usage:{input_tokens:12000,output_tokens:500,compute_ms:900,cost_micros:2500000,messages:{day:12,week:30,month:41}}},
   {user_id:'gone',username:'gone',capability_level_id:'visitor',relationship:'caller',access_origin:'none'},
   {user_id:'lost-id',capability_level_id:'operator',agent_operator:true,relationship:'caller',access_origin:'none',account_status:'unreadable',revision:2}]};
  if(url==='/agents/one/shared-sessions')return structuredClone(fixture.list);
  if(url.endsWith('/join')&&method==='POST'){fixture.joins.push(url);return {joined:true};}
  if(url.startsWith('/guest-archives?'))return {keep_days:60,used_bytes:2048,space_bytes:1048576,archives:[{id:'g1',guest:'Guest 7',title:'Opening hours',messages:2,last_at:now-86400,bytes:2048,delete_after:now+86400*30}]};
  if(url.startsWith('/guest-archives/g1'))return {messages:[{role:'user',at:now-90000,text:'<img src=x onerror=alert(1)>Are you open?'},{role:'assistant',at:now-89990,text:'Yes, until six.'}],total:2,omitted:0};
  if(url==='/models/agents/one/accounts'){
   if(!accounts)throw Object.assign(Error('denied'),{status:403});
   if(method==='PUT'){
    if(fixture.accountsMoved){fixture.accountsMoved=false;accounts.revision++;accounts.who.people++;throw Object.assign(Error('Agent changed; reload and try again'),{status:409});}
    if(body.expected_revision!==accounts.revision)refuse();
    accounts.accounts=body.accounts==='own'?'own':'app';accounts.revision++;return {accounts:accounts.accounts,revision:accounts.revision};}
   return structuredClone(accounts);}
  throw Error('Unscoped route '+url);
 };
 window.__webagentOpenSession=()=>{};
 await renderMembers(document.querySelector('#host'),request,{agentId:'one',owned});
}

try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const where=touch?'phone':'desktop';
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  if(touch)await page.evaluate(()=>document.body.classList.add('light-mode'));
  await page.evaluate(mount,{owned:true});
  const fits=async()=>assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,where+': nothing spills sideways');
  const card=title=>page.locator('section.card').filter({has:page.getByRole('heading',{name:title,exact:true})});
  const sent=()=>page.evaluate(()=>fixture.sent);
  const save=async()=>{await page.locator('.save-pill-save').click();};

  // The cards, in order, under the page title.
  assert.equal(await page.locator('.look-title').textContent(),'Members & Access');
  assert.deepEqual(await page.locator('section.card > .card-title').allTextContents(),['Access & Limits','Help & Chats','People','Guest Archive']);
  await card('People').getByText('2 people. Everyone else with an account is a Member.').waitFor();
  await card('Help & Chats').getByText('1 person is waiting for help. Everyone in a chat sees when you join.').waitFor();
  await fits();

  // Registered: no link row, and the Visitor level says why it can't be set up.
  assert.equal(await card('Access & Limits').getByText('Share a',{exact:false}).isVisible(),false);
  await card('Access & Limits').getByText('Visitors can’t use this agent. To set up the Visitor level, change who can use this agent to Visitors.').waitFor();
  assert.equal(await card('Access & Limits').getByText('20 messages a day').count(),1,'a level row shows its limits');

  // Visitors: the edit waits, the link and the Visitor level appear, Save sends it once even after another tab saved.
  await card('Access & Limits').getByLabel('Who can use this agent').selectOption('visitors');
  assert.deepEqual(await sent(),[],'nothing is sent before Save');
  await card('Access & Limits').getByText('Share a',{exact:false}).first().waitFor();
  await card('Access & Limits').getByText('New guests per day').waitFor();
  await page.locator('.save-pill.has-changes').waitFor();
  await page.evaluate(()=>{fixture.elsewhere=true;});
  await save();
  await page.waitForFunction(()=>fixture.agent.member_access.visitor_access===true);
  await page.locator('.save-pill.has-changes').waitFor({state:'detached'});
  const puts=(await sent()).filter(one=>one.url==='/models/agents/one/identity');
  assert.equal(puts.at(-1).body.member_access.visitor_access,true);
  await card('Access & Limits').getByText('4 in the last 24 hours, up to 10 a day, the plan’s limit.').waitFor();

  // A level's limit: opened, edited, saved into the ladder.
  await card('Access & Limits').getByRole('button',{name:/^Member/}).click();
  const daily=page.getByLabel('Member messages per 24 hours',{exact:true});
  await daily.fill('12');await daily.press('Enter');
  await page.locator('.save-pill.has-changes').waitFor();
  await save();
  await page.waitForFunction(()=>fixture.agent.capability_levels.levels.member.daily_turns===12);
  await card('Access & Limits').getByText('12 messages a day').waitFor();

  // Conversation privacy is a draft edit too.
  await card('Help & Chats').getByLabel('Conversation privacy').selectOption('private');
  await card('Help & Chats').getByText('Operators can open a new chat only when its owner asks for help.').waitFor();
  await save();
  await page.waitForFunction(()=>fixture.agent.member_access.conversation_privacy==='private');

  // A help request: joined, then opened; the reason is plain text.
  const join=card('Help & Chats').getByRole('button',{name:'Join chat with Maria Holm'});
  assert.match(await card('Help & Chats').innerText(),/<b>Refund<\/b>/);
  await join.click();
  await page.waitForFunction(()=>fixture.joins.length===1);

  // People: inactive people show on request; a person opens to their level.
  await card('People').getByRole('button',{name:'Show inactive (2)'}).click();
  await card('People').getByText('gone',{exact:true}).waitFor();
  // An account whose record cannot be read opens to one sentence and no control.
  const lost=card('People').locator('.datatable-row').filter({hasText:'lost-id'});
  await lost.getByText('Unreadable').waitFor();
  await card('People').getByRole('button',{name:'lost-id',exact:true}).click();
  await card('People').getByText('The record of this account is damaged.').waitFor();
  assert.equal(await card('People').getByRole('button',{name:/^(Block|Remove|Unblock)$/}).count(),0);
  await fits();
  await card('People').getByRole('button',{name:'lost-id',exact:true}).click();
  const ann=card('People').locator('.datatable-row').filter({hasText:/^\s*ann/});
  assert.deepEqual((await ann.locator('.datatable-cell').allTextContents()).slice(0,7),['ann','Member','41','12 of 12 a day','13K','$2.50','2'],'what a person used, and the limit they reached');
  assert.equal(await ann.locator('.member-alert').count(),1);
  await card('People').getByRole('button',{name:'ann',exact:true}).click();
  await card('People').getByRole('button',{name:'Block'}).waitFor();

  // The Guest Archive: guest text is never HTML.
  assert.deepEqual((await card('Guest Archive').locator('.datatable-row').nth(1).locator('.datatable-cell').allTextContents()).slice(0,3),['Opening hours','Guest 7','2']);
  await card('Guest Archive').getByRole('button',{name:'Opening hours',exact:true}).click();
  await card('Guest Archive').getByText('Yes, until six.').waitFor();
  assert.equal(await page.locator('.archive-text img').count(),0);
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'members-'+where+'.png'),fullPage:true});

  // Someone else's agent: no archive. The built-in private agent: no choice, no link.
  await page.evaluate(()=>{document.querySelector('#host').replaceChildren();document.querySelectorAll('.save-pill').forEach(n=>n.remove());});
  await page.evaluate(mount,{isPrivate:true});
  await card('Access & Limits').getByText('This agent is private: only people added below can use it.').waitFor();
  assert.equal(await card('Guest Archive').count(),0);
  assert.equal(await page.getByLabel('Who can use this agent').count(),0);
  await fits();

  // The agent's own accounts: what it means, a refusal that is read again, the change, and back.
  const again=async(accounts,named=null)=>{await page.evaluate(()=>{document.querySelector('#host').replaceChildren();document.querySelectorAll('.save-pill').forEach(n=>n.remove());});await page.evaluate(mount,{owned:true,accounts,named});};
  assert.equal(await card('Accounts').count(),0,'no card where nothing can be changed');
  await again({accounts:'app',can_change:true,revision:3,who:{people:4,guests:1,unreadable:1,stay:[{username:'owner'},{username:'<b>ann</b>'}]}});
  const accounts=card('Accounts');
  await accounts.getByText('As of now, 4 people and 1 guest lose access at once.').waitFor();
  await accounts.getByText('These people keep access: owner, <b>ann</b>. So do administrators.').waitFor();
  await accounts.getByText('1 account can’t be read',{exact:false}).waitFor();
  await fits();
  if(process.env.SHOTS)await accounts.screenshot({path:path.join(process.env.SHOTS,'accounts-'+where+'.png')});
  const give=accounts.getByRole('button',{name:'Give this agent its own accounts'});
  const approve=name=>page.getByRole('dialog').getByRole('button',{name,exact:true});
  await page.evaluate(()=>{fixture.accountsMoved=true;});
  await give.click();await approve('Give it its own accounts').click();
  await accounts.getByText('Agent changed; reload and try again').waitFor();
  await accounts.getByText('As of now, 5 people and 1 guest lose access at once.').waitFor();
  await give.click();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'accounts-confirm-'+where+'.png')});
  await approve('Give it its own accounts').click();
  await accounts.getByText('This agent has its own accounts. People sign up for this agent only.').waitFor();
  assert.deepEqual((await sent()).map(one=>one.body),[{expected_revision:3,accounts:'own'},{expected_revision:4,accounts:'own'}]);
  await accounts.getByRole('button',{name:'Use the app’s accounts again'}).click();await approve('Use the app’s accounts').click();
  await accounts.getByText('People use their account of this app for this agent. If you give it its own accounts:').waitFor();
  await again({accounts:'own',can_change:false,revision:9});
  await accounts.getByText('It keeps them, because somebody, or a guest, already has one.',{exact:false}).waitFor();
  assert.equal(await accounts.getByRole('button').count(),0);
  await fits();
  // A name that a client's website sent is text wherever it stands, and turns nothing around.
  const named='<b>@x</b><img src=x onerror="window.ran=1"><script>window.ran=1</script>\u202Egnp.exe';
  await again(null,named);
  const shown=card('People').getByRole('button',{name:'<b>@x</b>'});
  await shown.waitFor();
  assert.ok((await shown.textContent()).includes(named.slice(0,20)));
  await shown.click();await card('People').getByText('client-1',{exact:false}).waitFor();
  assert.deepEqual(await page.evaluate(()=>[window.ran,document.querySelectorAll('#host script,#host img,#host .datatable b').length]),[undefined,0]);
  await fits();
  assert.deepEqual(errors,[],where);
  await context.close();
 }
 console.log('Members & Access: cards in order, draft edits with one Save per kind and a conflict reread, Visitor refusal, levels, privacy, help requests, the tables of people and of archived chats, private agent, phone and desktop.');
}finally{await browser?.close();server.close();}
