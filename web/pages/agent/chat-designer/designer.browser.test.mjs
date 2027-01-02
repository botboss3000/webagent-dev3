// Browser fixture: Identity → Chat Designer against a stubbed chat-config/web API. It runs the real
// designer.js, its option model, the sample chat and the save pill in Chromium at phone and desktop
// width: a part's options open from the component row and from a press on the sample, Common holds one
// value until a layout's box splits the row, every edit stays a draft until Save sends one patch with
// its loaded revision, a template replaces the draft, and a 409 keeps the draft until Reload.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','components/config-rows/config-rows.css','chat/chat.css','chat/header/header.css','chat/composer/composer.css'];
const LOOKS={looks:[{id:'night',label:'Night',patch:{composer:{common:{surface:{style:'glass'}}}}}]};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  if(u==='/config/web/looks.json'){res.setHeader('content-type','application/json');res.end(JSON.stringify(LOOKS));return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {renderChatDesigner}=await import('/web/pages/agent/chat-designer/designer.js');
   const layers=v=>Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,structuredClone(v)]));
   const base={'bubble.user':{user:{surface:{fill:'tint_strong',radius_px:18}}},composer:{surface:{style:'flat'},idle:{rows:{'2':{left:['chat-options'],center:['input'],right:['send']}}}},
    header:{rows:[{left:[],center:[],right:['session-title']},{left:[],center:[],right:['share','request-help','people']},{left:[],center:[],right:[]}]}};
   const merge=(t,p)=>{if(p===undefined)return t;if(p===null||typeof p!=='object'||Array.isArray(p))return p;const out={...(t&&typeof t==='object'&&!Array.isArray(t)?t:{})};for(const [k,v] of Object.entries(p)){if(v===null)delete out[k];else out[k]=merge(out[k],v);}return out;};
   const state={web:{revision:2,overlay:{}},calls:[]};
   window.stub=state;
   const webView=()=>structuredClone({overlay:state.web.overlay,revision:state.web.revision,warnings:[],
    inherited:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,layers(t)])),styles:{}},
    effective:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,merge(merge(t,state.web.overlay[n]?.common),l==='common'?undefined:state.web.overlay[n]?.[l])]))])),styles:{}}});
   const request=async(url,method='GET',body)=>{
    await new Promise(r=>setTimeout(r,10));
    if(!url.endsWith('/chat-config/web'))throw Object.assign(Error('Unscoped route '+url),{status:404});
    if(method==='GET')return webView();
    state.calls.push({method,body:structuredClone(body)});
    if(body.expected_revision!==state.web.revision)throw Object.assign(Error('changed'),{status:409});
    state.web.overlay=merge(state.web.overlay,body.patch);state.web.revision++;
    return webView();
   };
   const host=document.querySelector('#host');
   const register={stage:host};
   renderChatDesigner(register.stage,request,{agentId:'one',canManage:true});
  });
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  // Each step waits for the state it needs, never for a fixed time: on a loaded machine a fixed sleep
  // runs short (the designer's own settle timers fire late), and that made this fixture flaky.
  const until=async(check,message)=>{const end=Date.now()+8000;let last;
   for(;;){try{last=await check();if(last)return last;}catch(error){last=error;}
    if(Date.now()>end)assert.fail((message||'condition')+' never held: '+(last instanceof Error?last.message:JSON.stringify(last)));await wait(25);}};
  // The sample has redrawn after the last edit (designer.js keeps it aria-busy until then).
  const idle=()=>page.locator('.cd-device:not([aria-busy])').waitFor({state:'attached'});
  // A box that has stopped moving: smooth scrolls, sheet slides and the designer's 220 ms settle are over.
  const still=async locator=>{await idle();return until(async()=>{const a=await locator.boundingBox();await wait(250);const b=await locator.boundingBox();
   return a&&b&&['x','y','width','height'].every(k=>Math.abs(a[k]-b[k])<0.5)&&b;},'a still box');};
  // The save pill while it holds unsaved changes; over a phone's sheet it is lifted out of the page.
  const shelf=page.locator('.save-pill.has-changes:not([hidden])');
  const pop=page.locator('.cd-pop');
  const parts=page.locator('.cd-part-select');
  // On a phone each of the three names and its dropdown share one line, and the longest name is not cut.
  const was=page.viewportSize();await page.setViewportSize({width:360,height:800});
  const pickers=await page.evaluate(()=>[...document.querySelectorAll('.cd-pickers .list-row:not([hidden])')].map(row=>{const name=row.querySelector('.list-title').getBoundingClientRect(),pick=row.querySelector('select').getBoundingClientRect();return [row.querySelector('.list-title').textContent,name.top<pick.bottom&&pick.top<name.bottom&&name.right<=pick.left,Math.round(pick.width)];}));
  assert.deepEqual(pickers,[['Template',true,204],['Controls',true,204],['Component',true,204]]);await page.setViewportSize(was);
  // Nothing picked: the options stay, showing the whole chat's.
  const shut=()=>until(async()=>await parts.inputValue()===''&&await pop.getAttribute('data-part')==='frame','nothing is picked');
  // A phone's sheet starts closed, and closes with every pick: its handle opens it.
  const unfold=async()=>{if(touch&&await pop.getAttribute('data-snap')==='folded'){await still(pop);await pop.locator('.cd-grip').click();await until(async()=>await pop.getAttribute('data-snap')==='low','the sheet opens');await still(pop);}};
  const save=async()=>{await idle();if(await parts.inputValue()){await page.keyboard.press('Escape');await shut();}
   const sent=await page.evaluate(()=>stub.calls.length);
   await shelf.locator('.save-pill-save').click();
   await until(()=>page.evaluate(n=>stub.calls.length>n,sent),'Save sends its patch');
   // Saved (Save goes with the draft) or refused (the conflict banner loses its hidden attribute).
   await until(async()=>await shelf.isHidden()||await page.locator('.cd-banner:not([hidden])').count()>0,'the save settles');await idle();};
  const openPart=async title=>{await idle();const value=await page.locator('.cd-part-select option',{hasText:title}).first().getAttribute('value');
   await parts.selectOption(value);await until(async()=>await pop.getAttribute('data-part')===value.split('|')[0],title+' is picked');await unfold();};
  const lastCall=()=>page.evaluate(()=>stub.calls.at(-1));
  const block=id=>pop.locator(`[data-option="${id}"]`);

  await page.waitForSelector('.cd-host .bubble-user',{timeout:15000});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
  // The sample is the real chat: agent Markdown renders through the chat's own message parts.
  await page.waitForSelector('.cd-host .bubble-agent h2',{timeout:8000});
  // No conflict yet: the banner is not on screen (its own [hidden] rule; this fixture has no page-compat.css).
  assert.equal(await page.locator('.cd-banner').isVisible(),false,'the conflict banner is hidden without a conflict');
  assert.equal(await page.locator('.cd-host .bubble-agent table').count()>0,true,'Markdown tables render');
  assert.equal(await page.locator('.cd-host .bubble-agent pre code').count()>0,true,'Markdown code blocks render');
  // No Preview label, and no card, frame or corners around the sample.
  assert.equal(await page.locator('.cd-host .chat-preview-badge').count(),0,'no Preview label');
  for(const sel of ['.cd-canvas','.cd-device']){
   const look=await page.locator(sel).evaluate(n=>{const c=getComputedStyle(n);return [c.backgroundColor,c.borderTopLeftRadius,c.borderTopWidth];});
   assert.deepEqual(look,['rgba(0, 0, 0, 0)','0px','0px'],sel+' is see-through and square');
  }

  // The whole chat's options show from the start: beside the sample, or a phone's closed sheet, with no message box.
  await until(async()=>await pop.locator('.cd-pop-titles').textContent()==='Chat configurations');
  if(touch)assert.equal(await pop.getAttribute('data-snap'),'folded','the phone starts with the sheet closed');
  // Closed, it is its handle and its heading's line, with the pill on that line and clear of the heading.
  if(touch){
   await still(pop);const [sheetBox,title,pill]=[await pop.boundingBox(),await pop.locator('.cd-heading').boundingBox(),await page.locator('.save-pill').boundingBox()];
   assert.ok(sheetBox.height<=70,'one line tall: '+sheetBox.height);
   assert.equal(await pop.evaluate(n=>getComputedStyle(n).borderTopWidth),'0px','the shared shelf draws no border');
   assert.ok(pill.y>=sheetBox.y&&pill.x>=title.x+title.width,'the pill stands beside the heading');
   assert.ok(Math.abs(pill.y+pill.height/2-title.y-title.height/2)<2,'on one line with it');
   // A tap on the heading opens it, as the handle does.
   await pop.locator('.cd-pop-titles').click();await until(async()=>await pop.getAttribute('data-snap')==='low','a tap on the heading opens the options');
   await still(pop);
  }
  assert.equal(await page.locator('.cd-composer').isVisible(),false,'no message box until something is picked');
  // Picking a component shows its options.
  await openPart('Your Messages');
  assert.equal(await pop.getAttribute('data-part'),'bubble-user');
  assert.equal(await pop.evaluate(n=>n.classList.contains('is-sheet')),touch,'a sheet on a phone only');
  assert.deepEqual(await pop.evaluate(n=>[n.classList.contains('shelf'),n.dataset.shelfSide||'',n.classList.contains('is-open')]),touch?[true,'bottom',true]:[false,'',false],'the phone sheet is the shared shelf');

  // Every option starts as one Common row; ticking Mobile splits it into two rows.
  const fill=block('bubble.user:user.surface.fill');
  assert.equal(await fill.locator('.cd-row').count(),1);
  await fill.locator('input[data-layer="mobile"]').first().check();
  await until(async()=>await fill.locator('.cd-row').count()===2);
  assert.equal(await fill.locator('.cd-row').count(),2,'Mobile gets its own row');
  await fill.locator('.cd-row').first().locator('select').first().selectOption('accent');
  await until(async()=>await shelf.locator('.save-pill-count').textContent()==='1');
  assert.equal(await shelf.locator('.save-pill-count').textContent(),'1');
  assert.equal(await page.evaluate(()=>stub.calls.length),0,'an edit sends nothing');
  await save();
  assert.deepEqual((await lastCall()).body,{patch:{'bubble.user':{mobile:{user:{surface:{fill:'accent'}}}}},expected_revision:2});

  // Ticking Common on the Mobile row makes its value everyone's: Common takes it, Mobile's own goes.
  await openPart('Your Messages');
  assert.equal(await fill.locator('.cd-row').count(),2,'the saved split shows as its own row');
  await fill.locator('.cd-row').first().locator('input[data-layer="common"]').check();
  await until(async()=>await fill.locator('.cd-row').count()===1);
  assert.equal(await fill.locator('.cd-row').count(),1);
  await page.keyboard.press('Escape');await shut();
  assert.equal(await pop.locator('.cd-pop-titles').textContent(),'Chat configurations','Escape goes back to the whole chat');
  await save();
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{common:{user:{surface:{fill:'accent'}}},mobile:null}});

  // The parts drop-down sits over the sample; a pick lights the part and opens its options.
  assert.ok(await page.evaluate(()=>document.querySelector('.cd-part-select').getBoundingClientRect().bottom<=document.querySelector('.cd-canvas').getBoundingClientRect().top+1),'the parts drop-down is above the sample');
  await openPart('Message Box: Send');
  assert.equal(await pop.getAttribute('data-part'),'composer-control');
  await idle();
  const litNow=()=>page.evaluate(()=>{const c=document.querySelector('.cd-clip');const o=document.querySelector('.cd-outline.is-picked').getBoundingClientRect();
   const e=document.querySelector('.cd-host footer.composer [data-composer-control="send"]').getBoundingClientRect();return {hidden:c.hidden,dx:Math.abs(o.left-e.left),dy:Math.abs(o.top-e.top),value:document.querySelector('.cd-part-select').value};});
  // The outline follows the part once the sample has scrolled it into view.
  const lit=await until(async()=>{const v=await litNow();return !v.hidden&&v.dx<2&&v.dy<2&&v;}).catch(()=>litNow());
  assert.ok(!lit.hidden&&lit.dx<2&&lit.dy<2,'the picked part is lit '+JSON.stringify(lit));
  assert.equal(lit.value,'composer-control|send','the drop-down shows the picked part');
  await page.keyboard.press('Escape');await shut();
  await until(async()=>await page.locator('.cd-part-select').inputValue()==='');
  assert.equal(await page.locator('.cd-part-select').inputValue(),'','closing clears the drop-down');
  // A press on a message picks it: a soft pulsing, colour-turning glow, cut to the room between
  // the header and the message box, and the message is scrolled into that room.
  const message=page.locator('.cd-host .bubble-user').last();
  await still(message);await message.scrollIntoViewIfNeeded();await still(message);await message.click();await until(async()=>await pop.getAttribute('data-part')==='bubble-user');
  const glowNow=()=>page.evaluate(()=>{const clip=document.querySelector('.cd-clip');const c=clip.getBoundingClientRect();
   const head=document.querySelector('.cd-host .chat-panel-head').getBoundingClientRect();const foot=document.querySelector('.cd-host footer.composer').getBoundingClientRect();
   const els=document.querySelectorAll('.cd-host .bubble-user');const m=els[els.length-1].getBoundingClientRect();
   return {hidden:clip.hidden,animation:getComputedStyle(document.querySelector('.cd-outline.is-picked')).animationName,
    clipTop:c.top,clipBottom:c.bottom,head:head.bottom,foot:foot.top,top:m.top,bottom:m.bottom};});
  // The glow is drawn and the message has scrolled whole into the room between header and footer.
  const glow=await until(async()=>{const g=await glowNow();return !g.hidden&&g.animation==='cd-hue, cd-glow'&&g.clipTop>=g.head-1&&g.clipBottom<=g.foot+1
   &&g.top>=g.clipTop-1&&g.bottom<=g.clipBottom+1&&g;}).catch(()=>glowNow());
  assert.equal(glow.hidden,false,'the picked message glows');
  assert.equal(glow.animation,'cd-hue, cd-glow');
  assert.ok(glow.clipTop>=glow.head-1&&glow.clipBottom<=glow.foot+1,'the glow stays off the header and message box '+JSON.stringify(glow));
  assert.ok(glow.top>=glow.clipTop-1&&glow.bottom<=glow.clipBottom+1,'the picked message shows whole '+JSON.stringify(glow));
  if(touch)assert.equal(await pop.getAttribute('data-snap'),'folded','a press on the sample leaves the sheet closed');
  // The same message pressed again lets it go.
  await still(message);await message.click();await shut();
  await page.locator('.cd-clip').waitFor({state:'hidden'}).catch(()=>{});
  assert.equal(await page.locator('.cd-clip').isHidden(),true,'closing takes the glow away');

  const composer=page.locator('.cd-host .composer-surface, .cd-host footer.composer').first();
  await composer.scrollIntoViewIfNeeded();
  const box=await still(composer);
  await page.mouse.click(box.x+box.width-4,box.y+box.height/2);await until(async()=>await pop.getAttribute('data-part')==='composer');
  assert.equal(await pop.getAttribute('data-part'),'composer');
  await page.keyboard.press('Escape');await shut();
  // The first press on a control in the footer or header picks the whole bar; the next picks the control.
  const send=page.locator('.cd-host footer.composer [data-composer-control="send"]').first();
  const sendBox=await still(send);
  await page.mouse.click(sendBox.x+sendBox.width/2,sendBox.y+sendBox.height/2);
  await until(async()=>await pop.getAttribute('data-part')==='composer');
  assert.equal(await pop.getAttribute('data-part'),'composer','the first press picks the whole footer');
  // (A phone's sheet can sit over the stubbed footer here, so the second press goes to the control itself.)
  await send.dispatchEvent('click');
  await until(async()=>await pop.getAttribute('data-part')==='composer-control');
  assert.equal(await pop.getAttribute('data-part'),'composer-control','the second press picks the control');
  await page.keyboard.press('Escape');await shut();
  const headControl=page.locator('.cd-host .chat-panel-head [data-chat-control]').first();
  await headControl.scrollIntoViewIfNeeded();const headBox=await still(headControl);
  await page.mouse.click(headBox.x+headBox.width/2,headBox.y+headBox.height/2);
  await until(async()=>await pop.getAttribute('data-part')==='header');
  assert.equal(await pop.getAttribute('data-part'),'header','the first press picks the whole header');
  await headControl.dispatchEvent('click');
  await until(async()=>await pop.getAttribute('data-part')==='header-control');
  assert.equal(await pop.getAttribute('data-part'),'header-control','the second press picks the header control');
  await page.keyboard.press('Escape');await shut();

  // A look is a template of the parts it paints.
  await openPart('Message Box');await pop.locator('.cd-template[data-template="night"]').click();await shelf.waitFor();
  await save();
  assert.deepEqual((await lastCall()).body.patch,{composer:{common:{surface:{style:'glass'}}}});

  // Each part starts with its templates: App look, then the looks that paint it, cut to that part.
  await openPart('Message Box');
  assert.deepEqual(await pop.locator('.cd-template').allTextContents(),['App look','Basil & Ember','Brightwater Tutoring','Manager console',
   'Halftone Paper Co.','Marlow Hair Studio','Fernhill Animal Clinic','Juniper Hale','Ridgeline Outfitters','Northgate Lofts',
   'Paper Kite Press','Cedar & Pine Bookkeeping','Bayview Community Library','Kestrel Web Studio','Night']);
  assert.equal(await pop.locator('.cd-template[aria-checked="true"]').textContent(),'Night','the saved look reads as its template');
  await pop.locator('.cd-template[data-template="default"]').click();
  await until(async()=>await pop.locator('.cd-template[aria-checked="true"]').textContent()==='App look');
  assert.equal(await pop.locator('.cd-template[aria-checked="true"]').textContent(),'App look');
  assert.equal(await shelf.locator('.save-pill-count').textContent(),'1','App look clears the part');
  if(touch){
   // The save pill floats over the sheet, so Save stays in reach while it is open.
   await still(pop);
   const reach=await shelf.locator('.save-pill-save').evaluate(b=>{const r=b.getBoundingClientRect();return b.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));});
   assert.equal(reach,true,'Save is not under the sheet');
   assert.equal(await pop.getAttribute('data-snap'),'low');
   // The sheet reaches the window's foot, and its last option scrolls clear of the pill.
   assert.ok(await pop.evaluate(n=>Math.abs(n.getBoundingClientRect().bottom-innerHeight)<1),'the sheet reaches the foot');
   assert.ok(await pop.locator('.cd-pop-body').evaluate(n=>{const at=n.scrollTop;n.scrollTop=n.scrollHeight;const last=n.lastElementChild.getBoundingClientRect().bottom;n.scrollTop=at;
    return last<=document.querySelector('.save-pill').getBoundingClientRect().top;}),'the last option clears the pill');
   // The sheet lies over the sample, which keeps its size at every height; the picked message box is scrolled clear of it.
   const tall=()=>page.locator('.cd-device').evaluate(n=>[Math.round(n.getBoundingClientRect().height),Math.round(innerHeight*.7),n.style.height]);
   const whole=async when=>{const [now,css,own]=await tall();assert.ok(Math.abs(now-css)<=1&&!own,'the sample keeps its size, '+when+': '+now+' '+css);};
   await whole('low');const foot=await still(page.locator('.cd-host footer.composer')),sheetBox=await pop.boundingBox();
   assert.ok(foot.y>=0&&foot.y+foot.height<=sheetBox.y+1,'the picked part shows above the low sheet');
   // A swipe up on the handle makes the sheet tall; a swipe down brings it back; another closes it.
   // (The 25 ms steps pace the finger: the sheet reads its speed from them.)
   const swipe=async dy=>{const g=await still(pop.locator('.cd-grip'));const x=g.x+g.width/2,y=g.y+g.height/2;
    await page.mouse.move(x,y);await page.mouse.down();for(let i=1;i<=8;i++){await page.mouse.move(x,y+dy*i/8);await wait(25);}await wait(120);await page.mouse.up();};
   await swipe(-320);await until(async()=>await pop.getAttribute('data-snap')==='tall');assert.equal(await pop.getAttribute('data-snap'),'tall');await whole('tall');
   await swipe(300);await until(async()=>await pop.getAttribute('data-snap')==='low');assert.equal(await pop.getAttribute('data-snap'),'low');
   // Night is the saved look: Save goes with the draft before the swipe.
   await still(pop);await pop.locator('.cd-template[data-template="night"]').click();await shelf.waitFor({state:'hidden'});
   await swipe(400);await until(async()=>await pop.getAttribute('data-snap')==='folded','a swipe down from low closes the sheet');await whole('closed');
   assert.equal(await parts.inputValue(),'composer|','the part stays picked');
   await page.keyboard.press('Escape');await shut();
  }else{
   await pop.locator('.cd-template[data-template="night"]').click();
   await page.keyboard.press('Escape');await shut();
  }
  await shelf.waitFor({state:'hidden'}).catch(()=>{});
  assert.equal(await shelf.isHidden(),true,'the Night template puts the saved look back');
  if(touch)assert.equal(await page.locator('.save-pill.is-raised').count(),1,'the sheet lifts the pill');
  const template=page.locator('.cd-template-select');
  // Another tab saves first: a 409 shows the banner, and the draft stays until Reload.
  await page.evaluate(()=>{stub.web.revision+=5;});
  await template.selectOption('default');await shelf.waitFor();
  await save();
  assert.equal(await page.locator('.cd-banner').isVisible(),true);
  // The list opened by itself with the reason; Escape, or a press outside, closes it first.
  await page.keyboard.press('Escape');
  await page.locator('.cd-banner button',{hasText:'Reload'}).click();await page.locator('.cd-banner[hidden]').waitFor({state:'attached'});
  assert.equal(await page.locator('.cd-banner').isVisible(),false,'after Reload the banner is off screen again');
  await save();
  assert.deepEqual((await lastCall()).body,{patch:{'bubble.user':{common:null},composer:{common:null}},expected_revision:10},'Default clears the agent look; saving works again after reload');
  // The Profile page's whole-chat templates sit above the sample; one pick replaces the draft and
  // redraws the sample before Save, and every value it sets shows in the parts' pop-ups.
  assert.equal(await template.locator('option').count(),14,'the app default and the thirteen saved templates');
  assert.equal(await template.inputValue(),'default');
  const userBubble=page.locator('.cd-host .bubble-user').first();
  const before=await userBubble.evaluate(n=>getComputedStyle(n).paddingLeft);
  const callsBefore=await page.evaluate(()=>stub.calls.length);
  await template.selectOption('basil-ember');await idle();
  await until(async()=>await template.inputValue()==='basil-ember'
   &&await userBubble.evaluate(n=>getComputedStyle(n).paddingLeft)!==before);
  assert.equal(await template.inputValue(),'basil-ember');
  assert.notEqual(await userBubble.evaluate(n=>getComputedStyle(n).paddingLeft),before,'the sample redraws with the template before Save');
  assert.equal(await page.evaluate(()=>stub.calls.length),callsBefore,'picking a template sends nothing');
  await openPart('Your Messages');
  assert.equal(await block('bubble.user:user.surface.padding_px').locator('input').first().inputValue(),'10 14');
  assert.equal(await pop.locator('.cd-template[aria-checked="true"]').getAttribute('data-template'),'template:basil-ember');
  await block('bubble.user:user.surface.padding_px').locator('input').first().fill('6 20');
  await block('bubble.user:user.surface.padding_px').locator('input').first().press('Enter');
  await until(async()=>await pop.locator('.cd-template[aria-checked="true"]').count()===0);
  assert.equal(await pop.locator('.cd-template[aria-checked="true"]').count(),0,'an edit leaves the template');
  assert.equal(await pop.locator('.cd-template-custom').textContent(),'Custom');
  assert.equal(await template.evaluate(n=>n.selectedOptions[0].textContent),'Basil & Ember (changed)');
  await save();
  const sent=(await lastCall()).body.patch;
  assert.deepEqual(sent['bubble.user'].common.user.surface.padding_px,[6,20]);
  assert.ok(sent.header&&sent.composer&&sent.controls,'the template\'s other parts go in the same save');
  // Back to the app's look, saved, so the footer's layout starts from the app's rows.
  await template.selectOption('default');await shelf.waitFor();
  await save();
  await openPart('Message Box');
  // The footer has a Design and a Content mode. Content turns the sample's footer into its grid: a
  // cell takes a control, a placed control opens its own options, and Back steps out again.
  assert.deepEqual(await pop.locator('.cd-mode').evaluateAll(n=>n.map(e=>e.textContent+':'+e.getAttribute('aria-checked'))),['Design:true','Content:false']);
  assert.equal(await pop.locator('[data-option="composer:idle.rows"]').count(),0,'Design leaves the row lists to Content');
  const board=page.locator('.cd-board');
  // Content mode: the grid shows and the sample's footer has faded out under it.
  const content=async bar=>{await idle();await pop.locator('.cd-mode[data-mode="content"]').click();await board.waitFor();
   await until(async()=>await page.locator(bar).evaluate(e=>getComputedStyle(e).opacity)==='0'
    &&await board.evaluate(b=>b.getAnimations({subtree:true}).every(a=>a.playState!=='running')),'the bar fades under its grown grid');};
  await content('.cd-host footer.composer');
  assert.equal(await board.isVisible(),true,'the grid shows in the sample');
  assert.equal(await page.locator('.cd-host footer.composer').evaluate(e=>getComputedStyle(e).opacity),'0','the footer gives way to its grid');
  const chips=key=>board.locator(`.cd-cell[data-cell="${key}"] .cd-chip[data-control]`).evaluateAll(n=>n.map(e=>e.dataset.control));
  assert.deepEqual(await chips('bar:2:right'),['send']);
  assert.equal(await board.locator('.cd-zone[data-zone="bar"] > .cd-zone-label').textContent(),'Composer');
  const heights=await page.evaluate(()=>{const h=s=>document.querySelector(s).getBoundingClientRect();
   return {grid:h('.cd-board .cd-bar-grid'),left:h('.cd-board .cd-zone[data-zone="left"] > .cd-cell:last-child'),right:h('.cd-board .cd-zone[data-zone="right"] > .cd-cell:last-child')};});
  for (const side of ['left','right']) assert.ok(Math.abs(heights[side].bottom-heights.grid.bottom)<2&&heights[side].top<=heights.grid.top+1,
   'the '+side+' column spans the composer rows '+JSON.stringify(heights));
  await board.locator('.cd-cell[data-cell="bar:2:right"] .cd-add').click();
  await until(async()=>await pop.locator('.cd-cell-title').textContent()==='Composer, row 2, right');
  assert.equal(await pop.locator('.cd-cell-title').textContent(),'Composer, row 2, right');
  await pop.locator('.cd-add-control[data-control="attach"]').click();
  await until(async()=>JSON.stringify(await chips('bar:2:right'))==='["send","attach"]');
  assert.deepEqual(await chips('bar:2:right'),['send','attach'],'a control goes in the picked cell');
  await pop.locator('.cd-add-control[data-control="chat-options"]').click();
  await until(async()=>(await chips('bar:2:right')).includes('chat-options'));
  assert.deepEqual([await chips('bar:2:left'),await chips('bar:2:right')],[[],['send','attach','chat-options']],'a placed control moves');
  await pop.locator('.cd-placed-row[data-control="chat-options"] button',{hasText:'Remove'}).click();
  await until(async()=>!(await chips('bar:2:right')).includes('chat-options'));
  assert.deepEqual(await chips('bar:2:right'),['send','attach']);
  await board.locator('.cd-chip[data-control="attach"]').click();
  // #418: wait for the glow on the picked chip itself, not the old one still shrinking away.
  const glowOnChip=()=>page.evaluate(()=>{const g=document.querySelector('.cd-clip:not([hidden]) .cd-outline.is-picked:not(.is-out)');
   const c=document.querySelector('.cd-board .cd-chip[data-control="attach"]');if(!g||!c)return false;
   // Its grow-in scale transition overshoots (designer.css): compare sizes once it has ended.
   if(g.getAnimations().some(t=>t.transitionProperty==='scale'))return false;
   // What a person sees: the glow surrounds the picked chip (at rest it is drawn about 1px outside each edge).
   const a=g.getBoundingClientRect(),b=c.getBoundingClientRect();
   return a.left<=b.left+1&&a.top<=b.top+1&&a.right>=b.right-1&&a.bottom>=b.bottom-1&&a.width<=b.width+6&&a.height<=b.height+6;});
  // On failure, say where the glow was (#418 evidence): its box, classes and the chip's box.
  const glowState=()=>page.evaluate(()=>{const c=document.querySelector('.cd-clip'),g=c?.querySelector('.cd-outline.is-picked');
   const chip=document.querySelector('.cd-board .cd-chip[data-control="attach"]'),r=e=>e&&e.getBoundingClientRect().toJSON();
   return {clipHidden:c?.hidden,glowClass:g?.className,glow:r(g),chip:r(chip),chipConnected:!!chip?.isConnected,
    busy:!!document.querySelector('.cd-device[aria-busy]'),
    part:document.querySelector('.cd-popover, [data-part]')?.getAttribute('data-part'),
    anims:g?g.getAnimations().map(a=>a.transitionProperty||a.animationName):null};});
  try{await until(async()=>await pop.getAttribute('data-part')==='composer-control'&&await glowOnChip(),'the glow on the picked chip');}
  catch(error){assert.fail(error.message+' '+JSON.stringify(await glowState()));}
  assert.equal(await pop.getAttribute('data-part'),'composer-control','a placed control opens its own options');
  assert.equal(await pop.getAttribute('aria-label'),'Attach');

  assert.equal(await glowOnChip(),true,'the picked control glows '+JSON.stringify(await glowState()));
  await pop.locator('.cd-back').click();
  await until(async()=>await pop.getAttribute('data-mode')==='content');
  assert.equal(await pop.getAttribute('data-mode'),'content','Back from a control returns to the grid');
  await pop.locator('.cd-back').click();
  await until(async()=>await pop.getAttribute('data-mode')==='design'&&await board.isHidden()
   &&await page.locator('.cd-host footer.composer').evaluate(e=>getComputedStyle(e).opacity)==='1');
  assert.equal(await pop.getAttribute('data-mode'),'design','Back from the grid shows the sample as it is');
  assert.equal(await board.isHidden(),true);
  assert.equal(await page.locator('.cd-host footer.composer').evaluate(e=>getComputedStyle(e).opacity),'1');
  await save();
  assert.deepEqual((await lastCall()).body.patch.composer.common.idle.rows,{'2':{left:[],right:['send','attach']}});
  // The header has the same two modes, with its three rows of three cells.
  await openPart('Header');
  await content('.cd-host .chat-panel-head');
  assert.equal(await board.locator('.cd-cell').count(),9);
  await board.locator('.cd-cell[data-cell="bar:1:center"] .cd-add').click();await pop.locator('.cd-add-control[data-control="agent-details"]').waitFor();
  await pop.locator('.cd-add-control[data-control="agent-details"]').click();
  await until(async()=>JSON.stringify(await chips('bar:1:center'))==='["agent-details"]');
  assert.deepEqual(await chips('bar:1:center'),['agent-details']);
  await save();
  assert.deepEqual((await lastCall()).body.patch.header.common.rows[0],{left:[],center:['agent-details'],right:['session-title']});
  await openPart('Header');
  await content('.cd-host .chat-panel-head');
  // Share, Request help and People can be moved but not taken out.
  assert.deepEqual(await chips('bar:2:right'),['share','request-help','people']);
  await board.locator('.cd-cell[data-cell="bar:2:right"] .cd-add').click();
  for(const id of ['share','request-help','people'])assert.equal(await pop.locator(`.cd-placed-row[data-control="${id}"]`).getByRole('button',{name:/^Remove /}).isDisabled(),true,id+' cannot be removed');
  if(process.env.SHOTS)await page.screenshot({path:`${process.env.SHOTS}/designer-${touch?'mobile':'desktop'}.png`});
  // Press, hold and drag moves a control: here the title, from the right to the left of row 1.
  const dragTo=async(id,key,before)=>{await board.locator(`.cd-chip[data-control="${id}"]`).scrollIntoViewIfNeeded();const from=await still(board.locator(`.cd-chip[data-control="${id}"]`));
   const to=await still(board.locator(before?`.cd-chip[data-control="${before}"]`:`.cd-cell[data-cell="${key}"]`));
   await page.mouse.move(from.x+from.width/2,from.y+from.height/2);await page.mouse.down();
   await page.mouse.move(from.x+from.width/2+8,from.y+from.height/2,{steps:3});await page.mouse.move(to.x+4,to.y+to.height/2,{steps:6});
   assert.equal(await page.locator('.cd-chip-ghost').count(),1,'the control lifts while it is dragged');
   await page.mouse.up();await page.locator('.cd-chip-ghost').waitFor({state:'detached'});};
  await dragTo('session-title','bar:1:left');
  assert.equal(await page.locator('.cd-chip-ghost').count(),0);
  assert.deepEqual([await chips('bar:1:left'),await chips('bar:1:right')],[['session-title'],[]],'a dragged control moves to the cell it is dropped on');
  await dragTo('agent-details','bar:1:left','session-title');
  assert.deepEqual(await chips('bar:1:left'),['agent-details','session-title'],'a drop before a control goes in front of it');
  await save();
  assert.deepEqual((await lastCall()).body.patch.header.common.rows[0],{left:['agent-details','session-title'],center:[],right:[]});
  // The layouts and the two boxes stand on one row, inside the page, on a narrow phone too.
  const size=page.viewportSize();
  for(const width of touch?[320,360,412]:[size.width]){
   await page.setViewportSize({width,height:size.height});
   const tops=await page.locator('.cd-tops').evaluate(row=>{const at=row.getBoundingClientRect(),parts=[...row.querySelectorAll('.cd-view,.cd-screen-tick')].map(one=>one.getBoundingClientRect());
    return {fits:parts.every(one=>one.left>=at.left-1&&one.right<=at.right+1),row:parts.every(one=>one.top<parts[0].bottom&&one.bottom>parts[0].top),apart:parts.every((one,i)=>!i||one.left>=parts[i-1].right-1)};});
   assert.deepEqual(tops,{fits:true,row:true,apart:true},'one row at '+width);
  }
  await page.setViewportSize(size);
  // The Widget layout keeps the three buttons too.
  await page.locator('.cd-view[data-view="widget"]').click();
  await openPart('Header');
  await content('.cd-host .chat-panel-head');
  assert.deepEqual(await chips('bar:2:right'),['share','request-help','people'],'the widget header holds them');
  await board.locator('.cd-cell[data-cell="bar:2:right"] .cd-add').click();
  for(const id of ['share','request-help','people'])assert.equal(await pop.locator(`.cd-placed-row[data-control="${id}"]`).getByRole('button',{name:/^Remove /}).isDisabled(),true,id+' cannot leave the widget');
  await page.keyboard.press('Escape');await shut();
  await page.locator(`.cd-view[data-view="${touch?'mobile':'desktop'}"]`).click();
  await openPart('Header');
  // A picked part moves with a drag, which sets its margin, and resizes with Ctrl and the wheel.
  await page.keyboard.press('Escape');await shut();
  await openPart('Header');
  const head=await still(page.locator('.cd-host .chat-panel-head'));
  await page.mouse.move(head.x+head.width/2,head.y+head.height/2);await page.mouse.down();
  await page.mouse.move(head.x+head.width/2+20,head.y+head.height/2+15,{steps:6});
  assert.match(await page.locator('.cd-gesture-tip').textContent(),/^Margin \d+ \d+ \d+ \d+ px$/,'the drag shows the margin it sets');
  await page.mouse.up();await page.locator('.cd-gesture-tip').waitFor({state:'hidden'}).catch(()=>{});await idle();
  assert.equal(await page.locator('.cd-gesture-tip').isHidden(),true);
  assert.equal(await pop.getAttribute('data-part'),'header','letting go picks nothing else');
  await page.mouse.move(head.x+head.width/2,head.y+head.height/2);
  await idle();await page.keyboard.down('Control');await page.mouse.wheel(0,-80);await page.keyboard.up('Control');
  // The wheel's resize is written when it stops (450 ms after the last turn).
  await until(()=>page.evaluate(()=>!document.querySelector('.cd-host .is-gesturing')&&document.querySelector('.cd-gesture-tip').hidden),'the wheel resize ends');
  await save();
  const band=(await lastCall()).body.patch.header.common;
  assert.ok(Array.isArray(band.band.surface.margin_px)&&band.band.surface.margin_px[0]>=15&&band.band.surface.margin_px[3]>=20,'the drag writes the margin');
  assert.equal(typeof band.title.size_px,'number','the wheel writes the title size');
  // With a mouse the picked part's edges are handles: a drag moves one side, a click opens its option.
  if(touch)assert.equal(await page.locator('.cd-edges').isHidden(),true,'a touch screen shows no edge handles');
  else{
  await page.keyboard.press('Escape');await shut();
  await openPart('Header');
  const edge=async side=>still(page.locator(`.cd-edge[data-side="${side}"]`));
  const left=await edge('left');
  assert.ok(left&&left.height>10,'the picked part shows its edge handles');
  const leftBefore=(await page.locator('.cd-host .chat-panel-head').boundingBox()).x;
  await page.mouse.move(left.x+left.width/2,left.y+left.height/2);await page.mouse.down();
  await page.mouse.move(left.x+left.width/2+30,left.y+left.height/2,{steps:6});
  assert.match(await page.locator('.cd-gesture-tip').textContent(),/^Margin left \d+ px$/,'an edge drag names the side it sets');
  await page.mouse.up();await idle();
  await until(async()=>(await page.locator('.cd-host .chat-panel-head').boundingBox())?.x>leftBefore).catch(()=>{});
  assert.ok((await page.locator('.cd-host .chat-panel-head').boundingBox())?.x>leftBefore,'only the left edge moved in');
  assert.equal(await pop.getAttribute('data-part'),'header','an edge drag picks nothing else');
  const top=await edge('top');
  await page.mouse.click(top.x+top.width/2,top.y+top.height/2);await page.locator('.cd-option.is-found').waitFor();
  assert.equal(await page.locator('.cd-option.is-found').getAttribute('data-option'),'header:band.surface.margin_px','a click on an edge opens its option');
  await save();
  const moved=(await lastCall()).body.patch.header.common.band.surface.margin_px;
  assert.ok(Array.isArray(moved)&&moved[3]>=band.band.surface.margin_px[3]+20,'the edge drag writes that side alone');
  assert.equal(moved[0],band.band.surface.margin_px[0]);
  }
  if(!touch){
   // Too narrow for the options beside the sample (the conversation open beside the page): they become the sheet, open.
   await page.keyboard.press('Escape');await shut();
   await page.evaluate(()=>{document.querySelector('#host').style.width='540px';});
   await until(()=>pop.evaluate(n=>n.classList.contains('is-sheet')),'a narrow column makes the options a sheet');await still(pop);
   assert.equal(await pop.getAttribute('data-snap'),'low');
   assert.ok(await pop.evaluate(n=>{const r=n.getBoundingClientRect();return r.top>0&&Math.abs(r.bottom-innerHeight)<1;}),'the sheet is in view');
   await page.evaluate(()=>{document.querySelector('#host').style.width='';});
   await until(()=>pop.evaluate(n=>!n.classList.contains('is-sheet')&&!!n.closest('.cd-options-column')),'with room again they stand beside the sample');
  }
  // Leaving the page takes the options along and puts the save pill back in it.
  await page.keyboard.press('Escape');await shut();
  await page.evaluate(()=>{document.querySelector('#host').hidden=true;});await pop.waitFor({state:'hidden'});
  assert.equal(await page.locator('.save-pill.is-raised').count(),0,'the pill is back in the page');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
