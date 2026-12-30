// Browser fixture: the Chat designer's message box by the click against stubbed answers in the shapes the server returns
// (POST /designer/sessions, POST /sessions/{id}/messages, GET /sessions/{id}?tail=1 with designer_proposal,
// POST /runs/{id}/cancel). At phone and desktop width: clicking makes no session, the first Send makes one,
// the element locks while the Designer works, the result line names the changed parts, Undo takes back exactly
// that request, chips run as new requests, Stop unlocks at once and ignores the late result, a late
// result after an edit waits behind Apply, and a removed button is named.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../../..',import.meta.url).pathname);
// The server's own example answers (its test the_examples_are_what_the_routes_answer checks them against the routes).
const ANSWERS=JSON.parse(await fs.readFile(path.join(root,'web/pages/agent/identity/chat-designer/designer-answers.json'),'utf8'));
const sorted=o=>Object.keys(o).sort();
const OVER_LIMIT=ANSWERS.refusals.over_limit.message_starts+'Member allows 30 messages per 24 hours with this agent. Try again later.';
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','components/config-rows/config-rows.css','chat/chat.css','chat/header/header.css','chat/composer/composer.css'];
// What the message box is built from: the chat's own footer settings, as the server answers them for one layout.
const FOOTER={components:{},idle:{rows:{1:{left:[],center:['input'],right:['send']}}},primary:{rows:{1:{left:[],center:['input'],right:[]},2:{left:[],center:[],right:['stop','send']}}},
 controls:{input:{label:'Message',rows:1,placeholder:'Send a message',enter_behavior:'auto',padding_top_px:8,padding_right_px:12,padding_bottom_px:4,padding_left_px:12,primary:{min_lines:1,max_lines:6}},send:{},stop:{}}};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  if(u==='/config/web/looks.json'){res.setHeader('content-type','application/json');res.end('{"looks":[]}');return;}
  if(u==='/config/web/chat/chat-footer.json'){res.setHeader('content-type','application/json');res.end(JSON.stringify(FOOTER));return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 // Side by side: one after the other took up to the page test file's 240 s limit (12-26).
 await Promise.all([true,false].map(async touch=>{
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,reducedMotion:'reduce',viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async(ANSWERS)=>{
   window.ANSWERS=ANSWERS;
   const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js');
   const {renderChatDesigner}=await import('/web/pages/agent/identity/chat-designer/designer.js');
   // The cases up to the matcher's own test the Designer path: the settings matcher answers for no element there.
   window.matcher=await import('/web/pages/agent/identity/chat-designer/designer-matcher.js');
   window.matcherElements=[...matcher.MATCHER_ELEMENTS];matcher.MATCHER_ELEMENTS.clear();
   const layers=v=>Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,structuredClone(v)]));
   const base={'bubble.user':{user:{surface:{fill:'tint_strong',radius_px:18}}},composer:{surface:{style:'flat'},idle:{rows:{'2':{left:['chat-options'],center:['input'],right:['attach','send']}}}},
    header:{rows:[{left:[],center:[],right:['session-title']},{left:[],center:[],right:[]},{left:[],center:[],right:[]}]}};
   const merge=(t,p)=>{if(p===undefined)return t;if(p===null||typeof p!=='object'||Array.isArray(p))return p;const out={...(t&&typeof t==='object'&&!Array.isArray(t)?t:{})};for(const [k,v] of Object.entries(p)){if(v===null)delete out[k];else out[k]=merge(out[k],v);}return out;};
   // The server's side: one hidden session per element, one run per message, a proposal per run once released.
   const state={web:{revision:2,overlay:{}},calls:[],sessions:0,runs:0,proposals:{},status:{},errors:{},pauses:{},resumes:{},joined:0,hold:false};
   window.stub=state;
   const webView=()=>structuredClone({overlay:state.web.overlay,revision:state.web.revision,warnings:[],
    inherited:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,layers(t)])),styles:{}},
    effective:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,merge(merge(t,state.web.overlay[n]?.common),l==='common'?undefined:state.web.overlay[n]?.[l])]))])),styles:{}}});
   // Releases run `rid`'s proposal, shaped as module_state designer:{sid} projects it into the snapshot.
   window.propose=(rid,patch,summary,chips=[],removes=[])=>{const sid=state.runOf[rid];
    state.proposals[sid]={proposal_id:'p-'+rid,request_id:rid,element:state.elementOf[sid],actor_id:'u1',target_agent:'one',session_id:sid,
     patch,summary,chips,removes,created_at:1,expires_at:2e9};
    // As on the server, the run is still finishing when its proposal is out; `stub.hold` keeps it going.
    setTimeout(()=>{if(!state.hold&&state.status[rid]==='running')state.status[rid]='completed';},300);
    const want=Object.keys(ANSWERS.proposal).sort().join(),have=Object.keys(state.proposals[sid]).sort().join();
    if(want!==have)throw Error('the fixture proposal differs from the server\'s: '+have+' vs '+want);};
   state.runOf={};state.elementOf={};state.reviews={};
   // The review's verdict on a held message; an accepted one starts its run under the review's id.
   window.verdict=(rid,status)=>{const r=state.reviews[rid];if(r.status==='cancelled')return;r.status=status;
    if(status==='acceptable'){state.runOf[rid]=r.sid;state.status[rid]='running';}};
   const request=async(url,method='GET',body)=>{
    await new Promise(r=>setTimeout(r,10));
    state.calls.push({url,method,body:structuredClone(body)});
    // The person leaves while this request is under way: it still answers, after the page is gone.
    if(state.leaveOn&&new RegExp(state.leaveOn.url).test(url)&&method===state.leaveOn.method){state.leaveOn=null;window.leavePage();}
    // A refusal the next matching call answers with, worded as the server words it.
    if(state.gone&&(url==='/sessions/'+state.gone+'?tail=1'||url==='/sessions/'+state.gone+'/messages'))
     throw Object.assign(Error(state.goneAnswer.message),{status:state.goneAnswer.status});
    // `stub.stall` never answers one matching call, as a server that stopped answering.
    if(state.stall&&new RegExp(state.stall.url).test(url)&&method===state.stall.method){state.stall=null;return new Promise(()=>{});}
    // `stub.slow` answers one matching call after `ms`, as a slow server.
    if(state.slow&&new RegExp(state.slow.url).test(url)&&method===state.slow.method){const ms=state.slow.ms;state.slow=null;await new Promise(r=>setTimeout(r,ms));}
    if(state.fail&&new RegExp(state.fail.url).test(url)&&method===state.fail.method){const f=state.fail;state.fail=null;throw Object.assign(Error(f.message),{status:f.status});}
    if(url.endsWith('/chat-config/web')){
     if(method==='GET')return webView();
     state.web.overlay=merge(state.web.overlay,body.patch);state.web.revision++;return webView();
    }
    if(url==='/designer/sessions'&&method==='POST'){const id='d'+(++state.sessions);state.elementOf[id]=body.element;
     state.made={id,agent_id:'designer',target_agent:body.target_agent,element:body.element};return state.made;}
    let m=url.match(/^\/sessions\/([^/?]+)\/messages$/);
    if(m&&method==='POST'&&Object.entries(state.runOf).some(([id,s])=>s===m[1]&&state.status[id]==='running')){
     // As the server does: a message while a run still works joins that run's queue, and nothing answers it.
     state.joined++;return {run_id:null,delivery_state:'queued',message:{role:'user'}};}
    if(m&&method==='POST'&&state.queueNext){
     // Accepted behind other work: the run starts a little later, with no run_id in the answer.
     state.queueNext=false;const rid='r'+(++state.runs);const sid=m[1];
     setTimeout(()=>{state.runOf[rid]=sid;state.status[rid]='running';},400);
     return {run_id:null,delivery_state:'queued',message:{role:'user'}};}
    if(m&&method==='POST'&&state.reviewNext){
     // Held by the agent's message review: no run yet; once accepted the run takes the review's id (message_admission.rs).
     state.reviewNext=false;const rid='r'+(++state.runs);state.reviews[rid]={sid:m[1],status:'pending_review'};
     return {run_id:null,review_id:rid,admission:{review_id:rid,gate:'incoming_message',status:'pending_review',run_id:null},message:{role:'user'}};}
    if(m&&method==='POST'){const rid='r'+(++state.runs);state.runOf[rid]=m[1];state.status[rid]='running';return {run_id:rid,message:{role:'user'}};}
    m=url.match(/^\/sessions\/([^/?]+)\?tail=1$/);
    if(m){const during=state.during;state.during=null;during?.();const sid=m[1];const runs=Object.entries(state.runOf).filter(([,s])=>s===sid).map(([id])=>({id,status:state.status[id],error:state.errors[id],component_pause:state.pauses[id]??null,resumes:state.resumes?.[id]===true}));
     // As the server sends it: the key only when a fresh proposal exists.
     const messages=Object.entries(state.reviews).filter(([,r])=>r.sid===sid).map(([id,r])=>({role:'user',
      admission:{review_id:id,gate:'incoming_message',status:r.status,verdict:null,error:null,usage:null,run_id:r.status==='acceptable'?id:null}}));
     const snap={id:sid,runs,messages};if(state.proposals[sid])snap.designer_proposal=state.proposals[sid];return snap;}
    m=url.match(/^\/runs\/([^/]+)\/cancel$/);
    // As the server does: a cancel of a held message's id withdraws the review, so no verdict starts its run.
    if(m&&method==='POST'&&state.reviews[m[1]]&&!state.runOf[m[1]]){state.reviews[m[1]].status='cancelled';return {status:'cancelled',review_id:m[1]};}
    if(m&&method==='POST'){state.status[m[1]]='cancelled';return {status:'cancelled'};}
    throw Object.assign(Error('Unscoped route '+url),{status:404});
   };
   const host=document.querySelector('#host');
   const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-designer',hint:'Chat designer',icon:''}]});
   // GET /designer's answer: a Designer is chosen; the unlock is 1 s here (tests may lengthen it).
   // The server's answer, with a 1 s lock so the test runs quickly.
   state.designer={...ANSWERS.status,unlock_seconds:1};
   renderChatDesigner(register.stage,request,{agentId:'one',canManage:true,designer:Promise.resolve(state.designer)});
   window.leavePage=()=>{for(const item of document.querySelectorAll('[data-chat-designer],.cd-pop,.cd-composer'))item.remove();
    dispatchEvent(new PageTransitionEvent('pagehide'));};
   window.renderAgain=designer=>{const again=document.createElement('main');again.id='again';document.body.append(again);
    const list=createSubpageList(again,{label:'Identity settings',categories:[{id:'chat-designer',hint:'Chat designer',icon:''}]});
    renderChatDesigner(list.stage,request,{agentId:'two',canManage:true,designer});list.present();list.open('chat-designer');};
   register.present();register.open('chat-designer');
  },ANSWERS);
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  const until=async(check,message)=>{const end=Date.now()+8000;let last;
   for(;;){try{last=await check();if(last)return last;}catch(error){last=error;}
    if(Date.now()>end)assert.fail((message||'condition')+' never held: '+(last instanceof Error?last.message:JSON.stringify(last)));await wait(25);}};
  const idle=()=>page.locator('.cd-device:not([aria-busy])').waitFor({state:'attached'});
  const pop=page.locator('.cd-pop');
  // The message box by the click, with the answer and its chips above it.
  const ask=page.locator('.cd-composer:not([hidden])');
  const parts=page.locator('.cd-part-select');
  const shut=()=>until(async()=>await parts.inputValue()===''&&await ask.count()===0,'nothing is picked');
  // A phone's options start closed; the handle opens them.
  const unfold=async()=>{if(touch&&await pop.getAttribute('data-snap')==='folded'){await pop.locator('.cd-grip').click();await until(async()=>await pop.getAttribute('data-snap')==='low','the options open');}};
  // The save pill while it holds unsaved changes.
  const shelf=page.locator('.save-pill.has-changes:not([hidden])');
  const resetAll=async()=>{await shelf.locator('.save-pill-more').click();const reset=page.locator('.popover.is-open .save-pill-reset');await reset.click();await reset.click();};
  const calls=(pattern,method='POST')=>page.evaluate(([p,m])=>stub.calls.filter(c=>c.method===m&&new RegExp(p).test(c.url)).length,[pattern,method]);
  const openPart=async title=>{await idle();const value=await page.locator('.cd-part-select option',{hasText:title}).first().getAttribute('value');
   await parts.selectOption(value);await until(async()=>await pop.getAttribute('data-part')===value.split('|')[0],title+' is picked');};
  const field=()=>ask.locator('.composer-input');
  const stop=()=>ask.getByRole('button',{name:'Stop this change'});
  const free=()=>until(async()=>await ask.locator('.cd-ask-composer:not(.session-live) .composer-btn-send').isEnabled(),'the message box is free');
  const lastRun=()=>page.evaluate(()=>'r'+stub.runs);
  const sendText=async(text,{started=true}={})=>{const before=await page.evaluate(()=>stub.runs);await field().fill(text);await ask.locator('.composer-btn-send').click();
   if(started)await until(()=>page.evaluate(n=>stub.runs>n,before),'the request reached the server');};

  await page.waitForSelector('.cd-host .bubble-user',{timeout:15000});
  // Clicking around makes no session.
  await openPart('Your messages');
  await field().waitFor();
  await openPart('Message box');
  await openPart('Your messages');
  assert.equal(await calls('^/designer/sessions$'),0,'opening parts makes no session');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');

  if(touch){
   await unfold();
   // Opened to the top, the options leave the message box in view above them.
   await pop.locator('.cd-grip').click();await until(async()=>await pop.getAttribute('data-snap')==='tall','the options at their tallest');
   await until(async()=>(await page.locator('.cd-composer').boundingBox()).y>=0,'the message box in view above them');
   await pop.locator('.cd-grip').click();await until(async()=>await pop.getAttribute('data-snap')==='low','the options low again');
  }

  // The first Send makes the hidden session for this element, with its component name, and locks the element.
  await sendText('Squarer corners please');
  await until(()=>calls('^/sessions/d1/messages$'),'the message is sent');
  const first=await page.evaluate(()=>stub.calls.find(c=>c.url==='/designer/sessions'));
  assert.deepEqual(first.body,{target_agent:'one',element:'bubble.user'});
  // The fixture answers in the server's shapes (designer-answers.json).
  const madeShape=await page.evaluate(()=>stub.made);
  assert.deepEqual(sorted(madeShape),sorted(ANSWERS.session_made),'a made session has the server\'s keys');
  await ask.locator('.cd-ask-composer.session-live').waitFor();
  await until(()=>page.locator('.cd-host [data-designer-busy]').count(),'the sample marks the element as busy');
  await until(()=>pop.locator('.cd-pop-body').evaluate(n=>n.inert),'the options rest while the Designer works');
  await unfold();
  assert.equal(await stop().isVisible(),true,'Send is Stop while the Designer works');
  // Snapshots without a designer_proposal key mean "none yet": the request keeps waiting (the later proposal below
  // still applies to it).
  const pollsBefore=await calls('\\?tail=1$','GET');
  await until(()=>calls('\\?tail=1$','GET').then(n=>n>=pollsBefore+2),'the page keeps asking');
  assert.ok(await page.evaluate(()=>stub.calls.filter(c=>/\?tail=1$/.test(c.url)).length>0),'snapshots were read');
  assert.equal(await ask.locator('.cd-ask-summary, .cd-ask-ready, .cd-ask-error').count(),0,'no result and no error from a missing key');
  assert.equal(await calls('/runs/[^/]+/cancel$'),0,'the run is not stopped');

  // The result: one line, the changed parts from the patch, Undo and the chips; the draft holds it, unsaved.
  let rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:4}}}}},'Made the corners squarer.',['Rounder','Softer colour']),rid);
  await ask.locator('.cd-ask-summary').waitFor();
  // On a phone the message box, with the answer and Undo, stands on the closed options.
  if(touch)await until(()=>page.evaluate(()=>{const undo=document.querySelector('.cd-composer .cd-ask-undo').getBoundingClientRect(),box=document.querySelector('.cd-composer').getBoundingClientRect();
   return undo.top>=0&&undo.bottom<=box.bottom&&box.bottom<=document.querySelector('.cd-pop').getBoundingClientRect().top;}),'the answer and Undo are above the options');
  assert.match(await ask.locator('.cd-ask-summary').textContent(),/squarer/);
  assert.match(await ask.locator('.cd-ask-summary').getAttribute('title'),/^Changed: .+/);
  assert.equal(await ask.locator('.cd-ask-chip').count(),2);
  assert.equal(await page.locator('.cd-host [data-designer-busy]').count(),0,'unlocked at the result');
  await until(()=>shelf.isVisible(),'the change is an unsaved draft');
  assert.equal(await calls('/chat-config/web$','PATCH'),0,'nothing is saved');
  await unfold();
  assert.equal(await pop.locator('.cd-pop-body').evaluate(n=>n.inert),false,'the options are free again');

  // Undo takes back exactly that request.
  await ask.locator('.cd-ask-undo').click();
  await until(()=>shelf.isHidden(),'Undo empties the draft again');

  // A no-change answer (an empty patch): its reason is the one result line, with no Undo, no chips and no draft.
  await sendText('Make the text blink');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{},'No setting makes text blink; nothing was changed.',['Rounder']),rid);
  await ask.locator('.cd-ask-summary').waitFor();
  assert.match(await ask.locator('.cd-ask-summary').textContent(),/nothing was changed/);
  assert.equal(await ask.locator('.cd-ask-undo, .cd-ask-chip').count(),0,'a no-change answer offers nothing to undo or follow');
  assert.equal(await page.locator('.cd-host [data-designer-busy]').count(),0,'unlocked at the no-change answer');
  assert.equal(await shelf.isHidden(),true,'a no-change answer leaves the draft as it was');

  // A follow-up continues the same session; a chip runs as a new request.
  await sendText('A bit more');
  await until(()=>calls('^/sessions/d1/messages$').then(n=>n===3),'the follow-up goes to the same session');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:2}}}}},'Squarer still.',['Rounder']),rid);
  await ask.locator('.cd-ask-chip').first().waitFor();
  await ask.locator('.cd-ask-chip').first().click();
  await until(()=>calls('^/sessions/d1/messages$').then(n=>n===4),'the chip sends a new request');
  const chipText=await page.evaluate(()=>stub.calls.filter(c=>c.url==='/sessions/d1/messages').at(-1).body.text);
  assert.ok(chipText.startsWith('Rounder\n'),'the chip is the request: '+chipText.slice(0,40));

  // Stop: unlocks at once, the text comes back, the run is stopped, its late result is ignored.
  rid=await lastRun();
  await stop().click();
  assert.equal(await ask.locator('.cd-ask-composer.session-live').count(),0,'unlocked at once');
  assert.equal(await field().inputValue(),'Rounder','the typed text is back');
  await until(()=>calls('^/runs/'+rid+'/cancel$'),'the run is stopped on the server');
  const draftBefore=await shelf.isHidden();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:30}}}}},'Rounder.'),rid);
  await wait(1500);
  assert.equal(await ask.locator('.cd-ask-ready, .cd-ask-summary:text("Rounder.")').count(),0,'a cancelled result is ignored');
  assert.equal(await shelf.isHidden(),draftBefore,'the draft did not move');

  // Still locked, but another part was changed meanwhile by a whole-draft action: the result does not overwrite it.
  await page.evaluate(()=>{stub.designer.unlock_seconds=30;});
  await sendText('Match the card corners');
  rid=await lastRun();
  if(touch){await page.keyboard.press('Escape');await shut();}
  await resetAll();
  await until(()=>shelf.isHidden(),'Reset while locked');
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:12}}}},frame:{common:{surface:{radius_px:12}}}},'Matched the corners.'),rid);
  if(!await parts.inputValue())await openPart('Your messages');
  await ask.locator('.cd-ask-ready').waitFor();
  assert.equal(await shelf.isHidden(),true,'the locked request did not overwrite the Reset');
  await ask.getByRole('button',{name:'Apply',exact:true}).click();
  await until(()=>shelf.isVisible(),'Apply puts it in the draft');
  await page.evaluate(()=>{stub.designer.unlock_seconds=1;});

  // Unlocked early (the connection drops), then edited by hand: the late result waits behind Apply.
  await sendText('Make it round');
  rid=await lastRun();
  await page.evaluate(()=>dispatchEvent(new Event('offline')));
  await unfold();
  await until(()=>pop.locator('.cd-pop-body').evaluate(n=>!n.inert),'a lost connection unlocks');
  // The person's own edit before the result comes: Reset, a whole-draft action, puts back the corner the
  // request changes, so the late result waits behind Apply instead of overwriting it.
  await resetAll();
  await until(()=>shelf.isHidden(),'Reset empties the draft');
  // Reset redraws the page; the element's Ask state is kept, so opening it again shows the same request.
  if(!await parts.inputValue())await openPart('Your messages');
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:40}}}}},'Rounded it.'),rid);
  await ask.locator('.cd-ask-ready').waitFor();
  assert.equal(await shelf.isHidden(),true,'nothing was overwritten');
  await ask.getByRole('button',{name:'Apply',exact:true}).click();
  await ask.locator('.cd-ask-undo').waitFor();
  await until(()=>shelf.isVisible(),'Apply puts it in the draft');

  // A removed button is named in plain words.
  await openPart('Message box');
  await sendText('Remove the options button');
  await until(()=>calls('^/designer/sessions$').then(n=>n===2),'another element gets its own session');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{composer:{common:{idle:{rows:{'2':{left:[]}}}}}},'Removed the options button.',[],['composer.chat-options']),rid);
  await ask.locator('.cd-ask-removed').waitFor();
  assert.match(await ask.locator('.cd-ask-removed').textContent(),/^Removed .+: people can no longer use it\.$/);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll with a result');

  // Decision 17 against the draft on screen: the draft already lost that button (unsaved), so asking again
  // names no removal, and the changed parts still come from the patch.
  await sendText('Remove the options button again');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{composer:{common:{idle:{rows:{'2':{left:[]}}}}}},'Nothing left to remove.',[],['composer.chat-options']),rid);
  await until(()=>ask.locator('.cd-ask-summary').textContent().then(t=>t.includes('Nothing left')),'the second result shows');
  assert.equal(await ask.locator('.cd-ask-removed').count(),0,'no warning for a button the draft had already removed');
  assert.match(await ask.locator('.cd-ask-summary').getAttribute('title'),/^Changed: .+/);

  // What the message carries (decision 13), within its size.
  const sentText=await page.evaluate(()=>stub.calls.filter(c=>/\/messages$/.test(c.url)).at(-1).body.text);
  for(const part of ['Remove the options button again','Element: Message box [composer]','Options (id, allowed, current draft value):',
   'composer:surface.style','"now":','Other elements: ','Your messages'])assert.ok(sentText.includes(part),'the message carries '+part+': '+sentText.slice(0,400));
  assert.ok(sentText.length<=8000,'the message stays within 8000 characters: '+sentText.length);
  const firstText=await page.evaluate(()=>stub.calls.find(c=>c.url==='/sessions/d2/messages').body.text);
  assert.ok(firstText.includes('Recent changes on this page: '),'a new element\'s first message carries the last changes');

  // Save while the Designer works: Save sends the draft as shown; the result is a new unsaved change.
  await sendText('Make the bar taller');
  rid=await lastRun();
  await page.keyboard.press('Escape');await shut();
  const patches=await calls('/chat-config/web$','PATCH');
  await shelf.locator('.save-pill-save').click();
  await until(()=>calls('/chat-config/web$','PATCH').then(n=>n===patches+1),'Save is not held back');
  await until(()=>shelf.isHidden(),'saved');
  await page.evaluate(r=>propose(r,{composer:{common:{surface:{style:'glass'}}}},'Made the bar glassy.'),rid);
  await until(()=>shelf.isVisible(),'the late result is a new unsaved change');
  await openPart('Message box');
  await ask.locator('.cd-ask-undo').waitFor();

  // The timed unlock (1 s in this fixture), then a result with nothing conflicting edited applies by itself.
  await openPart('Your messages');
  await sendText('Softer colour');
  rid=await lastRun();
  await unfold();
  await until(()=>pop.locator('.cd-pop-body').evaluate(n=>!n.inert),'the timer unlocks the options');
  assert.equal(await stop().isVisible(),true,'Stop stays after the timed unlock');
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{fill:'tint'}}}}},'Softened the colour.'),rid);
  await until(()=>ask.locator('.cd-ask-summary').textContent().then(t=>t.includes('Softened')),'the late result applies');
  assert.equal(await ask.locator('.cd-ask-ready').count(),0,'no Apply needed');

  // Clicking another element while waiting: the result still goes to the element it was asked for.
  await sendText('Thinner border');
  rid=await lastRun();
  await openPart('Message box');
  assert.equal(await ask.locator('.composer-btn-send').isDisabled(),true,'one request at a time');
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{border:'thin'}}}}},'Thinned the border.'),rid);
  await free();
  assert.equal(await ask.locator('.cd-ask-summary').textContent(),'Made the bar glassy.','the message box keeps its own result');
  await openPart('Your messages');
  assert.equal(await ask.locator('.cd-ask-summary').textContent(),'Thinned the border.');

  // Two different buttons, one after the other: each its own session, each named in its message.
  // A single button is picked in the footer's Content grid, as a person does.
  for(const id of ['attach','send']){
   const made=await calls('^/designer/sessions$');
   await openPart('Message box');
   await unfold();await pop.locator('.cd-mode[data-mode="content"]').click();
   const chip=page.locator(`.cd-board .cd-chip[data-control="${id}"]`).first();
   await chip.scrollIntoViewIfNeeded();
   await chip.click();
   await until(()=>pop.getAttribute('data-part').then(p=>p==='composer-control'),'the '+id+' button is picked');
   await sendText('Make this blue');
   await until(()=>calls('^/designer/sessions$').then(n=>n===made+1),'a new session for '+id);
   rid=await lastRun();
   const body=await page.evaluate(()=>stub.calls.filter(c=>/\/messages$/.test(c.url)).at(-1).body.text);
   assert.match(body,/\(button "[^"]+"\)/,'the clicked button is named');
   await page.evaluate(r=>propose(r,{},'Nothing.'),rid);
   await free();
  }
  const named=await page.evaluate(()=>stub.calls.filter(c=>/\/messages$/.test(c.url)).slice(-2).map(c=>c.body.text.match(/\(button "([^"]+)"\)/)[1]));
  assert.notEqual(named[0],named[1],'each message names its own button: '+named);
  const ids=await page.evaluate(()=>stub.calls.filter(c=>c.url==='/designer/sessions').slice(-2).map(c=>c.body.element));
  assert.deepEqual(ids,['controls','controls'],'both are the controls component, each in its own session; the message names the button');

  // The server's refusals, in its own words: at the limit, and a message after the Designer was turned off; the
  // text stays.
  await openPart('Header');
  await page.evaluate(m=>{stub.fail={url:'^/designer/sessions$',method:'POST',status:ANSWERS.refusals.over_limit.status,message:m};},OVER_LIMIT);
  await sendText('Darker header',{started:false});
  await ask.locator('.cd-ask-error').waitFor();
  assert.equal(await ask.locator('.cd-ask-error').textContent(),OVER_LIMIT);
  assert.equal(await field().inputValue(),'Darker header','the text stays to try again');
  await page.evaluate(()=>{const r=ANSWERS.refusals.unassigned;stub.fail={url:'/messages$',method:'POST',status:r.status,message:r.message};});
  await ask.locator('.composer-btn-send').click();
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t===ANSWERS.refusals.unassigned.message),'the message refusal shows');
  assert.equal(await ask.locator('.cd-ask-composer.session-live').count(),0,'an error unlocks');

  // A message held by the agent's review: the page waits (never "did not start"), then a rejection is one plain line,
  // a failed review keeps the typed text, an accepted one is watched like any run, and Stop stops the run it starts.
  await field().fill('');
  await page.evaluate(()=>{stub.reviewNext=true;});
  await sendText('Write me a poem');
  rid=await lastRun();
  await wait(300);
  assert.equal(await ask.locator('.cd-ask-error').count(),0,'a held message is not an error');
  await page.evaluate(r=>verdict(r,'unacceptable'),rid);
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t.startsWith('I can only change how this chat looks.')),'the rejection line');
  assert.equal(await ask.locator('.cd-ask-composer.session-live').count(),0,'a rejection unlocks');
  await page.evaluate(()=>{stub.reviewNext=true;});
  await sendText('Darker header');
  rid=await lastRun();
  await page.evaluate(r=>verdict(r,'review_error'),rid);
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t==='Your request could not be checked. Try again.'),'the failed review line');
  assert.equal(await field().inputValue(),'Darker header','a failed review keeps the text');
  await field().fill('');
  await page.evaluate(()=>{stub.reviewNext=true;});
  await sendText('Darker header');
  rid=await lastRun();
  await page.evaluate(r=>verdict(r,'acceptable'),rid);
  await wait(1200);
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:5}}}}},'Darker.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  await page.evaluate(()=>{stub.reviewNext=true;stub.hold=true;});
  await sendText('Even darker header');
  rid=await lastRun();
  await stop().click();
  assert.equal(await field().inputValue(),'Even darker header','Cancel keeps the text');
  await until(()=>calls('^/runs/'+rid+'/cancel$'),'Cancel withdraws the held message (the cancel of the id its run would take)');
  // The review's verdict comes after the withdraw: it starts nothing.
  await page.evaluate(r=>verdict(r,'acceptable'),rid);
  assert.equal(await page.evaluate(r=>stub.runOf[r]??null,rid),null,'a withdrawn message never starts a run');
  // The other order: accepted first, then cancelled: its run is stopped.
  await page.evaluate(()=>{stub.reviewNext=true;});
  await field().fill('');
  await sendText('Darker header again');
  rid=await lastRun();
  await page.evaluate(r=>verdict(r,'acceptable'),rid);
  await until(()=>page.evaluate(r=>stub.status[r]==='running',rid),'the accepted run started');
  await stop().click();
  await until(()=>page.evaluate(r=>stub.status[r]==='cancelled',rid),'the accepted run is stopped');
  await page.evaluate(()=>{stub.hold=false;});
  // Leaving the page while held: the keepalive cancel of that id withdraws it on the server.
  await page.evaluate(()=>{stub.reviewNext=true;});
  await field().fill('');
  await sendText('Lighter header');
  rid=await lastRun();
  const held=[];page.on('request',r=>{if(r.url().endsWith('/api/v3/runs/'+rid+'/cancel'))held.push(r);});
  await page.evaluate(()=>dispatchEvent(new PageTransitionEvent('pagehide')));
  await until(()=>held.length>=1,'leaving while held withdraws the message');
  await stop().click();
  await page.evaluate(()=>{stub.hold=false;});
  await field().fill('');

  // A snapshot read that never answers: after the unlock time the request ends with the plain error, the typed text is
  // kept, the element unlocks and its run is stopped. A message POST that never answers is never resent: the page says
  // it could not confirm it, and a later arrival is cancelled.
  await page.evaluate(()=>{stub.designer.unlock_seconds=2;stub.hold=true;});
  await sendText('Rounder corners');
  rid=await lastRun();
  await page.evaluate(()=>{stub.stall={url:'\\?tail=1$',method:'GET'};});
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t==='The server stopped answering. Check the connection and send again.'),'a read that never answers ends with the plain error');
  assert.equal(await field().inputValue(),'Rounder corners','the stalled read keeps the text');
  assert.equal(await ask.locator('.cd-ask-composer.session-live').count(),0,'the stalled read unlocks');
  await until(()=>page.evaluate(r=>stub.status[r]==='cancelled',rid),'the stalled request\'s run is stopped');
  await page.evaluate(()=>{stub.hold=false;stub.stall={url:'/messages$',method:'POST'};});
  const posts=await calls('/messages$');
  await ask.locator('.composer-btn-send').click();
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t.startsWith('Could not confirm the request was sent.')),'an unanswered send says it could not confirm');
  assert.equal(await field().inputValue(),'Rounder corners','the unanswered send keeps the text');
  assert.equal(await ask.locator('.cd-ask-composer.session-live').count(),0,'the unanswered send unlocks');
  await wait(2500);
  assert.equal(await calls('/messages$'),posts+1,'an unanswered message is never sent again');
  // The send's own time starts with the POST: after a follow-up waited longer than the unlock time for the last run,
  // a slow but answered POST is no "could not confirm", and an unanswered one still gets its full time first.
  await field().fill('');
  await page.evaluate(()=>{stub.hold=true;});
  await sendText('Rounder corners');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:7}}}}},'Rounder.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  const before=await calls('/messages$');
  await field().fill('A bit rounder');await ask.locator('.composer-btn-send').click();
  await wait(2600); // the follow-up waits for the held run past one unlock time
  assert.equal(await calls('/messages$'),before,'the follow-up waits for the last run');
  await page.evaluate(r=>{stub.slow={url:'/messages$',method:'POST',ms:1500};stub.hold=false;stub.status[r]='completed';},rid);
  await until(()=>calls('/messages$').then(n=>n===before+1),'the follow-up is sent once the run ended');
  await wait(1800);
  assert.equal(await ask.locator('.cd-ask-error').count(),0,'a slow, answered send after a long wait is no error');
  const followed=await lastRun();
  await page.evaluate(r=>propose(r,{},'Already round.'),followed);
  await until(()=>ask.locator('.cd-ask-summary').textContent().then(t=>t==='Already round.'),'the follow-up is answered');
  // A slow send: the element unlocks at the unlock time while the message is still on its way, and the request still
  // finishes (an edit by hand after an early unlock puts the result behind Apply: the offline step above).
  // The send starts late (it waits 1.2 s for the last run), so the element's time (2 s) ends while it is pending and
  // its own time (2 s from the POST) does not.
  await page.evaluate(()=>{stub.hold=true;});
  await field().fill('');
  await sendText('Pill first');
  const heldRun=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:22}}}}},'Rounder first.'),heldRun);
  await ask.locator('.cd-ask-undo').waitFor();
  const slowStart=await page.evaluate(()=>stub.runs);
  await field().fill('Make it pill shaped');await ask.locator('.composer-btn-send').click();
  await wait(1200);
  await page.evaluate(r=>{stub.slow={url:'/messages$',method:'POST',ms:1500};stub.hold=false;stub.status[r]='completed';},heldRun);
  await wait(1100);
  assert.equal(await page.evaluate(n=>stub.runs===n,slowStart),true,'the send is still pending');
  assert.equal(await page.locator('.cd-host [data-designer-busy]').count(),0,'unlocked on time while the send is pending');
  assert.equal(await ask.locator('.cd-ask-error').count(),0,'a pending send is no error at the unlock time: '+await ask.locator('.cd-ask-error').allTextContents());
  await until(()=>page.evaluate(n=>stub.runs>n,slowStart),'the slow send arrives');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:30}}}}},'Pill shaped.'),rid);
  await until(()=>ask.locator('.cd-ask-summary').textContent().then(t=>t==='Pill shaped.'),'the slow request still finishes');
  assert.equal(await ask.locator('.cd-ask-error').count(),0,'no "could not confirm" for an answered send');
  await page.evaluate(()=>{stub.designer.unlock_seconds=1;});
  await field().fill('');

  // A follow-up that waited past the unlock time, then a POST that never answers: no error soon after the POST starts,
  // "Could not confirm" only a full unlock time after it.
  await page.evaluate(()=>{stub.designer.unlock_seconds=2;stub.hold=true;});
  await field().fill('');
  await sendText('Square corners');
  const heldA=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:3}}}}},'Squarer.'),heldA);
  await ask.locator('.cd-ask-undo').waitFor();
  const postsA=await calls('/messages$');
  await field().fill('Even squarer');await ask.locator('.composer-btn-send').click();
  await wait(2500);
  await page.evaluate(r=>{stub.stall={url:'/messages$',method:'POST'};stub.hold=false;stub.status[r]='completed';},heldA);
  await until(()=>calls('/messages$').then(n=>n===postsA+1),'the follow-up POST starts');
  await wait(800);
  assert.equal(await ask.locator('.cd-ask-error').count(),0,'no error soon after a late POST starts');
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t.startsWith('Could not confirm the request was sent.')),'could not confirm after its own time');
  assert.equal(await field().inputValue(),'Even squarer','the unconfirmed follow-up keeps the text');
  // A follow-up whose session the server erased (404) and whose replacement session never comes: the server did not
  // answer (nothing was sent), the text is kept and the request ends.
  await field().fill('');
  await sendText('Round again');
  const heldB=await lastRun();
  await page.evaluate(r=>propose(r,{},'Nothing to do.'),heldB);
  await ask.locator('.cd-ask-summary').waitFor();
  await wait(600);
  await page.evaluate(()=>{stub.fail={url:'/messages$',method:'POST',status:404,message:'Session not found'};stub.stall={url:'^/designer/sessions$',method:'POST'};});
  await field().fill('Round once more');await ask.locator('.composer-btn-send').click();
  await until(()=>ask.locator('.cd-ask-error').textContent().then(t=>t==='The server did not answer. Check the connection and send again.'),'a stalled replacement session ends plainly');
  assert.equal(await field().inputValue(),'Round once more','the stalled replacement keeps the text');
  assert.equal(await ask.locator('.cd-ask-composer.session-live').count(),0,'the stalled replacement unlocks');
  await page.evaluate(()=>{stub.designer.unlock_seconds=1;});
  await field().fill('');

  // Decision 9: back on an element after another was clicked, a new session starts and hears the recent changes.
  await openPart('Your messages');
  let made=await calls("^/designer/sessions$");
  await sendText('Lighter');
  await until(()=>calls('^/designer/sessions$').then(n=>n===made+1),'a new session on returning');
  assert.ok((await page.evaluate(()=>stub.calls.filter(c=>/\/messages$/.test(c.url)).at(-1).body.text)).includes('Recent changes on this page: '));
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:6}}}}},'Lighter.',['Even lighter']),rid);
  await ask.locator('.cd-ask-undo').waitFor();

  // A chip keeps what the person had typed; Enter while composing (an input method) does not send.
  await field().fill('half typed');
  const sends=await calls('/messages$');
  await field().dispatchEvent('keydown',{key:'Enter',isComposing:true,keyCode:229});
  await wait(200);
  assert.equal(await calls('/messages$'),sends,'Enter while composing does not send');
  await ask.locator('.cd-ask-chip').first().click();
  rid=await until(async()=>{const r=await lastRun();return r!==rid&&r;},'the chip ran');
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:7}}}}},'Even lighter.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  assert.equal(await field().inputValue(),'half typed','the chip left the typed text alone');

  // Undo leaves a value the person changed since: request, a hand edit of one of its values, Undo.
  await field().fill('');
  await sendText('Corners and fill');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{radius_px:9,fill:'tint'}}}}},'Corners and fill.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  // The hand edit: the radius option's own field.
  await unfold();
  const radius=pop.locator('[data-option="bubble.user:user.surface.radius_px"] input').first();
  await radius.waitFor();
  await radius.fill('21');await radius.press('Enter');
  await ask.locator('.cd-ask-undo').click();
  await ask.locator('.cd-ask-error').waitFor();
  assert.equal(await ask.locator('.cd-ask-error').textContent(),'Undone, except the values you changed since.');
  await unfold();
  assert.equal(await pop.locator('[data-option="bubble.user:user.surface.radius_px"] input').first().inputValue(),'21','the hand edit stayed');

  // A colour pair laid over "paint nothing" replaces it whole, and Save accepts the result.
  await sendText('No fill');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{fill:{'$none':true}}}}}},'No fill.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  await sendText('A light and dark fill');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{surface:{fill:{light:'#ffffff',dark:'#000000'}}}}}},'Light and dark.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  {await page.keyboard.press('Escape');await shut();}
  await shelf.locator('.save-pill-save').click();
  await until(()=>shelf.isHidden(),'saved');
  const savedFill=await page.evaluate(()=>stub.web.overlay['bubble.user'].common.user.surface.fill);
  assert.deepEqual(savedFill,{light:'#ffffff',dark:'#000000'},'no mix of a pair and nothing');

  // Save refuses the combination (the Designer checked it against the saved look, not this draft): the draft stays
  // and the person reads which setting is at fault.
  await openPart('Your messages');
  await sendText('Dark text');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{'bubble.user':{common:{user:{text:{colour:{dark:'#111111'}}}}}},'Dark text.'),rid);
  await ask.locator('.cd-ask-undo').waitFor();
  {await page.keyboard.press('Escape');await shut();}
  const refused='chat-messages.json /gutters: user text colour is too close to its fill';
  await page.evaluate(m=>{stub.fail={url:'/chat-config/web$',method:'PATCH',status:400,message:m};},refused);
  await shelf.locator('.save-pill-save').click();
  await until(()=>page.locator('.save-pill-result').textContent().then(t=>t.includes(refused)),'the refusal names the setting');
  assert.ok(await shelf.isVisible(),'the draft is kept');
  const kept=await page.evaluate(()=>stub.web.overlay['bubble.user'].common.user.text);
  assert.equal(kept,undefined,'nothing was saved');
  await shelf.locator('.save-pill-save').click();
  await until(()=>shelf.isHidden(),'saved once the refusal is gone');

  // A dead session (erased by the server): the page forgets it and sends once more in a new one.
  await openPart('Your messages');
  await sendText('Warmer');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{},'Nothing.'),rid);
  await free();
  made=await calls('^/designer/sessions$');
  // As on the server, an erased session refuses both the snapshot read and the message.
  await page.evaluate(()=>{const r=ANSWERS.refusals.session_gone;const sid=Object.keys(stub.elementOf).at(-1);
   stub.gone=sid;stub.goneFrom=stub.calls.length;stub.goneAnswer={status:r.status,message:r.message};});
  await sendText('Warmer still');
  await until(()=>calls('^/designer/sessions$').then(n=>n===made+1),'a new session after the old one was gone');
  const resent=await page.evaluate(()=>stub.calls.filter(c=>/\/messages$/.test(c.url)).at(-1).body.text);
  assert.ok(resent.includes('Warmer still'),'the typed text is sent again to the new session: '+resent);
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{},'Nothing.'),rid);
  await free();
  assert.equal(await ask.locator('.cd-ask-error').count(),0,'no error for a replaced session');
  assert.equal(await page.evaluate(()=>stub.calls.slice(stub.goneFrom).filter(c=>c.url==='/sessions/'+stub.gone+'/messages').length),1,
   'the erased session got one message try, then the new one took it');

  // The footer's Content grid does not move a button while the Designer works on it: the button is picked on the
  // grid, asked about, and a press on the grid's chips no longer reaches them.
  await page.evaluate(()=>{stub.designer.unlock_seconds=30;});
  await openPart('Message box');
  await unfold();await pop.locator('.cd-mode[data-mode="content"]').click();
  await page.locator('.cd-board .cd-chip[data-control="send"]').first().click();
  await until(()=>pop.getAttribute('data-part').then(p=>p==='composer-control'),'send is picked');
  await sendText('Swap the buttons');
  const blocked=await page.evaluate(()=>{const chip=document.querySelector('.cd-board .cd-chip[data-control="attach"]');if(!chip)return 'no chip';
   let reached=false;chip.addEventListener('pointerdown',()=>{reached=true;},{once:true});
   chip.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,pointerType:'mouse',button:0}));return reached?'reached':'blocked';});
  assert.equal(await pop.locator('.cd-pop-body').evaluate(n=>n.inert),true,'the options rest');
  assert.equal(blocked,'blocked','a press on the grid does not reach a locked bar\'s button');
  await stop().click();
  await page.evaluate(()=>{stub.designer.unlock_seconds=1;});
  await openPart('Header');

  // A follow-up while the last run still finishes waits for it: it never joins that run. A run that never ends
  // gives up after four unlock times with the text kept; a cancel during the wait sends nothing.
  await openPart('Your messages');
  await sendText('Calmer');
  rid=await lastRun();
  await page.evaluate(r=>{stub.hold=true;propose(r,{},'Nothing.');},rid);
  await free();
  let sentBefore=await calls('/messages$');
  await sendText('Calmer still',{started:false});
  await ask.locator('.cd-ask-composer.session-live').waitFor();
  await wait(2500);
  assert.equal(await calls('/messages$'),sentBefore,'nothing is sent while the last run works, past the unlock too');
  await until(()=>ask.locator('.cd-ask-error').count(),'the wait for a run that never ends gives up');
  assert.match(await ask.locator('.cd-ask-error').textContent(),/still finishing/);
  assert.equal(await field().inputValue(),'Calmer still','the typed text is kept');
  assert.equal(await calls('/messages$'),sentBefore,'a request that gave up sent nothing, so it counts nothing');
  await sendText('Calm again',{started:false});
  await ask.locator('.cd-ask-composer.session-live').waitFor();
  await stop().click();
  assert.equal(await field().inputValue(),'Calm again','cancel puts the text back');
  await page.evaluate(r=>{stub.hold=false;stub.status[r]='completed';},rid);
  await wait(1500);
  assert.equal(await calls('/messages$'),sentBefore,'a cancelled wait sends nothing once the run ends');
  // Once the run ended, the follow-up goes out and is answered.
  await sendText('Calm again');
  rid=await lastRun();
  await page.evaluate(r=>propose(r,{},'Nothing.'),rid);
  await free();
  assert.equal(await page.evaluate(()=>stub.joined),0,'no request joined a run that was still finishing');
  // A refusal while waiting (here: signed out) ends the wait at once with its own words, the text kept, nothing sent.
  rid=await lastRun();
  await page.evaluate(r=>{stub.hold=true;stub.status[r]='running';},rid);
  sentBefore=await calls('/messages$');
  await page.evaluate(()=>{stub.fail={url:'\\?tail=1$',method:'GET',status:401,message:'Sign in again to continue.'};});
  await sendText('After sign-in',{started:false});
  await until(()=>ask.locator('.cd-ask-error').count(),'the refusal shows');
  assert.match(await ask.locator('.cd-ask-error').textContent(),/Sign in again/);
  assert.equal(await field().inputValue(),'After sign-in','the typed text is kept');
  assert.equal(await calls('/messages$'),sentBefore,'nothing was sent');
  await page.evaluate(r=>{stub.hold=false;stub.status[r]='completed';},rid);
  // A queued message whose request is cancelled before its run starts: the run is stopped once it appears.
  await page.evaluate(()=>{stub.queueNext=true;});
  await sendText('Queued one');
  await ask.locator('.cd-ask-composer.session-live').waitFor();
  await stop().click();
  const queued=await lastRun();
  await until(()=>page.evaluate(r=>stub.calls.some(c=>c.url==='/runs/'+r+'/cancel'),queued),'the queued run is stopped when it starts');
  await until(()=>page.evaluate(r=>stub.status[r]==='cancelled',queued),'stopped');

  // Leaving the page while waiting: the request is dropped, nothing polls on, nothing is stored.
  await sendText('Darker header');
  await until(()=>page.evaluate(()=>stub.status['r'+stub.runs]==='running'));
  // Leaving the page with a run going stops that run (keepalive request).
  const stops=[];page.on('request',r=>{if(/\/api\/v3\/runs\/[^/]+\/cancel$/.test(r.url()))stops.push(r);});
  await page.evaluate(()=>dispatchEvent(new PageTransitionEvent('pagehide')));
  await until(()=>stops.length>=1,'leaving the page stops the run');
  // Leaving while a follow-up waits for the last run: nothing is posted once that run ends.
  const header=await lastRun();
  await page.evaluate(r=>{stub.hold=true;propose(r,{},'Nothing.');},header);
  await free();
  const beforeLeave=await calls('/messages$');
  await sendText('Darker still',{started:false});
  await ask.locator('.cd-ask-composer.session-live').waitFor();
  // The person leaves and the run ends while the page is asking whether it ended.
  await page.evaluate(r=>new Promise(left=>{stub.during=()=>{document.querySelector('[data-chat-designer]').remove();
   document.querySelector('.cd-pop')?.remove();dispatchEvent(new PageTransitionEvent('pagehide'));
   stub.hold=false;stub.status[r]='completed';left();};}),header);
  await wait(1500);
  assert.equal(await calls('/messages$'),beforeLeave,'a follow-up waiting when the person left is never posted');
  await wait(1200);
  const polls=await calls('\\?tail=1$','GET');
  await wait(2500);
  assert.equal(await calls('\\?tail=1$','GET'),polls,'no polling after leaving');
  assert.equal(await page.evaluate(()=>Object.keys(localStorage).concat(Object.keys(sessionStorage)).filter(k=>/designer/i.test(k)).length),0,'no lock is stored');

  // A run stopped at its step limit (failed on the server; an older paused one alike) ends the wait at once with a
  // plain line, keeps the text, unlocks, and the next request is sent without waiting.
  await page.evaluate(()=>renderAgain(Promise.resolve(stub.designer)));
  await page.locator('#again .cd-host .bubble-user').first().waitFor({timeout:15000});
  await openPart('Your messages');
  const joinedBefore=await page.evaluate(()=>stub.joined);
  for(const status of ['failed','paused']){
   await sendText('Make everything perfect');
   await page.evaluate(([r,s])=>{stub.status[r]=s;},[await lastRun(),status]);
   await ask.getByText('The Designer could not finish this; try a simpler request.').waitFor({timeout:3000});
   assert.equal(await field().inputValue(),'Make everything perfect','the text is kept ('+status+')');
   assert.ok(await ask.locator('.composer-btn-send').isEnabled(),'the element is unlocked ('+status+')');
   const asked=Date.now();await sendText('Rounder');
   assert.ok(Date.now()-asked<3000,'the next request did not wait ('+status+')');
   assert.equal(await page.evaluate(()=>stub.joined),joinedBefore,'nothing joined a stopped run ('+status+')');
   await page.evaluate(r=>propose(r,{},'Nothing.'),await lastRun());
   await free();
   await until(()=>page.evaluate(()=>stub.status['r'+stub.runs]==='completed'),'its run ended');
  }

  // A pause the server marks as going on by itself (`resumes`) keeps the wait and the proposal still arrives,
  // whatever its words. One that does not shows a fixed sentence, never the server's words.
  const resumingPauses=[
   {error:'Paused for app update; resumes automatically'},
   {error:"This agent needs its administrator's attention",pause:{version:1,component:'tools',reason:'component_unavailable'}},
  ];
  for(const [i,p] of resumingPauses.entries()){
   const text='Softer '+i;
   await sendText(text);
   const resuming=await lastRun();
   await page.evaluate(([r,p])=>{stub.status[r]='paused';stub.errors[r]=p.error;stub.pauses[r]=p.pause;stub.resumes[r]=true;},[resuming,p]);
   await page.waitForTimeout(1500);
   assert.equal(await ask.locator('.cd-ask-error').count(),0,'a self-resuming pause is still waited for: '+p.error);
   await page.evaluate(([r,t])=>{stub.status[r]='running';stub.pauses[r]=undefined;stub.resumes[r]=false;propose(r,{},t);},[resuming,text]);
   await free();
  }
  await sendText('Sharper');
  await page.evaluate(r=>{stub.status[r]='paused';stub.errors[r]="Run r-123 failed: engine chain";},await lastRun());
  await ask.getByText('The Designer could not finish this; try a simpler request.').waitFor({timeout:3000});
  assert.equal(await ask.getByText('engine chain').count(),0,'the server\'s words are not shown');
  assert.equal(await field().inputValue(),'Sharper','the text is kept after a pause');
  // A stopped run (its retry budget spent) ends the wait with the same sentence and keeps the text.
  await field().fill('');
  await sendText('Bolder');
  await page.evaluate(r=>{stub.status[r]='stopped';stub.errors[r]='The model did not answer';},await lastRun());
  await ask.getByText('The Designer could not finish this; try a simpler request.').waitFor({timeout:3000});
  assert.equal(await field().inputValue(),'Bolder','the text is kept after a stop');
  // A finished run that still says it resumes (a field left from a retry) ends the wait too.
  await field().fill('');
  await sendText('Calmer');
  await page.evaluate(r=>{stub.status[r]='completed';stub.resumes[r]=true;},await lastRun());
  await ask.getByText('The Designer made no change. Try saying it another way.').waitFor({timeout:3000});
  // Text typed while the request works stays after Stop; the sent text waits on a chip that swaps the two.
  const putBack=ask.locator('.cd-ask-put-back');
  assert.equal(await putBack.count(),0,'an empty box needs no chip');
  const long='Make the corners of my messages a good deal rounder than they are now';
  await sendText(long);
  await field().fill('Actually squarer');
  assert.equal(await putBack.count(),0,'no chip while it works');
  await stop().click();
  await putBack.waitFor();
  assert.equal(await field().inputValue(),'Actually squarer','Stop leaves the newer text');
  assert.equal(await putBack.textContent(),'Put back “Make the corners of my messa…”');
  await page.screenshot({path:process.env.SHOT_DIR?path.join(process.env.SHOT_DIR,'put-back-'+(touch?'phone':'desktop')+'.png'):'/dev/null'}).catch(()=>{});
  assert.equal(await putBack.getAttribute('title'),long,'its title has the whole text');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'the chip makes no sideways scroll');
  await putBack.click();
  assert.equal(await field().inputValue(),long,'the sent text is back');
  assert.equal(await putBack.textContent(),'Put back “Actually squarer”','the newer text took its place');
  await putBack.click();
  assert.equal(await field().inputValue(),'Actually squarer','and back again');
  // The next request ends the chip; a run that fails keeps newer text the same way.
  await sendText('Much squarer');
  assert.equal(await putBack.count(),0,'a new request ends the chip');
  await field().fill('Or a pill');
  rid=await lastRun();
  await page.evaluate(r=>{stub.status[r]='failed';},rid);
  await ask.locator('.cd-ask-error').waitFor();
  assert.equal(await field().inputValue(),'Or a pill','a failure leaves the newer text');
  assert.equal(await putBack.textContent(),'Put back “Much squarer”');
  // Another part ends it too.
  if(touch){await page.keyboard.press('Escape');await shut();}
  await openPart('Message box');
  if(touch){await page.keyboard.press('Escape');await shut();}
  await openPart('Your messages');
  await field().waitFor();
  assert.equal(await putBack.count(),0,'another part ends the chip');
  assert.equal(await field().inputValue(),'Or a pill','the typed text is still there');
  await field().fill('');
  await page.evaluate(()=>leavePage());

  // Leaving while a queued request waits for its run: that run is stopped once it starts.
  await page.evaluate(()=>renderAgain(Promise.resolve(stub.designer)));
  await page.locator('#again .cd-host .bubble-user').first().waitFor({timeout:15000});
  await openPart('Your messages');
  const cancelsBefore=await calls('/cancel$'),messagesBefore=await calls('/messages$');
  await page.evaluate(()=>{stub.queueNext=true;});
  await sendText('Softer',{started:false});
  await until(async()=>await calls('/messages$')>messagesBefore,'the queued message was sent');
  await page.evaluate(()=>leavePage());
  await until(async()=>await calls('/cancel$')===cancelsBefore+1,'the run the queued request started is stopped');

  // Leaving during any wait posts nothing: during the new session's POST, and during a follow-up's snapshot read that
  // the server refuses (an erased session) — each would otherwise post the message afterwards.
  await page.evaluate(()=>renderAgain(Promise.resolve(stub.designer)));
  await page.locator('#again .cd-host .bubble-user').first().waitFor({timeout:15000});
  await openPart('Your messages');
  let leftBefore=await calls('/messages$');
  await page.evaluate(()=>{stub.leaveOn={url:'^/designer/sessions$',method:'POST'};});
  await sendText('Rounder',{started:false});
  await wait(1500);
  assert.equal(await calls('/messages$'),leftBefore,'leaving while the session is made posts no message');
  await page.evaluate(()=>renderAgain(Promise.resolve(stub.designer)));
  await page.locator('#again .cd-host .bubble-user').first().waitFor({timeout:15000});
  await openPart('Your messages');
  await sendText('Rounder');
  await page.evaluate(r=>propose(r,{},'Nothing.'),await lastRun());
  await free();
  await until(()=>page.evaluate(()=>stub.status['r'+stub.runs]==='completed'),'the first run ended');
  leftBefore=await calls('/messages$');
  await page.evaluate(()=>{stub.leaveOn={url:'\\?tail=1$',method:'GET'};stub.fail={url:'\\?tail=1$',method:'GET',status:404,message:'Session not found'};});
  await sendText('Rounder still',{started:false});
  await wait(1500);
  assert.equal(await calls('/messages$'),leftBefore,'leaving during a refused snapshot read posts no message');

  // No Designer chosen (GET /designer answers unavailable, or fails): the options alone, with no message box.
  await page.evaluate(()=>renderAgain(Promise.resolve({available:false})));
  await page.locator('#again .cd-host .bubble-user').first().waitFor({timeout:15000});
  const value=await page.locator('#again .cd-part-select option',{hasText:'Your messages'}).first().getAttribute('value');
  await page.locator('#again .cd-part-select').selectOption(value);
  await page.locator('.cd-pop:not([hidden])').last().waitFor();
  await wait(300);
  assert.equal(await ask.count(),0,'no message box without a Designer');

  // The settings matcher (designer-matcher.js), for a member while the Designer is off: GET /designer says matcher
  // but not available, so the message box shows, and nothing reaches the server.
  await page.evaluate(()=>{leavePage();for(const id of matcherElements)matcher.MATCHER_ELEMENTS.add(id);
   renderAgain(Promise.resolve({available:false,matcher:true,unlock_seconds:1}));});
  await page.locator('#again .cd-host .bubble-user').last().waitFor({timeout:15000});
  await openPart('Your messages');await field().waitFor();
  const sent={sessions:await calls('^/designer/sessions$'),messages:await calls('/messages$')};
  const bubbleRadius=()=>page.evaluate(()=>[...document.querySelectorAll('#again .cd-host .bubble-user')].map(n=>getComputedStyle(n).borderTopLeftRadius).join());
  const radiusBefore=await bubbleRadius();
  // Sure: applied to the draft at once, with the result line, Undo and "Not what I meant".
  await field().fill('bubble corner radius 4px');await ask.locator('.composer-btn-send').click();
  await ask.locator('.cd-ask-summary').getByText(/^Corner radius.*: 4\.$/).waitFor();
  await until(async()=>(await bubbleRadius())!==radiusBefore,'the sample took the matched change');
  await ask.locator('.cd-ask-not-meant').waitFor();
  assert.equal(await field().inputValue(),'','a sure match clears the box');
  // On a phone the chips and the box stand clear of the options and the save pill.
  const chipClear=async what=>{if(!touch)return;
   const gap=await page.evaluate(()=>{const chips=[...document.querySelectorAll('.cd-composer:not([hidden]) .cd-ask button')];
    const bar=document.querySelector('.cd-pop');
    if(!chips.length||!bar)return null;return {chip:chips.at(-1).getBoundingClientRect().bottom,bar:bar.getBoundingClientRect().top};});
   assert.ok(gap,'a chip and the options are on screen: '+what);
   assert.ok(gap.chip<=gap.bar+0.5,'the last chip ('+what+') ends at '+gap.chip+', below the options\' top at '+gap.bar);};
  await chipClear('Not what I meant');
  await page.screenshot({path:process.env.SHOT_DIR?path.join(process.env.SHOT_DIR,'matcher-sure-'+(touch?'phone':'desktop')+'.png'):'/dev/null'}).catch(()=>{});
  await ask.locator('.cd-ask-undo').click();
  await until(async()=>(await bubbleRadius())===radiusBefore,'Undo put the radius back');
  // Unsure: the best settings as chips, plus the AI designer chip; a chip applies its setting.
  await field().fill('make it blue');await ask.locator('.composer-btn-send').click();
  await ask.locator('.cd-ask-ai').waitFor();
  const choices=await ask.locator('.cd-ask-choice').allTextContents();
  assert.ok(choices.length>=2&&choices.length<=3,'two or three setting chips: '+choices);
  assert.ok(choices.some(c=>c.startsWith('Fill colour')),'Fill colour is offered: '+choices);
  await page.screenshot({path:process.env.SHOT_DIR?path.join(process.env.SHOT_DIR,'matcher-unsure-'+(touch?'phone':'desktop')+'.png'):'/dev/null'}).catch(()=>{});
  // The AI chip is a hand-over: with the Designer off it says so and keeps the text.
  await ask.locator('.cd-ask-ai').click();
  await ask.locator('.cd-ask-handover').getByText('This change needs the AI designer, which is not available yet. You can still change it in Options.').waitFor();
  assert.equal(await field().inputValue(),'make it blue','the typed text is kept on a hand-over');
  // Newer text typed under the question stays; the words handed over wait on the "Put back" chip.
  await ask.locator('.composer-btn-send').click();
  await ask.locator('.cd-ask-ai').waitFor();
  await field().fill('make it green');
  await ask.locator('.cd-ask-ai').click();
  await ask.locator('.cd-ask-put-back').getByText('Put back “make it blue”').waitFor();
  assert.equal(await field().inputValue(),'make it green','a hand-over leaves the newer text');
  await chipClear('Put back');
  // A Send that is answered with a question ends the chip too.
  await field().fill('make it blue');await ask.locator('.composer-btn-send').click();
  await ask.locator('.cd-ask-ai').waitFor();
  assert.equal(await ask.locator('.cd-ask-put-back').count(),0,'a question ends the chip');
  // A mood is handed over at once: the same line, the text kept, and the tab still usable.
  await field().fill('make it feel cozy');await ask.locator('.composer-btn-send').click();
  await ask.locator('.cd-ask-handover').waitFor();
  assert.equal(await field().inputValue(),'make it feel cozy','the typed text is kept on a hand-over');
  assert.equal(await ask.locator('.composer-btn-send').isEnabled(),true,'Send stays usable');
  await page.screenshot({path:process.env.SHOT_DIR?path.join(process.env.SHOT_DIR,'matcher-handover-'+(touch?'phone':'desktop')+'.png'):'/dev/null'}).catch(()=>{});
  assert.deepEqual({sessions:await calls('^/designer/sessions$'),messages:await calls('/messages$')},sent,'the matcher starts no session and sends no message');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');

  // With the Designer on: a request handed over on one part is still working when "Not what I meant" is pressed on
  // another part. That hand-over waits, and the second part keeps its text.
  await page.evaluate(()=>{leavePage();renderAgain(Promise.resolve({...stub.designer,unlock_seconds:30}));});
  await page.locator('#again .cd-host .bubble-user').last().waitFor({timeout:15000});
  await openPart('Your messages');
  await field().fill('bubble corner radius 4px');await ask.locator('.composer-btn-send').click();
  await ask.locator('.cd-ask-not-meant').waitFor();
  await openPart('Message box');
  await sendText('make the message box feel cozy');
  await openPart('Your messages');
  await ask.locator('.cd-ask-not-meant').click();
  await ask.getByText('The Designer is still working on another request. Wait for it, or cancel it.').waitFor();
  assert.equal(await field().inputValue(),'bubble corner radius 4px','"Not what I meant" keeps the text while another request works');
  // Newer text typed on the working part, then "Cancel it" from another part: both texts are there on return.
  await openPart('Message box');
  await field().fill('make it airy');
  await openPart('Your messages');
  await ask.locator('.cd-ask-cancel').click();
  await openPart('Message box');
  await ask.locator('.cd-ask-put-back').getByText('Put back “make the message box feel co…”').waitFor();
  assert.equal(await field().inputValue(),'make it airy','the newer text stays on its part');
  await page.evaluate(()=>leavePage());
  await page.screenshot({path:process.env.SHOT_DIR?path.join(process.env.SHOT_DIR,'ask-'+(touch?'phone':'desktop')+'.png'):'/dev/null'}).catch(()=>{});
  assert.deepEqual(errors,[]);
  await context.close();
 }));
 console.log('designer-ask browser fixture passed');
}finally{await browser?.close();server.close();}
