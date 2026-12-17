// Browser fixture: Identity → Chat designer against a stubbed chat-config/web API. It runs the real
// designer.js, its option model, the sample chat and the save shelf in Chromium at phone and desktop
// width: a part's popover opens from the part list and from a press on the sample, Common holds one
// value until a layout's box splits the row, every edit stays a draft until Save sends one patch with
// its loaded revision, a recipe lays its look over the draft, and a 409 keeps the draft until Reload.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css'];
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
   const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js');
   const {renderChatDesigner}=await import('/web/pages/agent/identity/chat-designer/designer.js');
   const layers=v=>Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,structuredClone(v)]));
   const base={'bubble.user':{user:{surface:{fill:'tint_strong',radius_px:18}}},composer:{surface:{style:'flat'}}};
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
   const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-designer',hint:'Chat designer',icon:''}]});
   renderChatDesigner(register.stage,request,{agentId:'one',canManage:true});
   register.present();register.open('chat-designer');
  });
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  const shelf=page.locator('[data-chat-designer] .save-shelf');
  const pop=page.locator('.cd-pop');
  // The popover closes first: on a phone its sheet covers the page, as a dialog does.
  const save=async()=>{if(await pop.isVisible()){await page.keyboard.press('Escape');await wait(100);}await shelf.getByRole('button',{name:'Save',exact:true}).click();await wait(500);};
  const openPart=async title=>{await page.locator('.cd-part',{hasText:title}).first().click();await pop.waitFor();};
  const lastCall=()=>page.evaluate(()=>stub.calls.at(-1));
  const block=id=>pop.locator(`[data-option="${id}"]`);

  await page.waitForSelector('.cd-host .bubble-user',{timeout:15000});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');

  // The part list opens a part's popover; a phone gets a bottom sheet.
  await openPart('Your messages');
  assert.equal(await pop.getAttribute('data-part'),'bubble-user');
  assert.equal(await pop.evaluate(n=>n.classList.contains('is-sheet')),touch,'a sheet on a phone only');

  // Every option starts as one Common row; ticking Mobile splits it into two rows.
  const fill=block('bubble.user:user.surface.fill');
  assert.equal(await fill.locator('.cd-row').count(),1);
  await fill.locator('.cd-row').first().locator('input[data-layer="mobile"]').check();await wait(150);
  assert.equal(await fill.locator('.cd-row').count(),2,'Mobile gets its own row');
  await fill.locator('.cd-row').first().locator('select').first().selectOption('accent');await wait(150);
  assert.match(await shelf.locator('.save-shelf-count').textContent(),/1 unsaved change/);
  assert.equal(await page.evaluate(()=>stub.calls.length),0,'an edit sends nothing');
  await save();
  assert.deepEqual((await lastCall()).body,{patch:{'bubble.user':{mobile:{user:{surface:{fill:'accent'}}}}},expected_revision:2});

  // Ticking Common on the Mobile row makes its value everyone's: Common takes it, Mobile's own goes.
  await openPart('Your messages');
  assert.equal(await fill.locator('.cd-row').count(),2,'the saved split shows as its own row');
  await fill.locator('.cd-row').first().locator('input[data-layer="common"]').check();await wait(150);
  assert.equal(await fill.locator('.cd-row').count(),1);
  await page.keyboard.press('Escape');await wait(100);
  assert.equal(await pop.isHidden(),true,'Escape closes the popover');
  await save();
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{common:{user:{surface:{fill:'accent'}}},mobile:null}});

  // A press on the sample's message box, beside its field and buttons, opens its popover.
  const composer=page.locator('.cd-host .composer-surface, .cd-host footer.composer').first();
  await composer.scrollIntoViewIfNeeded();
  const box=await composer.boundingBox();
  await page.mouse.click(box.x+box.width-4,box.y+box.height/2);await pop.waitFor();
  assert.equal(await pop.getAttribute('data-part'),'composer');
  await page.keyboard.press('Escape');await wait(100);

  // A recipe lays its look over the draft.
  await page.locator('.cd-recipe[data-look="night"]').click();await wait(150);
  await save();
  assert.deepEqual((await lastCall()).body.patch,{composer:{common:{surface:{style:'glass'}}}});

  // Another tab saves first: a 409 shows the banner, and the draft stays until Reload.
  await page.evaluate(()=>{stub.web.revision+=5;});
  await page.locator('.cd-recipe[data-look="default"]').click();await wait(150);
  await save();
  assert.equal(await page.locator('.cd-banner').isVisible(),true);
  await page.locator('.cd-banner button',{hasText:'Reload'}).click();await wait(400);
  await save();
  assert.deepEqual((await lastCall()).body,{patch:{'bubble.user':{common:null},composer:{common:null}},expected_revision:10},'Default clears the agent look; saving works again after reload');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
