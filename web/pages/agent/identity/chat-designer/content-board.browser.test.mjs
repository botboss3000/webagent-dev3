// Browser fixture: the Chat designer's Content mode at phone and desktop width. A control is dragged
// to another place or moved from its menu, the warehouse takes it back, a lower level only hides
// and shows, and Save sends the arrangement and the levels as one patch each.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css'];
const LOOKS={looks:[{id:'night',label:'Night',patch:{composer:{common:{surface:{style:'glass'}}}}}]};
const who=level=>({full:level,standard:level,simple:'operator'});
const CATALOGUE={default_setup:'standard',agent_setups:{},setups:{full:{title:'Everything'},standard:{title:'Standard'},simple:{title:'Simple website chatbot'}},controls:{
 chat:{input:{title:'Message field',fixed:true},send:{title:'Send',fixed:true},'chat-options':{title:'Chat options',fixed:true},'session-title':{title:'Session title',fixed:true},
  attach:{title:'Attach files',who:who('visitor')},mode:{title:'Mode',who:who('member')},tasks:{title:'Tasks',who:who('member')}},
 mine:{copy:{title:'Copy',who:who('visitor')},undo:{title:'Undo',who:who('visitor')}},replies:{copy:{title:'Copy',who:who('visitor')},fork:{title:'Fork',who:who('member')}},
 menu:{pin:{title:'Pin',who:who('visitor')},rename:{title:'Rename',who:who('visitor')},archive:{title:'Archive',who:who('visitor')}},
 swipe:{pin:{title:'Pin',who:who('visitor')},archive:{title:'Archive',who:who('visitor')}},launcher:{}}};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  if(u==='/config/web/chat-controls.json'){res.setHeader('content-type','application/json');res.end(JSON.stringify(CATALOGUE));return;}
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
   const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js');
   const {renderChatDesigner}=await import('/web/pages/agent/identity/chat-designer/designer.js');
   const layers=v=>Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,structuredClone(v)]));
   const base={'bubble.user':{user:{surface:{fill:'tint_strong',radius_px:18}}},controls:{controls:{'chat-options':{items:['attach','mode']}}},gutters:{gutters:{user:{order:['copy','undo'],more:[]},agent:{order:['copy','fork'],more:[]}}},
    sessions:{menu:{order:['pin','rename','archive']},swipe:{order:['pin','archive']}},composer:{surface:{style:'flat'},idle:{rows:{'2':{left:['chat-options'],center:['input'],right:['send']}}}},
    header:{rows:[{left:[],center:[],right:['session-title']},{left:[],center:[],right:[]},{left:[],center:[],right:[]}]}};
   const merge=(t,p)=>{if(p===undefined)return t;if(p===null||typeof p!=='object'||Array.isArray(p))return p;const out={...(t&&typeof t==='object'&&!Array.isArray(t)?t:{})};for(const [k,v] of Object.entries(p)){if(v===null)delete out[k];else out[k]=merge(out[k],v);}return out;};
   const state={web:{revision:2,overlay:{}},calls:[],controls:{},rev:0};
   window.stub=state;
   const webView=()=>structuredClone({overlay:state.web.overlay,revision:state.web.revision,warnings:[],
    inherited:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,layers(t)])),styles:{}},
    effective:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,merge(merge(t,state.web.overlay[n]?.common),l==='common'?undefined:state.web.overlay[n]?.[l])]))])),styles:{}}});
   const request=async(url,method='GET',body)=>{
    await new Promise(r=>setTimeout(r,10));
    if(url.endsWith('/chat-config/controls')){
     if(method!=='GET'){state.calls.push({method,url:'controls',body:structuredClone(body)});state.controls=merge(state.controls,body.patch);state.rev++;}
     return {overlay:structuredClone(state.controls),revision:state.rev,effective:{setup:'standard',who:{}},updated_at:null};
    }
    if(!url.endsWith('/chat-config/web'))throw Object.assign(Error('Unscoped route '+url),{status:404});
    if(method==='GET')return webView();
    state.calls.push({method,body:structuredClone(body)});
    if(body.expected_revision!==state.web.revision)throw Object.assign(Error('changed'),{status:409});
    state.web.overlay=merge(state.web.overlay,body.patch);state.web.revision++;
    return webView();
   };
   const host=document.querySelector('#host');
   const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-designer',hint:'Chat designer',icon:''}]});
   renderChatDesigner(register.stage,request,{agentId:'one',canManage:true,levels:{order:['operator','member','visitor'],levels:{operator:{name:'Operator'},member:{name:'Member'},visitor:{name:'Visitor'}}}});
   register.present();register.open('chat-designer');
  });
  const board=page.locator('.cd-content');
  // The one just opened: a closed menu fades out before it leaves the page.
  const menu=page.locator('.popover-menu').last();
  const spot=key=>board.locator(`.cd-spot[data-place="${key}"]`);
  const names=async box=>(await box.locator('.cd-chip').allInnerTexts()).map(text=>text.trim());
  const until=async(check,message)=>{const end=Date.now()+8000;let last;for(;;){last=await check().catch(error=>error);if(last===true)return;if(Date.now()>end)assert.fail(message+': '+last);await new Promise(r=>setTimeout(r,25));}};
  const is=(key,list,message)=>until(async()=>JSON.stringify(await names(spot(key)))===JSON.stringify(list)||JSON.stringify(await names(spot(key))),message);
  const pill=page.locator('.save-pill');
  const pickLevel=async name=>{await pill.locator('.save-pill-level').click();await page.locator('.popover.is-open').getByRole('menuitemradio',{name}).click();await until(async()=>await page.locator('.popover').count()===0,'the levels close');};
  // The level is in the pill in Design mode too, before any change; picking one opens Content there.
  await until(async()=>await pill.locator('.save-pill-level').isVisible());
  assert.equal(await pill.locator('.save-pill-level').textContent(),'Operator');
  assert.equal(await page.locator('.cd-whole-modes [data-mode="design"]').getAttribute('aria-checked'),'true');
  await pickLevel('Member');
  assert.equal(await page.locator('.cd-whole-modes [data-mode="content"]').getAttribute('aria-checked'),'true');
  await page.locator('.cd-whole-modes [data-mode="design"]').click();
  assert.equal(await pill.locator('.save-pill-level').textContent(),'Member','the level stays in the pill in Design mode');
  await pickLevel('Operator');
  await board.waitFor();
  assert.equal(await page.locator('.cd-canvas').isVisible(),false,'the places stand in for the sample');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
  // The pill stays with its level picker, and offers no Save before a change.
  assert.equal(await pill.locator('.save-pill-level').textContent(),'Operator');
  assert.equal(await page.locator('.save-pill.has-changes').count(),0);
  await pill.locator('.save-pill-level').click();
  assert.deepEqual(await page.locator('.popover.is-open [role=menuitemradio] span:first-child').allTextContents(),['Operator','Member','Visitor']);
  await page.keyboard.press('Escape');await until(async()=>await page.locator('.popover').count()===0,'the levels close');
  // From its menu: Mode goes from Chat options to the header, and is nowhere else.
  await spot('options').locator('[data-control="mode"]').click();
  await menu.getByRole('menuitem',{name:'Header, row 1, left'}).click();
  await is('header/bar:1:left',['Mode'],'moved to the header');
  await is('options',['Attach files'],'and left Chat options');
  if(!touch){
   // A mouse drag: Archive goes before Pin in the menu; the swipe keeps its own order.
   await until(async()=>await page.locator('.popover-menu').count()===0,'the menu closes');
   await spot('menu').evaluate(n=>n.scrollIntoView({block:'center'}));
   const from=await spot('menu').locator('[data-control="archive"]').boundingBox(),to=await spot('menu').locator('[data-control="pin"]').boundingBox();
   await page.mouse.move(from.x+from.width/2,from.y+from.height/2);await page.mouse.down();
   await page.mouse.move(to.x+30,to.y+to.height/2,{steps:6});await page.mouse.move(to.x+3,to.y+to.height/2,{steps:3});await page.mouse.up();
   await is('menu',['Archive','Pin','Rename'],'dropped first');
   await is('swipe',['Pin','Archive'],'the swipe is separate');
   await page.waitForTimeout(450);
  }
  // Undo goes to the warehouse; the message field has to stay.
  await spot('mine').locator('[data-control="undo"]').click();
  await menu.getByRole('menuitem',{name:'Back to the warehouse'}).click();
  await is('mine',['Copy'],'Undo left');
  const toggle=board.locator('.cd-warehouse-toggle');
  if(touch){assert.equal(await board.locator('.cd-warehouse-body').isVisible(),false,'a closed sheet on a phone');await toggle.click();}
  await board.locator('.cd-store[data-group="mine"] [data-control="undo"]').waitFor();
  if(touch)await toggle.click();
  await spot('composer/bar:2:center').locator('[data-control="input"]').click();
  assert.equal(await menu.getByRole('menuitem',{name:'Back to the warehouse'}).isDisabled(),true);
  await page.keyboard.press('Escape');await until(async()=>await page.locator('.popover-menu').count()===0,'the menu closes');
  // Members: Fork is hidden, which Operators do not notice; the setup's Visitors lack it already.
  await pickLevel('Member');
  const fork=spot('replies').locator('[data-control="fork"]');
  assert.equal(await fork.getAttribute('aria-pressed'),'true');
  await fork.click();
  await until(async()=>await fork.getAttribute('aria-pressed')==='false','hidden from Members');
  await pickLevel('Visitor');
  await fork.click();
  assert.match(await board.locator('.cd-content-status').innerText(),/hidden from the level above/);
  await pill.locator('.save-pill-save').click();
  await until(async()=>await page.evaluate(()=>stub.calls.length)===2,'two patches');
  const [levels,web]=await page.evaluate(()=>stub.calls);
  assert.deepEqual(levels.body,{patch:{who:{'replies.fork':'operator'}},expected_revision:0});
  assert.deepEqual(web.body.patch.header.common.rows[0],{left:['mode'],center:[],right:['session-title']});
  assert.deepEqual(web.body.patch.gutters.common.gutters.user.order,['copy']);
  // A setup replaces the arrangement and the levels after asking.
  await page.locator('[data-setup="simple"]').click();
  await page.getByRole('dialog',{name:'Use “Simple website chatbot”?'}).getByRole('button',{name:'Use setup'}).click();
  await is('mine',['Copy','Undo'],'the app\'s arrangement again');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
