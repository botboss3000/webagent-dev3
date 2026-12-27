import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/components/subpage-list/subpage-list.css"><link rel="stylesheet" href="/web/pages/agent/agents.css"><link rel="stylesheet" href="/web/pages/agent/identity/identity.css"><link rel="stylesheet" href="/web/shared-assets/shell/app.css"><link rel="stylesheet" href="/web/components/option-list/option-list.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/model-analytics.css"><link rel="stylesheet" href="/web/components/models/save-indicator.css"><link rel="stylesheet" href="/web/pages/agent/abilities/ability-table.css"><link rel="stylesheet" href="/web/chat/core/confirm-panel.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/models/reference.css"><main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":true,"duration_ms":17}');return;}
  const file=u.startsWith('/shared/')?path.resolve(root,u.slice(8)):path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true])for(const light of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async light=>{
   document.body.classList.toggle('light-mode',light);
   const {renderIdentity}=await import('/web/pages/agent/identity/page.js');
   const {vibrationConfigReady}=await import('/web/components/vibrate/vibrate.js');await vibrationConfigReady;
   window.pulses=[];Object.defineProperty(navigator,'vibrate',{configurable:true,value:n=>{pulses.push(n);return true;}});
   // app.js answers a back press through consumeBack; the fixture stands in for that listener.
   const {consumeBack}=await import('/web/shell/history-back.js');
   window.__unclaimed=0;window.__alive=true;
   window.addEventListener('popstate',()=>{if(!consumeBack())window.__unclaimed+=1;});
   const agent={name:'Fixture',short_name:'fixture',description:'',revision:3,can_manage:true,member_access:{visitor_access:false,conversation_privacy:'operator_reviewable'},capability_levels:{revision:0,order:['operator','member','visitor'],levels:Object.fromEntries([['operator','Operator'],['member','Member'],['visitor','Visitor']].map(([id,name])=>[id,{id,name,revision:1,ability_permissions:{},tool_permissions:{},ability_exposure:{},tool_exposure:{},skill_exposure:{}}]))},default_execution_mode:'ask',default_execution_mode_saved:false,app_default_mode:'auto',own_chat_default_mode:null,execution_modes:[{id:'ask',label:'Ask',description:'Ask first',prompt:'Ask prompt',builtin:true},{id:'auto',label:'Auto',description:'Act',prompt:'Auto prompt',builtin:true}],shared_chat:{shareable:false,admin_view:false,admin_join:false,help:false},manager_limits:{defaults:{at_once:20,failed_per_day:10,texts_per_day:200,tests_per_day:200,message_chars:65536,pictures:8,picture_mb:15,seconds:38,accept_percent:80,refuse_percent:90,earlier:4,keep_days:30},most:{at_once:50,failed_per_day:1000,texts_per_day:10000,tests_per_day:10000,message_chars:65536,pictures:8,picture_mb:15,seconds:38,accept_percent:100,refuse_percent:100,earlier:4,keep_days:365}},manager_incoming_message:{enabled:false,criteria:''},message_visibility:{mode:'manual'},closing_message:{notification_guidance:'Saved closing'},closing_protocol:{flags:['complete'],notification_target_words:5},voice_output:{enabled:false,voice:'af_heart'},voice_catalog:[{id:'af_heart',name:'Heart',group:'English'}]};
   const widget={revision:5,config:{enabled:false,new_guests_per_day:7,allowed_origins:['https://example.com']}};
   window.fixture={agent,widget,writes:[],fail:false,reviewsFail:true};
   const request=async(url,method='GET',body)=>{
    if(url==='/models/agents/one/main-chat')throw Error('Main Chat outside fixture');
    if(url==='/models/agents/one/short-name/check'){fixture.checks=(fixture.checks||0)+1;return body.short_name==='taken'?{free:false,reason:'This name is taken.'}:{free:true};}
    if(url==='/models/agents/one/short-name'&&method==='PUT'){fixture.renamed=body;agent.short_name=body.short_name;return {short_name:body.short_name,findable:false};}
    if(url==='/agents/one/capability-ladder'&&method==='PUT'){fixture.ladder=body;return {capability_levels:body.ladder};}
    if(url==='/agents/one/chat-images'&&method==='GET')return {images:[{id:'1'.repeat(32),src:'/chat-images/one/'+'1'.repeat(32)+'.svg',in_use:false}]};
    if(url==='/models/agents/one/review-test'&&method==='POST'){fixture.trial=body;if(body.message==='down')throw Error('Too many test messages today');return {verdict:body.message==='light blue'?'acceptable':body.message==='broken'?null:'unacceptable',failure:'No model gave a verdict',decision:body.message==='broken'?undefined:body.message==='light blue'?{model:'jev',choice:'acceptable',confidence:0.97}:{model:'jev',choice:'unacceptable',confidence:0.61,left_open:'the decision model was not sure'}};}
    if(url.startsWith('/models/agents/one/reviews')){
     (fixture.reviews??=[]).push(method+' '+url+(body?' '+JSON.stringify(body):''));
     if(fixture.reviewsFail){fixture.reviewsFail=false;throw Error('offline');}
     if(method==='POST'){fixture.marked=body.wrong;return {id:9,wrong:body.wrong};}
     const counts={accepted:41,refused:3,failed:1,not_reviewed:2,wrong:0};
     if(url.endsWith('?before=7'))return {days:30,counts,next:null,messages:[{id:6,at:1798000000,status:'unacceptable',by:'text',confidence:null,failure:null,wrong:true,message:{session_id:'old',text:null,cut:false,sender:null}}]};
     return {days:30,counts,next:7,messages:[
      {id:9,at:1798300000,status:'unacceptable',by:'decision',confidence:0.96,failure:null,wrong:false,message:{session_id:'chat 1',text:'<b>Write</b> a poem about '+'averyveryverylongword'.repeat(12)+'\n'+'and another line. '.repeat(30),cut:true,sender:'Maria'}},
      {id:8,at:1798200000,status:'unacceptable',by:'text',confidence:null,failure:null,wrong:false,message:null},
      {id:7,at:1798100000,status:'review_error',by:null,confidence:null,failure:'No model gave a verdict in time',wrong:false,message:{session_id:'chat 2',text:'Sizes?',cut:false,sender:null}}]};
    }
    if(url==='/agents/one/shared-people')return {people:fixture.people||0,chats:2};
    const embed=url==='/agents/one/embed';if(!embed&&url!=='/models/agents/one/identity')throw Error('Unscoped route '+url);
    if(method==='GET')return structuredClone(embed?widget:agent);
    fixture.writes.push({url,body:structuredClone(body)});if(fixture.fail){fixture.fail=false;throw Error('stale revision');}
    if(embed){if(body.expected_revision!==widget.revision)throw Error('wrong widget revision');Object.assign(widget,{revision:widget.revision+1,config:structuredClone(body.config)});return structuredClone(widget);}
    if(body.revision!==agent.revision)throw Error('wrong agent revision');const {revision,...patch}=body;Object.assign(agent,structuredClone(patch));if('default_execution_mode' in patch){agent.default_execution_mode_saved=patch.default_execution_mode!=='';if(!patch.default_execution_mode)agent.default_execution_mode='ask';}agent.revision++;return structuredClone(agent);
   };
   window.remount=async()=>{await renderIdentity(document.querySelector('#host'),request,{agentId:'one'});};await remount();
  },light);
  const titles=['Profile','Website chat widget','Shared conversations','Duplicate tool results','Instructions','Lifetime/budget retention','Chat modes','Review incoming messages','Final response','Voice output','Welcome','Chat configurator','Chat designer'];
  const rowFor=title=>page.locator('.spl-row',{hasText:title}).first();
  const openRow=async title=>{
   await rowFor(title).click();
   await page.waitForFunction(()=>{const menu=document.querySelector('.spl-menu');const detail=document.querySelector('.spl-detail');return detail&&!detail.hidden&&menu&&menu.hidden;});
  };
  const backToList=async()=>{
   await page.locator('.spl-back').click();
   await page.waitForFunction(()=>{const menu=document.querySelector('.spl-menu');return document.querySelector('.spl-detail').hidden&&!menu.hidden;});
  };
  const toList=async()=>{if(await page.evaluate(()=>!document.querySelector('.spl-detail').hidden))await backToList();};
  assert.equal(await page.locator('.spl-row').count(),titles.length);
  assert.equal(await page.locator('.spl-menu .spl-title').first().textContent(),'Profile');
  // Each category opens its own panel, back returns focus to its row, and opening never writes.
  for(const title of titles){
   await openRow(title);
   assert.equal(await page.locator('.spl-detail-body').evaluate(node=>node.children.length>0),true);
   await backToList();
   assert.equal(await rowFor(title).evaluate(node=>node===document.activeElement),true);
  }
  assert.equal(await page.evaluate(()=>fixture.writes.length),0);
  // The avatar colour row refuses a bad hex and saves a good one through the identity update.
  await openRow('Profile');
  const colourField=page.locator('[data-field="avatar_color"]');
  assert.equal(await colourField.inputValue(),'#1D4ED8');
  const writesBeforeColour=await page.evaluate(()=>fixture.writes.length);
  await colourField.fill('#zzzzzz');await page.evaluate(()=>document.activeElement.blur());
  await page.waitForFunction(()=>{const field=document.querySelector('[data-field="avatar_color"]');return field.value==='#1D4ED8'&&/Enter an avatar colour like #1D4ED8/.test(field.closest('.cfr-row').querySelector('.cfr-error').textContent);});
  assert.equal(await page.evaluate(()=>fixture.writes.length),writesBeforeColour);
  await colourField.fill('#1d4ed8');await page.evaluate(()=>document.activeElement.blur());
  await page.waitForFunction(()=>fixture.agent.avatar_color==='#1D4ED8');
  assert.equal(await page.evaluate(()=>fixture.writes.at(-1).body.avatar_color),'#1D4ED8');
  assert.equal(await page.locator('.identity-avatar').evaluate(node=>node.style.backgroundColor),'rgb(29, 78, 216)');
  // The short name: a taken one cannot be saved, a free one asks first, and the links follow it.
  const shortName=page.locator('[data-field="short_name"]'),shortBox=page.locator('.identity-short-name'),rename=page.getByRole('button',{name:'Change short name',exact:true});
  assert.match(await shortBox.locator('code').textContent(),/\/a\/fixture\/mcp$/);assert.equal(await rename.isVisible(),false);
  await shortName.fill('taken');await shortBox.getByText('This name is taken.').waitFor();assert.equal(await rename.isDisabled(),true);
  await shortName.fill('Basil-Ember');await shortBox.getByText('“basil-ember” is free.').waitFor();
  assert.match(await shortBox.locator('code').textContent(),/\/a\/basil-ember\/mcp$/);
  if(process.env.SHOT){await shortName.scrollIntoViewIfNeeded();await page.screenshot({path:process.env.SHOT+'name'+page.viewportSize().width+'.png'});}
  await rename.click();const renaming=page.getByRole('dialog',{name:/Change the short name/});
  assert.match(await renaming.innerText(),/stop working at once[\s\S]*has to connect again/);
  await renaming.getByRole('button',{name:'Cancel'}).click();assert.equal(await page.evaluate(()=>fixture.renamed),undefined);
  await rename.click();await renaming.getByRole('button',{name:'Change name',exact:true}).click();
  await shortBox.getByText('Saved. Give people the new link.').waitFor();
  assert.deepEqual(await page.evaluate(()=>fixture.renamed),{short_name:'basil-ember'});assert.equal(await shortName.inputValue(),'basil-ember');
  // An avatar picture takes the initial's place, keeps the colour under it, and can be taken off again.
  const picture=page.locator('[data-field="avatar_image"]'),avatar=page.locator('.identity-avatar');
  assert.equal(await avatar.textContent(),'F');
  await picture.locator('.cd-image-tile').click();await picture.getByRole('button',{name:'Image 1',exact:true}).click();
  await page.waitForFunction(()=>/^\/chat-images\/one\/1+\.svg$/.test(fixture.agent.avatar_image||''));
  await page.waitForFunction(()=>{const node=document.querySelector('.identity-avatar');return node.textContent===''&&/url\(.*1\.svg/.test(node.style.backgroundImage)&&node.style.backgroundColor==='rgb(29, 78, 216)';});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,'no sideways scroll');
  await picture.locator('.cd-image-tile').click();await picture.getByRole('button',{name:'No image',exact:true}).click();
  await page.waitForFunction(()=>fixture.agent.avatar_image===''&&document.querySelector('.identity-avatar').textContent==='F');
  await toList();
  assert.equal(await page.locator('.spl-toggle-slot .conn-toggle-wrap').count(),0);
  // Only a phone claims the back press; a desktop open leaves the page's history alone.
  if(!touch){
   await openRow('Chat modes');
   assert.equal(await page.evaluate(()=>Boolean(history.state&&history.state.webagentBack)),false);
   await backToList();
  }
  await openRow('Review incoming messages');
  const reviewPanel=page.locator('.spl-detail-body');
  const writesBeforeReview=await page.evaluate(()=>fixture.writes.length);
  await page.locator('.spl-toggle-slot .conn-toggle-wrap').click();
  assert.equal(await page.getByLabel('Enable incoming-message review',{exact:true}).isChecked(),false);
  assert.match(await reviewPanel.innerText(),/Enter an acceptance prompt/);
  assert.equal(await page.getByLabel('Acceptance prompt',{exact:true}).evaluate(node=>node===document.activeElement),true);
  assert.equal(await page.evaluate(()=>fixture.writes.length),writesBeforeReview);
  await page.getByLabel('Acceptance prompt',{exact:true}).fill('Accept relevant requests');
  await page.getByLabel('Reply to a refused message',{exact:true}).fill(' Ask us about clothes. ');
  await page.getByText('Let messages through when no review model answers',{exact:true}).scrollIntoViewIfNeeded();
  await page.getByLabel('Pictures and long files',{exact:true}).selectOption({label:'Refuse them'});
  for(const name of ['Reply to a refused message','Let messages through when no review model answers','Pictures and long files']){const box=await page.getByLabel(name,{exact:true}).boundingBox();assert.ok(box.x>=0&&box.x+box.width<=page.viewportSize().width,name+' '+JSON.stringify(box));}
  if(process.env.SHOT)await page.screenshot({path:process.env.SHOT+page.viewportSize().width+'.png'});
  // Every limit shows its default and its most; a higher number is marked as invalid.
  const limits=page.getByRole('group',{name:'Review limits'}).or(page.locator('[aria-label="Review limits"]')).first(),atOnce=page.getByLabel('Reviews at once',{exact:true});
  assert.match(await limits.innerText(),/Reviews at once[\s\S]*Default 20, at most 50\.[\s\S]*Certainty to refuse[\s\S]*Days the list below goes back/);
  assert.equal(await atOnce.inputValue(),'20');
  await atOnce.fill('70');await atOnce.blur();assert.equal(await atOnce.getAttribute('aria-invalid'),'true');await page.getByRole('button',{name:'Save review settings'}).click();await page.getByText('Reviews at once must be a whole number from 1 to 50').first().waitFor();await atOnce.fill('50');await atOnce.blur();assert.equal(await atOnce.getAttribute('aria-invalid'),null);
  await page.getByLabel('Earlier messages the reviewer sees',{exact:true}).fill('0');await page.getByLabel('Earlier messages the reviewer sees',{exact:true}).blur();
  for(const input of await limits.locator('input').all()){const box=await input.boundingBox();assert.ok(box.x>=0&&box.x+box.width<=page.viewportSize().width,JSON.stringify(box));}
  if(process.env.SHOT){await limits.scrollIntoViewIfNeeded();await page.screenshot({path:process.env.SHOT+'limits'+page.viewportSize().width+(light?'light':'dark')+'.png'});}
  // Tries the prompt as typed, before it is saved, and saves nothing.
  const test=page.getByRole('button',{name:'Test',exact:true}),outcome=page.locator('.review-trial-outcome');
  await test.click();await page.getByText('Enter a message to test',{exact:true}).waitFor();
  await page.getByLabel('Earlier visitor message (optional)',{exact:true}).fill('Any shirts?');
  await page.getByLabel('The agent’s reply to it (optional)',{exact:true}).fill('Yes. Which colour?');
  for(const [text,shown] of [['light blue',/^Accepted.*The decision model decided\. jev was 97% sure of “acceptable”\.$/],['a poem',/^Refused.*The text model decided, because the decision model was not sure\. jev was 61% sure/],['broken',/^No verdict: the review failed \(No model gave a verdict\)/]]){
   await page.getByLabel('Message to test',{exact:true}).fill(text);await test.click();
   await page.waitForFunction(source=>new RegExp(source).test(document.querySelector('.review-trial-outcome').textContent),shown.source);
  }
  assert.deepEqual(await page.evaluate(()=>fixture.trial),{criteria:'Accept relevant requests',limits:{at_once:50,earlier:0},message:'broken',earlier:[{from:'visitor',text:'Any shirts?'},{from:'agent',text:'Yes. Which colour?'}]});
  await page.getByLabel('Message to test',{exact:true}).fill('down');await test.click();await page.getByText('Too many test messages today',{exact:true}).waitFor();
  assert.equal(await outcome.textContent(),'');
  await test.scrollIntoViewIfNeeded();{const box=await test.boundingBox();assert.ok(box.x>=0&&box.x+box.width<=page.viewportSize().width&&box.height>=28,JSON.stringify(box));}
  if(process.env.SHOT)await page.screenshot({path:process.env.SHOT+'trial'+page.viewportSize().width+'.png'});
  // The owner's list is read once it comes into view; a failed read can be tried again.
  const reviewed=page.locator('.review-outcomes'),rows=page.locator('.review-outcome');
  await reviewed.scrollIntoViewIfNeeded();await reviewed.getByText('Reviewed messages could not be loaded: offline',{exact:true}).waitFor();
  await reviewed.getByRole('button',{name:'Try again',exact:true}).click();await rows.nth(2).waitFor();
  assert.equal(await page.locator('.review-outcomes-counts').textContent(),'Last 30 days: 41 accepted, 3 refused, 1 failed, 2 let through without review.');
  assert.match(await rows.nth(0).innerText(),/Refused · .*\n<b>Write<\/b> a poem[\s\S]*Decision model, 96% sure · Open the chat of Maria/);
  assert.equal(await rows.nth(0).getByRole('link').getAttribute('href'),'/app?session_id=chat%201');
  // A private chat: the time and the result, nothing to open and nothing to mark.
  assert.match(await rows.nth(1).innerText(),/Refused · [\s\S]*Message not shown: the chat is private, archived or deleted\./);
  assert.deepEqual([await rows.nth(1).getByRole('link').count(),await rows.nth(1).getByRole('button').count()],[0,0]);
  assert.match(await rows.nth(2).innerText(),/Review failed \(No model gave a verdict in time\)[\s\S]*Sizes\?/);
  assert.equal(await rows.nth(2).getByRole('button').count(),0);
  await rows.nth(0).getByRole('button',{name:'This was wrong',exact:true}).click();
  await rows.nth(0).getByText('You or a colleague marked this refusal as wrong.',{exact:true}).waitFor();
  assert.match(await page.locator('.review-outcomes-counts').textContent(),/3 refused \(1 marked as wrong\)/);
  await page.evaluate(()=>{fixture.reviewsFail=true;});await rows.nth(0).getByRole('button',{name:'Take back',exact:true}).click();
  await rows.nth(0).getByText('offline',{exact:true}).waitFor();
  await rows.nth(0).getByRole('button',{name:'Take back',exact:true}).click();await rows.nth(0).getByRole('button',{name:'This was wrong',exact:true}).waitFor();
  assert.equal(await page.evaluate(()=>fixture.marked),false);
  await reviewed.getByRole('button',{name:'Show older messages',exact:true}).click();await rows.nth(3).waitFor();
  assert.match(await rows.nth(3).innerText(),/The text of this message is no longer kept\./);
  assert.equal(await reviewed.getByRole('button',{name:'Show older messages',exact:true}).isVisible(),false);
  for(const part of await reviewed.locator('.review-outcome, .review-outcome button, .review-outcome a').all()){const box=await part.boundingBox();assert.ok(box.x>=0&&box.x+box.width<=page.viewportSize().width,JSON.stringify(box));}
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'the list stays inside the page');
  if(process.env.SHOT){await rows.nth(1).scrollIntoViewIfNeeded();await page.screenshot({path:process.env.SHOT+'reviewed'+page.viewportSize().width+(light?'light':'dark')+'.png'});}
  assert.equal(await page.evaluate(()=>fixture.writes.length),writesBeforeReview);
  await page.getByRole('button',{name:'Save review settings',exact:true}).click();await page.waitForFunction(()=>fixture.agent.manager_incoming_message.criteria==='Accept relevant requests');
  assert.equal(await page.evaluate(()=>fixture.agent.manager_incoming_message.enabled),false);
  assert.deepEqual(await page.evaluate(()=>[fixture.agent.manager_incoming_message.rejection,fixture.agent.manager_incoming_message.allow_unreviewed,fixture.agent.manager_incoming_message.attachments]),['Ask us about clothes.',false,'refuse']);
  // Only what differs from the default is stored.
  assert.deepEqual(await page.evaluate(()=>fixture.agent.manager_incoming_message.limits),{at_once:50,earlier:0});
  await page.locator('.spl-toggle-slot .conn-toggle-wrap').click();await page.waitForFunction(()=>fixture.agent.manager_incoming_message.enabled);
  await page.evaluate(()=>fixture.fail=true);await page.locator('.spl-toggle-slot .conn-toggle-wrap').click();
  await page.waitForFunction(()=>document.querySelector('.spl-toggle-slot input[type=checkbox]').checked===true);
  assert.match(await reviewPanel.innerText(),/Save failed: stale revision/);
  await toList();
  await openRow('Website chat widget');
  await page.locator('.spl-toggle-slot .conn-toggle-wrap').click();
  assert.equal(await page.evaluate(()=>fixture.widget.config.enabled),false);
  await page.getByRole('button',{name:'Save widget settings',exact:true}).click();await page.waitForFunction(()=>fixture.widget.config.enabled);assert.equal(await page.evaluate(()=>fixture.writes.at(-1).body.expected_revision),5);assert.deepEqual(await page.evaluate(()=>Object.keys(fixture.widget.config).sort().concat(fixture.widget.config.new_guests_per_day)),['allowed_origins','enabled','new_guests_per_day',7]);
  await toList();
  await openRow('Shared conversations');
  // The shared switch hides its checkbox; press the visible switch.
  const sharing=page.locator('label.conn-toggle-wrap:has([aria-label="Allow sharing chats"])'),saveSharing=page.getByRole('button',{name:'Save shared-chat policy',exact:true});
  await sharing.click();await saveSharing.click();await page.waitForFunction(()=>fixture.agent.shared_chat.shareable);
  // Turning it off says who loses access first; refused, nothing is saved.
  await page.evaluate(()=>{fixture.people=3;});
  const writesBeforeOff=await page.evaluate(()=>fixture.writes.length);
  await sharing.click();await saveSharing.click();
  const question=page.getByRole('dialog',{name:'Turn off sharing?'});
  assert.match(await question.innerText(),/3 people in 2 chats lose access until you turn this on again\./);
  await question.getByRole('button',{name:'Cancel',exact:true}).click();
  await page.waitForFunction(()=>/Sharing stays on/.test(document.querySelector('.cfr-form-state[data-state=error]')?.textContent||''));
  assert.equal(await page.evaluate(()=>fixture.writes.length),writesBeforeOff);
  await saveSharing.click();await question.getByRole('button',{name:'Turn off',exact:true}).click();
  await page.waitForFunction(()=>fixture.agent.shared_chat.shareable===false);
  // With nobody in its chats there is nothing to ask.
  await page.evaluate(()=>{fixture.people=0;});
  await sharing.click();await saveSharing.click();await page.waitForFunction(()=>fixture.agent.shared_chat.shareable);
  await sharing.click();await saveSharing.click();await page.waitForFunction(()=>fixture.agent.shared_chat.shareable===false);
  await toList();
  await openRow('Chat modes');
  // Never chosen: the menu shows the app-wide default by its mode's name, so choosing Ask really saves Ask.
  const modeMenu=page.locator('[data-field="default_execution_mode"]');
  assert.equal(await modeMenu.inputValue(),'');assert.equal(await modeMenu.locator('option').first().textContent(),'App-wide default (Auto)');
  assert.equal(await page.locator('[data-field="own_chat_default_mode"]').isHidden(),true);
  await modeMenu.selectOption('ask');await page.waitForFunction(()=>fixture.agent.default_execution_mode==='ask'&&fixture.agent.default_execution_mode_saved===true);
  await modeMenu.selectOption('');await page.waitForFunction(()=>fixture.agent.default_execution_mode_saved===false&&fixture.writes.at(-1).body.default_execution_mode==='');
  await modeMenu.selectOption('ask');await page.waitForFunction(()=>fixture.agent.default_execution_mode_saved===true);
  await page.locator('[data-mode-id="ask"] summary').click();await page.locator('[data-mode-id="ask"] [data-mode-field="prompt"]').fill('Updated prompt');await page.locator('[data-mode-id="ask"] [data-mode-card-save]').click();await page.waitForFunction(()=>fixture.agent.execution_modes[0].prompt==='Updated prompt');
  await toList();
  await openRow('Final response');
  await page.getByLabel('Notification guidance',{exact:true}).fill('Updated closing');await page.locator('.spl-detail-body').getByRole('button',{name:'Save',exact:true}).click();await page.waitForFunction(()=>fixture.agent.closing_message.notification_guidance==='Updated closing');
  await page.locator('label:has([data-final-key="require_flag"]) .conn-toggle-track').click();await page.waitForFunction(()=>fixture.agent.closing_message.require_flag===false);
  assert.equal(await page.evaluate(()=>fixture.agent.closing_message.notification_guidance),'Updated closing');
  await page.locator('label:has([data-final-key="promote_all"]) .conn-toggle-track').click();await page.waitForFunction(()=>fixture.agent.message_visibility.mode==='auto');
  await page.locator('label:has([data-final-key="promote_all"]) .conn-toggle-track').click();await page.waitForFunction(()=>fixture.agent.message_visibility.mode==='manual');
  await page.locator('label:has([data-final-key="require_notification"]) .conn-toggle-track').click();await page.waitForFunction(()=>fixture.agent.closing_message.enabled===false);
  assert.equal(await page.getByLabel('Notification guidance',{exact:true}).isVisible(),false);
  await page.locator('label:has([data-final-key="require_notification"]) .conn-toggle-track').click();await page.waitForFunction(()=>fixture.agent.closing_message.enabled===true&&fixture.agent.closing_message.require_notification===true);
  await page.evaluate(()=>remount());
  assert.equal(await page.locator('.spl-row').count(),titles.length);
  await openRow('Chat modes');assert.equal(await page.locator('[data-field="default_execution_mode"]').inputValue(),'ask');await toList();
  // The agent's own chat setting comes first, and the page says so.
  await page.evaluate(()=>{fixture.agent.own_chat_default_mode='auto';return remount();});
  await openRow('Chat modes');assert.match(await page.locator('[data-field="own_chat_default_mode"]').textContent(),/start new chats in Auto, which comes before this choice/);await toList();
  await page.evaluate(()=>{fixture.agent.own_chat_default_mode=null;return remount();});
  await openRow('Final response');assert.equal(await page.getByLabel('Notification guidance',{exact:true}).textContent(),'Updated closing');assert.equal(await page.locator('[data-final-key="require_flag"]').isChecked(),false);await toList();
  if(touch){
   const before=await page.evaluate(()=>pulses.length);
   await rowFor('Shared conversations').tap();
   await page.waitForFunction(()=>!document.querySelector('.spl-detail').hidden&&document.querySelector('.spl-menu').hidden);
   assert.equal(await page.evaluate(()=>pulses.length),before+1);
   // The way back is a touch control too: one tap, one request.
   await page.locator('.spl-back').tap();
   await page.waitForFunction(()=>document.querySelector('.spl-detail').hidden&&!document.querySelector('.spl-menu').hidden);
   assert.equal(await page.evaluate(()=>pulses.length),before+2);
   // The phone's back press returns to the list instead of leaving the page.
   await openRow('Chat modes');
   assert.equal(await page.evaluate(()=>Boolean(history.state&&history.state.webagentBack)),true);
   await page.evaluate(()=>history.back());
   await page.waitForFunction(()=>document.querySelector('.spl-detail').hidden&&!document.querySelector('.spl-menu').hidden);
   assert.equal(await page.evaluate(()=>window.__alive===true),true);
   assert.equal(await page.evaluate(()=>window.__unclaimed),0);
  }
  // Switching pages starts the new page at the top; a pinned tab header stays pinned above it.
  await toList();
  await page.evaluate(() => {
   const host = document.querySelector('#host');
   const scroller = document.createElement('div');
   scroller.id = 'main-panel';
   // app.css pins #main-panel to position:relative; the fixture needs a real scroller.
   const style = document.createElement('style');
   style.textContent = '#main-panel{position:fixed!important;inset:0!important;width:auto!important;overflow:auto!important}';
   document.head.append(style);
   const lead = document.createElement('div');
   lead.style.height = '300px';
   const stick = document.createElement('div');
   stick.id = 'fixture-stick';
   stick.style.cssText = 'position:sticky;top:-1px;height:80px;background:var(--bg-0)';
   const panel = document.createElement('div');
   const tail = document.createElement('div');
   tail.style.height = '1200px';
   panel.append(host, tail);
   scroller.append(lead, stick, panel);
   document.body.append(scroller);
  });
  const scrollState = () => page.evaluate(() => {
   const scroller = document.querySelector('#main-panel'), top = scroller.getBoundingClientRect().top;
   const at = selector => document.querySelector(selector).getBoundingClientRect().top - top;
   return {scrollTop: scroller.scrollTop, pageTop: at('#host'), detailTop: at('.spl-detail'), stickTop: at('#fixture-stick')};
  });
  const scrollRowsTo = value => page.evaluate(v => { document.querySelector('#main-panel').scrollTop = v; }, value);
  await scrollRowsTo(100);
  await openRow('Shared conversations');
  assert.equal((await scrollState()).scrollTop, 0);
  await backToList();
  await scrollRowsTo(600);
  const beforeOpen = await scrollState();
  // A plain DOM click keeps the scroll where it is; a pointer click would scroll the row into view first.
  await page.evaluate(() => [...document.querySelectorAll('.spl-row')].find(row => row.textContent.trim().startsWith('Chat modes')).click());
  await page.waitForFunction(()=>!document.querySelector('.spl-detail').hidden&&document.querySelector('.spl-menu').hidden);
  const openedPage = await scrollState();
  assert.ok(Math.abs(beforeOpen.stickTop) <= 1, JSON.stringify({beforeOpen}));
  assert.ok(openedPage.scrollTop > 0 && Math.abs(openedPage.stickTop) <= 1, JSON.stringify({beforeOpen, openedPage}));
  assert.ok(Math.abs(openedPage.pageTop - (openedPage.stickTop + 80)) < 2);
  assert.ok(openedPage.detailTop - openedPage.pageTop >= 0 && openedPage.detailTop - openedPage.pageTop < 20);
  await page.evaluate(() => document.querySelector('.spl-back').click());
  await page.waitForFunction(()=>document.querySelector('.spl-detail').hidden&&!document.querySelector('.spl-menu').hidden);
  const closedPage = await scrollState();
  assert.ok(Math.abs(closedPage.stickTop) <= 1);
  assert.ok(Math.abs(closedPage.pageTop - (closedPage.stickTop + 80)) < 2);
  await page.evaluate(() => { document.body.append(document.querySelector('#host')); document.querySelector('#main-panel').remove(); });
  await toList();
  await page.evaluate(async()=>{fixture.agent.can_manage=false;await remount();});
  assert.equal(await page.locator('[data-register-section="website-chat-widget"]').count(),0);
  // Without manage rights the widget, Instructions and Welcome sections are not shown.
  assert.equal(await page.locator('.spl-row').count(),titles.length-3);
  await openRow('Chat modes');assert.equal(await page.locator('[data-field="default_execution_mode"]').isDisabled(),true);await toList();
  await openRow('Review incoming messages');assert.equal(await page.getByLabel('Enable incoming-message review',{exact:true}).isDisabled(),true);await toList();
  await openRow('Final response');assert.equal(await page.getByLabel('Notification guidance',{exact:true}).getAttribute('contenteditable'),'false');await toList();
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  if(touch)assert.equal(await page.evaluate(()=>innerWidth===390&&matchMedia('(pointer: coarse)').matches),true);
  // A back press the phone did not claim would have reloaded the page instead.
  if(touch)assert.equal(await page.evaluate(()=>window.__unclaimed),0);
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Identity settings register: twelve categories, one panel at a time, focus returns to the row, touch pulse per tap, review validation focus, explicit saves, revision fences, shared policy, modes, promotion, closing, remount persistence, read-only, both themes.');
}finally{await browser?.close();await new Promise(r=>server.close(r));}
