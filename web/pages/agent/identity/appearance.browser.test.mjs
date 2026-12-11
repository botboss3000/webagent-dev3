// Browser fixture: the Identity → Chat configurator editor against a stubbed chat-config/web API. It runs
// the real appearance.js, rows, model and save shelf in Chromium at phone and desktop width: inherited vs
// own vs none, a {light,dark} colour pair, Use app value, every edit held as a draft until the shelf's Save
// sends one patch with the loaded revision, undo and Reset on the shelf, a 400's reason on the shelf, a 409
// keeping the draft until Reload, contrast warnings, styles, and the app's values for everything.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','components/option-list/option-list.css','components/models/save-indicator.css','components/tooltip/tooltip.css','components/config-controls/config-controls.css','components/config-rows/config-rows.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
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
   const layer=(extra={})=>({user:{max_width_pct:80,surface:{fill:'tint_strong',style:'raised'}},...extra});
   const base={'bubble.user':layer(),'bubble.agent':{agent:{surface:{fill:null}}},'widget.launcher':{launcher:{accent:'#4f46e5',icon:'bot',label:'Chat'}},
    composer:{surface:{fill:'tint',margin_px:[0,12,12,12],style:'raised'},motion:{duration_ms:360}},frame:{surface:{style:'plain'}}};
   const everyLayer=value=>Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,structuredClone(value)]));
   const state={revision:2,overlay:{},warnings:[],calls:[],styles:{flat:{elevation:0},raised:{elevation:2},glass:{}}};
   const merge=(t,p)=>{if(p===undefined)return t;if(p===null||typeof p!=='object'||Array.isArray(p))return p;const out={...(t&&typeof t==='object'&&!Array.isArray(t)?t:{})};for(const [k,v] of Object.entries(p)){if(v===null)delete out[k];else out[k]=merge(out[k],v);}return out;};
   const prune=v=>{if(v&&typeof v==='object'&&!Array.isArray(v)){for(const k of Object.keys(v)){v[k]=prune(v[k]);if(v[k]&&typeof v[k]==='object'&&!Array.isArray(v[k])&&!Object.keys(v[k]).length)delete v[k];}}return v;};
   const view=()=>{
    const compose=withOverlay=>({components:Object.fromEntries(Object.entries(base).map(([name,tree])=>[name,Object.fromEntries(['common','desktop','mobile','widget'].map(l=>[l,withOverlay?merge(merge(tree,state.overlay[name]?.common),l==='common'?undefined:state.overlay[name]?.[l]):merge(tree)]))])),styles:{...state.styles,...(withOverlay?state.overlay.styles:{})}});
    return structuredClone({agent_id:'one',document:'web',overlay:state.overlay,revision:state.revision,effective:compose(true),inherited:compose(false),warnings:state.warnings});
   };
   window.stub=state;
   const request=async(url,method='GET',body)=>{
    if(url!=='/agents/one/chat-config/web')throw Error('Unscoped route '+url);
    await new Promise(r=>setTimeout(r,15));
    if(method==='GET')return view();
    state.calls.push({method,body:structuredClone(body)});
    if(state.next){const failure=state.next;state.next=null;throw Object.assign(Error(failure.message),{status:failure.status});}
    if(body.expected_revision!==state.revision)throw Object.assign(Error('Agent chat configuration changed; reload before saving'),{status:409});
    if(method==='DELETE'){state.overlay={};}
    else{
     const next=prune(merge(state.overlay,body.patch));
     const text=JSON.stringify(body.patch);
     if(text.includes('"fill":"#'))throw Object.assign(Error('bubble.user.common.user.surface.fill: give a colour as a {light, dark} pair or a tone name'),{status:400});
     state.overlay=next;
    }
    state.revision++;
    state.warnings=/"light":"#ffffff","dark":"#ffffff"/.test(JSON.stringify(state.overlay))?['chat-messages.json.user.surface (desktop): text on this fill has contrast 1.0:1 in the light theme, below 4.5:1']:[];
    return view();
   };
   const host=document.querySelector('#host');
   const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-configurator',hint:'Chat configurator',icon:''}]});
   renderAppearance(register.stage,request,{agentId:'one',canManage:true});
   register.present();register.open('chat-configurator');
  });
  const open=async id=>{const d=page.locator(`details[data-component="${id}"]`);if(!(await d.evaluate(n=>n.open)))await d.locator('summary').click();return d;};
  const row=(id)=>page.locator(`[data-leaf="${id}"]`);
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  const lastCall=()=>page.evaluate(()=>stub.calls.at(-1));

  // The groups: all eight components, each collapsed; the page body does not scroll sideways.
  await page.waitForSelector('details[data-component="composer"]');
  assert.equal(await page.locator('details[data-component]:not([hidden])').count(),8-3,'components the document lacks are hidden');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');

  // Inherited: the app's value is beside the key and the badge says Inherited.
  const user=await open('bubble.user');
  const fill=row('user.surface.fill');
  assert.equal(await fill.getAttribute('data-state'),'inherited');
  assert.match(await fill.locator('.apr-app').textContent(),/App value: tint_strong/);
  assert.match(await fill.locator('.apr-badge').textContent(),/Inherited/);
  assert.equal(await fill.locator('button',{hasText:'Use app value'}).isHidden(),true,'nothing to undo yet');
  // The app's own "paint nothing" reads "none" and is still just inherited.
  const agentFill=await (await open('bubble.agent')).locator('[data-leaf="agent.surface.fill"]');
  assert.match(await agentFill.locator('.apr-app').textContent(),/App value: none/);
  assert.equal(await agentFill.getAttribute('data-state'),'inherited');

  const calls=()=>page.evaluate(()=>stub.calls.length);
  const shelf=page.locator('.save-shelf');
  const save=async()=>{await shelf.getByRole('button',{name:'Save',exact:true}).click();await wait(250);};

  // A colour pair: edits are a draft (nothing sent), counted on the shelf, until Save sends one patch.
  await fill.locator('select[aria-label$="colour type"]').selectOption('pair');
  await fill.locator('input[aria-label="Fill Light"]').fill('#2563eb');await wait(100);
  assert.equal(await calls(),0,'an edit sends nothing');
  assert.equal(await fill.getAttribute('data-state'),'own');
  assert.match(await fill.locator('.apr-app').textContent(),/App value: tint_strong/,'the inherited value stays beside an override');
  assert.match(await shelf.locator('.save-shelf-count').textContent(),/1 unsaved change/);
  await fill.locator('input[aria-label="Fill Dark"]').fill('#101828');await wait(100);
  const alpha=row('user.surface.fill_alpha');
  assert.equal(await alpha.locator('input[type=number]').getAttribute('max'),'1');
  await alpha.locator('input[type=number]').fill('0.5');await alpha.locator('input[type=number]').blur();await wait(100);
  await row('user.surface.ink').locator('button',{hasText:'None'}).click();await wait(100);
  assert.equal(await row('user.surface.ink').getAttribute('data-state'),'none');
  assert.match(await shelf.locator('.save-shelf-count').textContent(),/3 unsaved changes/);
  // Undo one change from the shelf's list.
  await shelf.locator('.save-shelf-count').click();
  await shelf.locator('.save-shelf-undo').nth(1).click();await wait(100);
  assert.match(await shelf.locator('.save-shelf-count').textContent(),/2 unsaved changes/);
  await save();
  let call=await lastCall();
  assert.equal(await calls(),1,'Save sends one patch');
  assert.equal(call.body.expected_revision,2);
  assert.deepEqual(call.body.patch,{'bubble.user':{common:{user:{surface:{fill:{light:'#2563eb',dark:'#101828'},ink:{$none:true}}}}}});
  assert.equal(await shelf.isHidden(),true,'nothing left to save');
  assert.match(await page.locator('details[data-component="bubble.user"] .apr-count').textContent(),/2 changes/);

  // Use app value is a draft delete: Save sends null for the key.
  await row('user.surface.ink').locator('button',{hasText:'Use app value'}).click();await wait(100);
  assert.equal(await row('user.surface.ink').getAttribute('data-state'),'inherited');
  // A layer: Mobile edits go under mobile, and Common's value shows through on the other layers.
  await page.locator('[data-field="appearance-layer"]').selectOption('mobile');await wait(100);
  assert.match(await row('user.surface.fill').locator('.apr-app').textContent(),/from Common/);
  await row('user.max_width_pct').locator('input[type=number]').fill('70');await row('user.max_width_pct').locator('input[type=number]').blur();await wait(100);
  await page.locator('[data-field="appearance-layer"]').selectOption('common');await wait(100);
  await save();
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{common:{user:{surface:{ink:null}}},mobile:{user:{max_width_pct:70}}}});
  assert.equal((await lastCall()).body.expected_revision,3,'each save carries the revision the last one returned');

  // Shelf Reset drops the draft (two presses) and the rows show the saved look again.
  await open('composer');
  await row('surface.style').locator('select').selectOption({index:1});await wait(100);
  assert.equal(await row('surface.style').getAttribute('data-state'),'own');
  await shelf.getByRole('button',{name:'Reset'}).click();await shelf.getByRole('button',{name:'Confirm reset'}).click();await wait(150);
  assert.equal(await row('surface.style').getAttribute('data-state'),'inherited');
  // A local check still shows on the row.
  const margin=row('surface.margin_px');
  await margin.locator('input[type=text]').fill('1 2');await margin.locator('input[type=text]').blur();await wait(100);
  assert.match(await margin.locator('.cfr-error').textContent(),/one number or four/);

  // A 400's reason shows on the shelf and the draft stays.
  await page.evaluate(()=>{stub.next={status:400,message:'composer.common.surface.style: Unknown style \'nope\''};});
  await row('surface.style').locator('select').selectOption({index:1});await wait(100);
  await save();
  assert.match(await shelf.locator('.save-shelf-result').textContent(),/Unknown style 'nope'/);
  assert.equal(await row('surface.style').getAttribute('data-state'),'own','a refused save keeps the draft');
  await shelf.getByRole('button',{name:'Reset'}).click();await shelf.getByRole('button',{name:'Confirm reset'}).click();await wait(150);

  // Contrast warnings are shown, never blocking.
  await fill.locator('select[aria-label$="colour type"]').selectOption('pair');
  await fill.locator('input[aria-label="Fill Light"]').fill('#ffffff');await fill.locator('input[aria-label="Fill Dark"]').fill('#ffffff');await wait(100);
  await save();
  assert.match(await page.locator('.apr-warnings').textContent(),/contrast 1\.0:1/);

  // Another tab saves first: Save gets a 409; the banner appears and the draft stays until Reload.
  await page.evaluate(()=>{stub.revision+=5;});
  await row('user.surface.elevation').locator('input[type=number]').fill('3');await row('user.surface.elevation').locator('input[type=number]').blur();await wait(100);
  await save();
  assert.equal(await page.locator('.apr-banner').isVisible(),true);
  assert.match(await shelf.locator('.save-shelf-result').textContent(),/changed elsewhere/);
  await page.locator('.apr-banner button',{hasText:'Reload'}).click();await wait(300);
  assert.equal(await page.locator('.apr-banner').isHidden(),true);
  assert.equal(await row('user.surface.elevation').getAttribute('data-state'),'own','Reload keeps the draft');
  await save();
  assert.equal((await lastCall()).body.patch['bubble.user'].common.user.surface.elevation,3,'saving works again after reload');

  // Styles: add a style, set a key, remove it; all in the draft, saved together.
  await page.locator('details[data-part="styles"] summary').click();
  await page.locator('input[aria-label="New style name"]').fill('Bad Name');await page.getByRole('button',{name:'Add style'}).click();
  assert.match(await page.locator('details[data-part="styles"] .cfr-error').last().textContent(),/lowercase/);
  await page.locator('input[aria-label="New style name"]').fill('agent_glass');await page.getByRole('button',{name:'Add style'}).click();await wait(100);
  const blur=row('styles.agent_glass.backdrop.blur_px');
  await blur.locator('input[type=number]').fill('18');await blur.locator('input[type=number]').blur();await wait(100);
  assert.equal(await row('surface.style').locator('select option[value="agent_glass"]').count(),1,'the new style is offered as a Style choice');
  await save();
  assert.deepEqual((await lastCall()).body.patch,{styles:{agent_glass:{border:'line',backdrop:{blur_px:18}}}});
  await page.getByRole('button',{name:'Remove style'}).click();await wait(100);
  await save();
  assert.deepEqual((await lastCall()).body.patch,{styles:{agent_glass:null}});

  // The app's values for everything: a draft that empties the overlay, sent by Save.
  await page.getByRole('button',{name:/app’s values for everything/}).click();await wait(100);
  assert.equal(await row('user.surface.fill').getAttribute('data-state'),'inherited');
  await save();
  assert.equal(await page.evaluate(()=>JSON.stringify(stub.overlay)),'{}');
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
