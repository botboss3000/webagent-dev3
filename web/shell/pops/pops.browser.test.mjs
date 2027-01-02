// The pop-ups of the open app, the lists under the bell and the chat button, and answering in a
// card (web/shell/pops/), in the real styles, on a desktop and a phone.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const css=['web/shell/tokens.css','web/components/button/button.css','web/components/config-controls/config-controls.css','web/shell/shell.css','web/content/content.css','web/components/notice-stack/notice-stack.css','web/shell/pops/pops.css','web/components/popover/popover.css'];
const FIXTURE=`<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1">${css.map(f=>`<link rel="stylesheet" href="/${f}">`).join('')}<style>body{margin:0;overflow:auto;height:auto}#far{height:3000px}</style></head><body class="light-mode"><div id="host"></div><nav id="sidebar-pins"></nav><div data-chat-mount="desktop" data-session="open-chat" style="height:10px"></div><div id="far"></div></body></html>`;
const TYPES={'.js':'text/javascript','.css':'text/css','.json':'application/json'};
const server=http.createServer(async(req,res)=>{try{const pathname=new URL(req.url,'http://localhost').pathname;if(pathname==='/fixture'){res.setHeader('content-type','text/html');res.end(FIXTURE);return;}const file=path.resolve(root,'.'+pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',TYPES[path.extname(file)]||'text/plain');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
let browser;const errors=[];

async function setup(){
 const known=[['needs',true],['help',true],['failed',true],['finished',true],['resumed',true],['scheduled',true],['message',false],['announce',false],['model',false],['storage',false]].map(([id,agent])=>({id,agent,page:true,popup:true,phone:true}));
 const look={appearance:{theme:{base:{light:'#0f5c49',dark:'#0f5c49'},accent:{light:'#ffd9c7',dark:'#ffd9c7'},shape:{radius_px:18}}}};
 window.fx={asked:[],posts:[],fresh:{agents:100,notices:5,help:3,back:50,entries:[],app:[],asked:[]},session:{runs:[],components:[]},choices:{revision:1,types:{},agents:{},stay:{},sound:null,known,defaults:{stay:{answer:0,rest:8},sound:'chime'}},refuse:'',
  counts:{notices:[7],agents:3,help:0,alerts:false,messages:{count:0,newest:null},announcements:{count:0,newest:null},team:null}};
 const json=(value,status=200)=>new Response(JSON.stringify(value),{status,headers:{'content-type':'application/json'}});
 const real=window.fetch.bind(window);
 window.fetch=async(input,options={})=>{
  const url=String(input?.url||input).replace(location.origin,''),method=options.method||'GET';
  if(url.includes('chat-shell.json'))return json(look);
  if(!url.startsWith('/api/'))return url.startsWith('/config/')?json({}, 404):real(input,options);
  const at=url.replace('/api/v3','');
  if(method!=='GET'){fx.posts.push([at,JSON.parse(options.body||'{}')]);if(at==='/notifications/agents/later'&&fx.posts.at(-1)[1].id===fx.gone)return json({error:'No longer there'},404);if(at==='/notifications/agents/later')return json({remind_at:1766403600});if(fx.refuse){const error=fx.refuse;fx.refuse='';return json({error},409);}return json({});}
  if(at==='/auth/me')return json({csrf_token:'c'});
  if(at==='/notifications/counts')return json(fx.counts);
  if(at==='/notifications/choices'){if(fx.choicesFail){fx.choicesFail=false;return json({error:'Try later'},500);}return json(fx.choices);}
  if(at.startsWith('/notifications/fresh')){fx.asked.push(at);const answer=fx.fresh;fx.fresh={...answer,entries:[],app:[],asked:[]};return json(at.includes('?')?answer:fx.fresh);}
  if(at==='/notifications/agents')return json({entries:[{id:9,type:'finished',session_id:'s9',agent:{id:'a1',name:'Marlow'},title:'Colour chart',text:'Finished: done',severity:'info',created_at:1766400000,read_at:null}],next:null,unread:1});
  if(at==='/staff-requests')return json({requests:[{session_id:'s8',agent:{id:'a1',name:'Marlow'},person:'Maya',reason:null,requested_at:1766400000}],count:1});
  if(at==='/notices')return json({notices:[{id:7,kind:'storage_level',severity:'warning',message:'Storage is nearly full.',created_at:1766400000,read_at:null}],unread:1});
  if(at.startsWith('/sessions/'))return json(fx.session);
  return json({error:'Unexpected '+at},404);
 };
 (await import('/web/content/content.js')).mountContentHeader(document.getElementById('host'));
 (await import('/web/shell/notification-count.js')).startNotificationCount({user_id:'u1',csrf_token:'c'},()=>[{id:'a1',name:'Marlow',avatarColor:'#0f8a67',avatarImage:''}]);
}

try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of [false,true]){
  const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:800},isMobile:mobile,hasTouch:mobile});
  const page=await context.newPage();
  page.on('pageerror',e=>errors.push(e.message));
  const shot=async name=>process.env.SHOTS&&(await page.waitForTimeout(700),page.screenshot({path:`${process.env.SHOTS}/${name}-${mobile?'phone':'desktop'}.png`}));
  await page.clock.install();
  await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
  await page.evaluate(setup);
  const arrive=async(entries,app=[],asked=[])=>{const before=await page.evaluate(([entries,app,asked])=>{fx.fresh={...fx.fresh,agents:fx.fresh.agents+1,entries,app,asked};return fx.asked.length;},[entries,app,asked]);await page.clock.runFor(10000);await page.waitForFunction(n=>fx.asked.length>n,before);await page.waitForTimeout(150);await page.clock.runFor(400);};
  const entry=(id,type,more={})=>({id,type,session_id:'s'+id,agent:{id:'a1',name:'Marlow'},title:'Chat '+id,text:'Finished: cut '+id,severity:'info',created_at:1766400000,read_at:null,...more});
  const right=page.locator('.notice-stack[data-side="right"]'),left=page.locator('.notice-stack[data-side="left"]');
  const cards=page.locator('.notice-stack-card:not(.leaving)');
  const posts=()=>page.evaluate(()=>fx.posts.splice(0));
  const inView=()=>page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth&&[...document.querySelectorAll('.notice-stack-card:not(.leaving)')].every(c=>{const r=c.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth;}));
  await page.waitForFunction(()=>fx.asked.length===1&&document.getElementById('bell-button').dataset.unread);

  // The header: agents' number on the chat button, the app's on the bell.
  assert.deepEqual(await page.evaluate(()=>['chat-button','bell-button'].map(id=>document.getElementById(id).dataset.unread)),['3','1']);
  // The first look only takes the marks; the second asks from them.
  assert.equal(await cards.count(),0);await arrive([]);
  assert.match(await page.evaluate(()=>fx.asked[1]),/\?agents=100&notices=5&help=3&back=50$/);

  // An agent's card wears its look, at the right; the app's own stands at the left (a phone has one corner).
  await arrive([entry(1,'failed',{severity:'warning',text:'Stopped: no answer'})],[{id:8,kind:'model_inactive',model:'m1',severity:'warning',message:'Sonnet stopped working.',agents:[{id:'a1',name:'Marlow'}],agents_more:2,created_at:1,read_at:null}]);
  assert.equal(await cards.count(),2);assert.equal(await left.locator('.notice-stack-card').count(),mobile?0:1);
  assert.match(await page.locator('.notice-stack-card',{hasText:'Sonnet'}).textContent(),/Affects Marlow, 2 more\./);
  await page.waitForFunction(()=>getComputedStyle([...document.querySelectorAll('.notice-stack-card')].find(c=>c.textContent.includes('Chat 1'))).borderRadius==='18px');
  assert.equal(await inView(),true);await shot('two');
  // A newer word on the same model replaces the older one.
  await arrive([],[{id:9,kind:'model_recovered',model:'m1',severity:'info',message:'Sonnet works again.',agents:[],created_at:1,read_at:null}]);
  assert.equal(await cards.filter({hasText:'Sonnet'}).count(),1);assert.equal(await cards.filter({hasText:'works again'}).count(),1);
  // Their time passes while nobody points at them.
  await page.clock.runFor(9000);assert.equal(await cards.count(),0);

  // Nothing about the chat on screen; several alike share a card.
  await arrive([entry(2,'finished',{session_id:'open-chat'})]);assert.equal(await cards.count(),0);
  await arrive([entry(3,'finished'),entry(4,'finished')]);assert.equal(await cards.count(),1);
  assert.match(await cards.textContent(),/Finished 2 tasks.*Newest: Chat 4/);
  await cards.getByRole('button',{name:'Dismiss'}).click();await page.clock.runFor(400);assert.equal(await cards.count(),0);

  // A failed request loses nothing: the next look asks from the same marks.
  await page.evaluate(()=>{fx.choicesFail=true;});await arrive([entry(30,'needs')]);assert.equal(await cards.count(),0);
  await arrive([entry(30,'needs')]);assert.equal(await cards.count(),1);
  assert.equal(...await page.evaluate(()=>fx.asked.slice(-2)));
  // A card that just slid under the finger takes no press: the top one leaves, the other moves up.
  await arrive([entry(31,'finished',{session_id:'s31'})]);await page.clock.runFor(600);assert.equal(await cards.count(),2);
  const under=cards.filter({hasText:'Chat 30'}).getByRole('button',{name:'Dismiss'});
  await cards.filter({hasText:'Chat 31'}).getByRole('button',{name:'Dismiss'}).click();
  await under.evaluate(b=>b.dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true,detail:1})));await page.clock.runFor(100);assert.equal(await cards.count(),1);
  await page.clock.runFor(500);await under.click();await page.clock.runFor(400);assert.equal(await cards.count(),0);
  // Remind me later: put away for an hour; pressed again the choices go and the card stands as before.
  await arrive([entry(40,'finished')]);await posts();const clock=cards.getByRole('button',{name:'Remind me later'});
  await clock.click();assert.equal(await cards.getByRole('button',{name:/Tomorrow/}).count(),1);await shot('later');
  await clock.click();assert.equal(await cards.getByRole('button',{name:'In 1 hour'}).count(),0);
  await clock.click();await cards.getByRole('button',{name:'In 1 hour'}).click();await cards.getByText('Comes back').waitFor();
  assert.deepEqual((await posts())[0],['/notifications/agents/later',{id:40,minutes:60}]);await page.clock.runFor(2500);assert.equal(await cards.count(),0);
  // One of several that share a card is gone: the others still come back.
  await page.evaluate(()=>{fx.gone=41;fx.stay=fx.choices.stay;fx.choices.stay={rest:0};});await arrive([entry(41,'finished'),entry(42,'finished')]);await cards.getByText('Finished 2 tasks').waitFor();
  await clock.click();await cards.getByRole('button',{name:'In 1 hour'}).click();await cards.getByText('Comes back').waitFor();await page.clock.runFor(2500);assert.equal(await cards.count(),0);
  await page.evaluate(()=>{fx.choices.stay=fx.stay;});
  await page.evaluate(()=>{fx.choices.stay={rest:0};});
  // The app's own and a request for a person can be put away too, each by what the server knows it as.
  await arrive([],[{id:12,kind:'storage_level',severity:'warning',message:'Storage is nearly full.',created_at:1,read_at:null}]);await posts();
  await clock.click();await cards.getByRole('button',{name:'In 1 hour'}).click();await cards.getByText('Comes back').waitFor();
  assert.deepEqual((await posts())[0],['/notifications/agents/later',{notice:12,minutes:60}]);await page.clock.runFor(2500);
  await arrive([],[],[{session_id:'s8',agent:{id:'a1',name:'Marlow'},person:'Maya',reason:null,requested_at:4}]);await posts();
  await cards.getByRole('button',{name:'Join and reply'}).waitFor();await clock.click();await cards.getByRole('button',{name:'In 1 hour'}).click();await cards.getByText('Comes back').waitFor();
  assert.deepEqual((await posts())[0],['/notifications/agents/later',{chat:'s8',minutes:60}]);await page.clock.runFor(2500);assert.equal(await cards.count(),0);
  // What failed can be tried again, once: not while the chat waits, went on since, or is only read.
  const broke=id=>entry(id,'failed',{severity:'critical',text:'Failed: no answer'}),retry=cards.getByRole('button',{name:'Try again'});
  const ended={id:'r',status:'failed',created_at:1766399000};
  for(const [n,session] of [{runs:[{...ended,status:'paused'}]},{runs:[ended,{...ended,created_at:1766400500}]},{runs:[ended],can_send:false}].entries()){
   await page.evaluate(s=>{fx.session=s;},session);await arrive([broke(50+n)]);assert.equal(await cards.count(),1);assert.equal(await retry.count(),0);
   await cards.getByRole('button',{name:'Dismiss'}).click();await page.clock.runFor(400);
  }
  await page.evaluate(s=>{fx.session=s;},{runs:[ended]});await arrive([broke(55)]);await retry.waitFor();await shot('try-again');await posts();
  await retry.click();await cards.getByText('Sent: Try again').waitFor();await page.waitForFunction(()=>fx.posts.length>1);
  const tried=await posts();assert.deepEqual([tried[0][0],tried[0][1].text,tried[1]],['/sessions/s55/messages','Try again',['/notifications/agents/read',{id:55}]]);
  await page.clock.runFor(2500);assert.equal(await cards.count(),0);
  await page.evaluate(()=>{fx.choices.stay=fx.stay;});
  // A message waits on the page in quiet hours.
  assert.equal(await page.evaluate(async()=>{fx.choices.quiet_now=true;const said=await (await import('/web/shell/pops/pops.js')).popMessage({type:'message',title:'Hi',text:'x',href:'#/notifications/c'});fx.choices.quiet_now=false;return said;}),true);
  assert.equal(await cards.count(),0);
  // A row's own sound, for the app's types too; then the agent's, the type's and the app's.
  assert.deepEqual(await page.evaluate(async()=>{const {soundFor}=await import('/web/shell/pops/sound.js');const c={types:{message:{sound:'bell'},needs:{sound:'rise'}},agents:{a:{sound:'drop',types:{needs:{sound:'none'}}},b:{}},sound:null,defaults:{sound:'chime'}};
   return [soundFor(c,'message'),soundFor(c,'model'),soundFor(c,'needs','a'),soundFor(c,'failed','a'),soundFor(c,'needs','b'),soundFor(c,'failed','b')];}),['bell','chime','none','drop','rise','chime']);

  // An approval: its input stands on the card; a refused answer says why and can be given again.
  const needs=(id,more)=>entry(id,'needs',{severity:'warning',text:'Needs your approval: send email.',...more});
  await page.evaluate(()=>{fx.session={runs:[{id:'r',status:'waiting_approval',pending:{id:'ap1',name:'email_send',arguments:{to:'team@example.com'},can_decide:true}}]};});
  await arrive([needs(5)]);await cards.getByText('to: team@example.com').waitFor();await shot('approve');
  await page.clock.runFor(60000);assert.equal(await cards.count(),1,'what waits for an answer stays');
  await posts();await page.evaluate(()=>{fx.refuse='Already decided';});
  await cards.getByRole('button',{name:'Approve'}).click();await cards.getByText('Already decided').waitFor();
  await cards.getByRole('button',{name:'Approve'}).click();await cards.getByText('Approved').waitFor();
  const sent=await posts();assert.deepEqual(sent.slice(0,2).map(([at,b])=>[at,b.decision]),[['/approvals/ap1/decision','approve'],['/approvals/ap1/decision','approve']]);
  assert.equal(sent[0][1].client_request_id,sent[1][1].client_request_id);
  await page.clock.runFor(2500);assert.equal(await cards.count(),0);
  assert.deepEqual([...sent.slice(2),...await posts()],[['/notifications/agents/read',{id:5}]]);
  // All of what would be approved can be seen, also in wide letters, and an empty value is named.
  await page.evaluate(()=>{fx.session.runs[0].pending.arguments={subject:'',body:'\u5831'.repeat(190)};});
  await arrive([needs(35)]);const detail=cards.locator('.notice-pop-detail');await detail.waitFor();await cards.getByRole('button',{name:'Approve'}).waitFor();
  assert.match(await detail.textContent(),/^subject: \(empty\), body: /);
  assert.equal(await detail.evaluate(d=>d.scrollHeight<=d.clientHeight+1&&d.getBoundingClientRect().bottom<=d.closest('.notice-stack-card').getBoundingClientRect().bottom),true);
  await cards.getByRole('button',{name:'Dismiss'}).click();await page.clock.runFor(400);
  await page.evaluate(()=>{fx.session.runs[0].pending.arguments={to:'team@example.com'};});
  // One that must be read first has Deny, and the way to the chat.
  await page.evaluate(()=>{fx.session.runs[0].pending.guard={line:'Nobody asked for this'};});
  await arrive([needs(6)]);await cards.getByRole('button',{name:'See it in the chat'}).waitFor();
  assert.equal(await cards.getByRole('button',{name:'Approve'}).count(),0);assert.equal(await cards.getByRole('button',{name:'Deny'}).count(),1);
  await cards.getByRole('button',{name:'Dismiss'}).click();await page.clock.runFor(400);

  // A question: its choices, or words of one's own. Escape puts the field away.
  await page.evaluate(()=>{fx.session={runs:[{id:'r',status:'completed'}],components:[{revision:2,component:{id:'c1',type:'choice',authority:'user_reply',data:{prompt:'Which day?',options:[{id:'t',label:'Tuesday'},{id:'f',label:'Friday'}]}}}]};});
  await arrive([needs(7)]);await posts();await cards.getByRole('button',{name:'Friday'}).click();await cards.getByText('Sent: Friday').waitFor();
  const [at,answer]=(await posts())[0];assert.equal(at,'/sessions/s7/components/c1/answer');assert.deepEqual([answer.answer,answer.revision],[{option_id:'f'},2]);
  await page.clock.runFor(2500);
  await page.evaluate(()=>{fx.session={runs:[{id:'r',status:'completed'}],components:[]};});
  await arrive([needs(9)],[],[{session_id:'s8',agent:{id:'a1',name:'Marlow'},person:'Maya',reason:'A refund',requested_at:4}]);
  assert.match(await cards.first().textContent(),/Maya asks for a person.*A refund/);
  const question=cards.filter({hasText:'Chat 9'});await question.getByRole('button',{name:'Reply',exact:true}).click();
  await question.getByRole('textbox').press('Escape');await question.getByRole('button',{name:'Reply',exact:true}).click();
  await arrive([needs(10,{session_id:'s9'})]);assert.equal(await question.getByRole('textbox').count(),1,'a field in use is not pulled away');
  await posts();await question.getByRole('textbox').fill('Friday at 3');await question.getByRole('button',{name:'Send',exact:true}).click();await question.getByText('Sent: Friday at 3').waitFor();
  assert.deepEqual((await posts())[0].slice(0,1),['/sessions/s9/messages']);
  await page.clock.runFor(2500);
  await cards.getByRole('button',{name:'Join and reply'}).click();await cards.getByRole('textbox').fill('Hi');await cards.getByRole('button',{name:'Send',exact:true}).click();await cards.getByText('Sent: Hi').waitFor();
  assert.deepEqual((await posts()).slice(0,2).map(([at])=>at),['/sessions/s8/join','/sessions/s8/messages']);
  await page.clock.runFor(2500);assert.equal(await cards.count(),0);

  // More than three: a stack, its arrows, and everything away at once. The gap between two cards
  // belongs to the cards: turning the wheel there does not move the page.
  await arrive([1,2,3,4,5].map(n=>entry(20+n,'failed',{type:'needs',session_id:'m'+n})).map(one=>({...one,text:'Asks you: '+one.id})));
  await page.clock.runFor(600);assert.equal(await cards.count(),5);
  assert.equal(await right.locator('.notice-stack-card:not(.behind)').count(),3);await shot('stack');
  assert.equal(await inView(),true);
  await right.getByRole('button',{name:'Show older notifications'}).click();await page.clock.runFor(600);
  assert.equal(await right.locator('.notice-stack-card.behind',{hasText:'Chat 25'}).count(),1);await shot('stack-down');
  const gap=await page.evaluate(()=>{const [a,b]=[...document.querySelectorAll('.notice-stack-card:not(.behind)')].map(c=>c.getBoundingClientRect()).sort((x,y)=>x.top-y.top);return{x:a.left+60,y:(a.bottom+b.top)/2};});
  if(!mobile){await page.mouse.move(gap.x,gap.y);await page.mouse.wheel(0,200);await page.waitForTimeout(100);assert.equal(await page.evaluate(()=>scrollY),0);await page.clock.runFor(600);}
  // Sideways dismisses.
  const first=right.locator('.notice-stack-card:not(.behind)').first();const box=await first.boundingBox();
  await page.mouse.move(box.x+80,box.y+20);await page.mouse.down();await page.mouse.move(box.x+120,box.y+22);await page.mouse.move(box.x+260,box.y+24);await page.mouse.up();
  await page.clock.runFor(600);assert.equal(await cards.count(),4);
  await right.getByRole('button',{name:'Close all'}).click();await page.clock.runFor(600);assert.equal(await cards.count(),0);

  // The chat button: a click is the chat's; held or right-clicked it lists what the agents did.
  await page.evaluate(()=>{window.toggles=0;document.addEventListener('shell:chat',()=>{window.toggles+=1;});});
  const chat=page.locator('#chat-button'),bell=page.locator('#bell-button'),list=page.locator('.notice-corner');
  await chat.click();assert.equal(await page.evaluate(()=>toggles),1);assert.equal(await list.count(),0);
  const spot=await chat.boundingBox();await page.mouse.move(spot.x+10,spot.y+10);await page.mouse.down();await page.clock.runFor(600);await page.mouse.up();
  await list.getByText('Colour chart').waitFor();assert.equal(await page.evaluate(()=>toggles),1);assert.equal(await list.locator('h2').textContent(),'Agent Notifications');
  await page.clock.runFor(400);await shot('agents-list');await page.keyboard.press('Escape');await page.clock.runFor(600);
  await bell.click();await list.getByText('Storage is nearly full.').waitFor();await page.clock.runFor(400);await shot('app-list');
  assert.equal(await page.evaluate(()=>{const r=document.querySelector('.notice-corner-pop').getBoundingClientRect();return r.left>=0&&r.right<=innerWidth;}),true);
  await posts();await list.getByRole('button',{name:'Mark all read'}).click();await page.waitForFunction(()=>fx.posts.length);assert.deepEqual(await posts(),[['/notices/read',{}]]);
  await context.close();
 }
 assert.deepEqual(errors,[]);
 console.log('pop-ups fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
