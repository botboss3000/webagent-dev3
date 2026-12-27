// Browser fixture: the Identity → Chat configurator against stubbed chat-config/web, chat-config/chat
// and config/settings APIs. It runs the real appearance.js, settings rows, model and save pill in
// Chromium at phone and desktop width: look rows from the descriptors' overlay pointers, behaviour
// rows on the chat overlay, every edit held as a draft until Save sends one patch per document with
// its loaded revision, Use app value, the whole look, undo and Reset on the shelf, a 409 keeping the
// draft until Reload, and Save to JSON's hand-off (administrators only).
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','components/list/list.css','components/models/save-indicator.css','components/tooltip/tooltip.css','components/button/button.css', 'components/config-controls/config-controls.css','components/config-rows/config-rows.css'];
const DESCRIPTORS={settings:[
 {id:'web.bubble.user_fill',type:'colour',overlay_pointer:'/bubble.user/{layer}/user/surface/fill',pointer:'/components/bubble.user/{layer}/user/surface/fill'},
 {id:'web.bubble.user_radius',type:'integer',overlay_pointer:'/bubble.user/{layer}/user/surface/radius_px',pointer:'/components/bubble.user/{layer}/user/surface/radius_px'},
 {id:'web.composer.style',type:'enum',overlay_pointer:'/composer/{layer}/surface/style',pointer:'/components/composer/{layer}/surface/style'}]};
const LOOKS={looks:[{id:'night',label:'Night',patch:{composer:{common:{surface:{style:'glass'}}}}}]};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  if(u==='/config/web/chat-ui.settings.json'){res.setHeader('content-type','application/json');res.end(JSON.stringify(DESCRIPTORS));return;}
  if(u==='/config/web/looks.json'){res.setHeader('content-type','application/json');res.end(JSON.stringify(LOOKS));return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js');
   const {renderAppearance}=await import('/web/pages/agent/identity/appearance.js');
   const layers=v=>Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,structuredClone(v)]));
   const base={'bubble.user':{user:{surface:{fill:'tint_strong',radius_px:18}}},composer:{surface:{style:'flat'}}};
   const merge=(t,p)=>{if(p===undefined)return t;if(p===null||typeof p!=='object'||Array.isArray(p))return p;const out={...(t&&typeof t==='object'&&!Array.isArray(t)?t:{})};for(const [k,v] of Object.entries(p)){if(v===null)delete out[k];else out[k]=merge(out[k],v);}return out;};
   const state={web:{revision:2,overlay:{}},chat:{revision:5,overlay:{}},calls:[],next:null};
   window.stub=state;
   const webView=()=>structuredClone({overlay:state.web.overlay,revision:state.web.revision,warnings:[],
    inherited:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,layers(t)])),styles:{}},
    effective:{components:Object.fromEntries(Object.entries(base).map(([n,t])=>[n,Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,merge(merge(t,state.web.overlay[n]?.common),l==='common'?undefined:state.web.overlay[n]?.[l])]))])),styles:{}}});
   const chatView=()=>structuredClone({overlay:state.chat.overlay,revision:state.chat.revision,effective:merge({execution_mode:{confirm_auto_mode:true}},state.chat.overlay)});
   const settings=()=>({settings:[
    ...['common','desktop','mobile','widget'].flatMap(layer=>[
     {id:'web.bubble.user_fill',owner:'agent_web_overlay',type:'colour',tones:['tint','tint_strong','accent'],params:{layer}},
     {id:'web.bubble.user_radius',owner:'agent_web_overlay',type:'integer',min:0,max:40,params:{layer}},
     {id:'web.composer.style',owner:'agent_web_overlay',type:'enum',enum:['flat','glass'],params:{layer}}]),
    {id:'web.look',owner:'agent_web_overlay',type:'enum',enum:['night','default'],params:{}},
    {id:'chat.execution_mode.confirm_auto_mode',owner:'config/chat/chat-preferences.json',type:'boolean',params:{},description:'Ask before Auto.'}]});
   const request=async(url,method='GET',body)=>{
    await new Promise(r=>setTimeout(r,10));
    if(url==='/auth/me')throw Object.assign(Error('no'),{status:401});
    if(url.startsWith('/config/settings'))return settings();
    if(url.startsWith('/config/compose'))return {settings:[],changes:[]};
    const doc=url.endsWith('/chat-config/web')?'web':url.endsWith('/chat-config/chat')?'chat':null;
    if(!doc)throw Error('Unscoped route '+url);
    if(method==='GET')return doc==='web'?webView():chatView();
    state.calls.push({doc,method,body:structuredClone(body)});
    if(state.next){const failure=state.next;state.next=null;throw Object.assign(Error(failure.message),{status:failure.status});}
    if(body.expected_revision!==state[doc].revision)throw Object.assign(Error('changed'),{status:409});
    state[doc].overlay=merge(state[doc].overlay,body.patch);state[doc].revision++;
    return doc==='web'?webView():chatView();
   };
   const host=document.querySelector('#host');
   const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-configurator',hint:'Chat configurator',icon:''}]});
   renderAppearance(register.stage,request,{agentId:'one',canManage:true});
   register.present();register.open('chat-configurator');
  });
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  const calls=()=>page.evaluate(()=>stub.calls.length);
  const lastCall=()=>page.evaluate(()=>stub.calls.at(-1));
  const shelf=page.locator('.save-pill.has-changes');
  const save=async()=>{await shelf.locator('.save-pill-save').click();await wait(500);};
  const setSelect=(label,value)=>page.evaluate(([label,value])=>{const s=[...document.querySelectorAll('select')].find(n=>n.getAttribute('aria-label')===label&&n.getClientRects!==undefined);s.value=value;s.dispatchEvent(new Event('change',{bubbles:true}));},[label,value]);
  const row=title=>page.locator('.list-row,.cfr-row').filter({has:page.locator('.list-text',{hasText:title})}).first();

  await page.waitForSelector('text=Message box');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');

  // A look row edits the draft only: nothing is sent, the pill counts it.
  const radius=page.locator('input[aria-label="Messages user radius"]');
  assert.equal(await radius.inputValue(),'18','the effective value shows');
  await radius.fill('24');await radius.blur();await wait(150);
  assert.equal(await calls(),0,'an edit sends nothing');
  assert.equal(await shelf.locator('.save-pill-count').textContent(),'1');
  // A colour's "none" is stored as {$none: true}.
  await setSelect('Messages user fill','none');await wait(150);
  // A behaviour row edits the chat overlay's draft.
  await page.evaluate(()=>{const t=[...document.querySelectorAll('input[type=checkbox],[role=switch]')].at(-1);t.click();});await wait(150);
  assert.equal(await shelf.locator('.save-pill-count').textContent(),'3');
  // Undo one change from the pill's list.
  await shelf.locator('.save-pill-more').click();
  await page.locator('.popover.is-open .save-pill-undo').first().click();await wait(150);
  assert.equal(await shelf.locator('.save-pill-count').textContent(),'2');
  await save();
  const sent=await page.evaluate(()=>stub.calls.map(c=>({doc:c.doc,patch:c.body.patch,rev:c.body.expected_revision})));
  assert.deepEqual(sent,[{doc:'web',patch:{'bubble.user':{common:{user:{surface:{fill:{$none:true}}}}}},rev:2},
   {doc:'chat',patch:{execution_mode:{confirm_auto_mode:false}},rev:5}],'one patch per changed document, with its revision');
  assert.equal(await shelf.isHidden(),true,'nothing left to save');

  // Use app value is a draft delete: Save sends null for the key.
  await row('Messages user fill').getByRole('button',{name:'Use app value'}).click();await wait(150);
  await save();
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{common:null}});

  // The whole look lays a preset over the draft; Default empties it.
  await setSelect('Whole look','night');await wait(150);
  assert.equal(await page.evaluate(()=>[...document.querySelectorAll('select')].find(s=>s.getAttribute('aria-label')==='Message box style').value),'glass');
  await shelf.locator('.save-pill-more').click();await page.getByRole('button',{name:'Reset all'}).click();await page.getByRole('button',{name:'Confirm reset'}).click();await wait(500);
  assert.equal(await shelf.isHidden(),true,'Reset drops the draft');

  // A surface: Mobile edits go under mobile.
  await setSelect('Surface','mobile');await wait(150);
  await radius.fill('30');await radius.blur();await wait(150);
  await save();
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{mobile:{user:{surface:{radius_px:30}}}}});
  await setSelect('Surface','common');await wait(150);

  // Another tab saves first: Save gets a 409; the banner appears and the draft stays until Reload.
  await page.evaluate(()=>{stub.web.revision+=5;});
  await radius.fill('12');await radius.blur();await wait(150);
  await save();
  assert.equal(await page.locator('.apr-banner').isVisible(),true);
  assert.match(await page.locator('.save-pill-result').textContent(),/changed elsewhere/);
  // The list opened by itself with the reason; a press outside, or Escape, closes it first.
  await page.keyboard.press('Escape');
  await page.locator('.apr-banner button',{hasText:'Reload'}).click();await wait(300);
  assert.equal(await page.locator('.apr-banner').isHidden(),true);
  assert.equal(await radius.inputValue(),'12','Reload keeps the draft');
  await save();
  assert.equal((await lastCall()).body.patch['bubble.user'].common.user.surface.radius_px,12,'saving works again after reload');

  // Save to JSON's hand-off names each app file, pointer and value (null for paint nothing).
  const prompt=await page.evaluate(async()=>(await import('/web/pages/agent/identity/appearance.js')).saveToJsonPrompt(
   {'bubble.user':{common:{user:{surface:{fill:'accent',ink:{$none:true}}}}},styles:{glass:{border:'line'}}}));
  assert.match(prompt,/- config\/web\/chat\/chat-messages\.json \/common\/user\/surface\/fill = "accent"/);
  assert.match(prompt,/- config\/web\/chat\/chat-messages\.json \/common\/user\/surface\/ink = null/);
  assert.match(prompt,/- config\/web\/styles\.json \/glass\/border = "line"/);
  assert.equal(await page.locator('.apr-json').isHidden(),true,'Save to JSON is for administrators only');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
