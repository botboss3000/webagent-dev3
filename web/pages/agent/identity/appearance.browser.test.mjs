// Browser fixture: the Identity → Appearance editor against a stubbed chat-config/web API. It runs the
// real appearance.js, rows and model in Chromium at phone and desktop width: inherited vs own vs none,
// a {light,dark} colour pair, Use app value, a 400's reason on the row, a 409 locking the rows until
// reload, contrast warnings, saves in order with the revision fence, and Reset all.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','ui-components/shared/subpage-list/subpage-list.css','ui-components/shared/option-list/option-list.css','ui-components/shared/models/save-indicator.css','ui-components/shared/models/field-tip.css','ui-components/shared/controls/controls.css','ui-components/shared/config-rows/config-rows.css'];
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
   const {createSubpageList}=await import('/web/ui-components/shared/subpage-list/subpage-list.js');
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
   const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-appearance',hint:'Appearance',icon:''}]});
   renderAppearance(register.stage,request,{agentId:'one',canManage:true});
   register.present();register.open('chat-appearance');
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

  // A colour pair: pick light and dark, saved as {light, dark} (never a bare hex).
  await fill.locator('select[aria-label$="colour type"]').selectOption('pair');
  assert.equal((await page.evaluate(()=>stub.calls.length)),0,'switching to a pair saves nothing yet');
  await fill.locator('input[aria-label="Fill Light"]').fill('#2563eb');
  await wait(200);
  let call=await lastCall();
  assert.deepEqual(call.body.patch,{'bubble.user':{common:{user:{surface:{fill:{light:'#2563eb',dark:'#1c1c1c'}}}}}});
  assert.equal(call.body.expected_revision,2);
  assert.equal(await fill.getAttribute('data-state'),'own');
  assert.match(await fill.locator('.apr-badge').textContent(),/This agent/);
  assert.match(await fill.locator('.apr-app').textContent(),/App value: tint_strong/,'the inherited value stays beside an override');
  await fill.locator('input[aria-label="Fill Dark"]').fill('#101828');await wait(200);
  call=await lastCall();assert.equal(call.body.expected_revision,3,'each save carries the revision the last one returned');
  assert.deepEqual(call.body.patch['bubble.user'].common.user.surface.fill,{light:'#2563eb',dark:'#101828'});
  assert.match(await page.locator('details[data-component="bubble.user"] .apr-count').textContent(),/1 change/);

  // A tone name saves as a plain word.
  await fill.locator('select[aria-label$="colour type"]').selectOption('tone');
  await fill.locator('select[aria-label$="tone"]').selectOption('accent');await wait(200);
  assert.equal((await lastCall()).body.patch['bubble.user'].common.user.surface.fill,'accent');

  // A number: range-limited by the stepper; saved as a number.
  const alpha=row('user.surface.fill_alpha');
  assert.match(await alpha.locator('.apr-app').textContent(),/not set/);
  assert.equal(await alpha.locator('input[type=number]').getAttribute('max'),'1');
  await alpha.locator('input[type=number]').fill('0.5');await alpha.locator('input[type=number]').blur();await wait(200);
  assert.equal((await lastCall()).body.patch['bubble.user'].common.user.surface.fill_alpha,0.5);

  // Paint nothing: {$none:true}, shown differently from inherited.
  await row('user.surface.ink').locator('button',{hasText:'None'}).click();await wait(200);
  assert.deepEqual((await lastCall()).body.patch['bubble.user'].common.user.surface.ink,{$none:true});
  assert.equal(await row('user.surface.ink').getAttribute('data-state'),'none');
  assert.match(await row('user.surface.ink').locator('.apr-badge').textContent(),/None \(this agent\)/);

  // Use app value deletes the key (patch null) and the badge goes back to Inherited.
  await row('user.surface.fill_alpha').locator('button',{hasText:'Use app value'}).click();await wait(200);
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{common:{user:{surface:{fill_alpha:null}}}}});
  assert.equal(await row('user.surface.fill_alpha').getAttribute('data-state'),'inherited');

  // A layer: Mobile edits go under mobile, and Common's value shows through on the other layers.
  await page.locator('[data-field="appearance-layer"]').selectOption('mobile');await wait(100);
  assert.equal(await row('user.surface.fill').getAttribute('data-state'),'inherited');
  assert.match(await row('user.surface.fill').locator('.apr-app').textContent(),/now accent \(from Common\)/);
  await row('user.max_width_pct').locator('input[type=number]').fill('70');await row('user.max_width_pct').locator('input[type=number]').blur();await wait(200);
  assert.deepEqual((await lastCall()).body.patch,{'bubble.user':{mobile:{user:{max_width_pct:70}}}});
  await page.locator('[data-field="appearance-layer"]').selectOption('common');await wait(100);

  // A 400's reason shows on the row, the row goes back to what it held, and the next save still works.
  const radius=await open('composer');
  const margin=row('surface.margin_px');
  await margin.locator('input[type=text]').fill('1 2');await margin.locator('input[type=text]').blur();await wait(100);
  assert.match(await margin.locator('.cfr-error').textContent(),/one number or four/);
  await page.evaluate(()=>{stub.next={status:400,message:'composer.common.surface.style: Unknown style \'nope\''};});
  await row('surface.style').locator('select').selectOption({index:1});await wait(400);
  assert.match(await row('surface.style').locator('.cfr-error').textContent(),/Unknown style 'nope'/);
  assert.equal(await row('surface.style').getAttribute('data-state'),'inherited','a refused save changes nothing');

  // Contrast warnings are shown, never blocking.
  await fill.locator('select[aria-label$="colour type"]').selectOption('pair');
  await fill.locator('input[aria-label="Fill Light"]').fill('#ffffff');await fill.locator('input[aria-label="Fill Dark"]').fill('#ffffff');await wait(500);
  assert.match(await page.locator('.apr-warnings').textContent(),/contrast 1\.0:1/);

  // Another tab saves first: the next save is a 409; the banner appears and every row locks.
  await page.evaluate(()=>{stub.revision+=5;});
  await row('user.surface.elevation').locator('input[type=number]').fill('3');await row('user.surface.elevation').locator('input[type=number]').blur();await wait(400);
  assert.equal(await page.locator('.apr-banner').isVisible(),true);
  assert.match(await page.locator('.apr-banner').textContent(),/changed elsewhere/);
  assert.match(await row('user.surface.elevation').locator('.cfr-error').textContent(),/changed elsewhere/);
  assert.equal(await row('user.surface.elevation').locator('input[type=number]').isDisabled(),true,'rows lock after a conflict');
  const writes=await page.evaluate(()=>stub.calls.length);
  await row('user.surface.border').locator('select').selectOption('line',{force:true}).catch(()=>{});
  assert.equal(await page.evaluate(()=>stub.calls.length),writes,'a locked editor sends nothing');
  await page.locator('.apr-banner button',{hasText:'Reload'}).click();await wait(300);
  assert.equal(await page.locator('.apr-banner').isHidden(),true);
  assert.equal(await row('user.surface.elevation').locator('input[type=number]').isDisabled(),false);
  await row('user.surface.elevation').locator('input[type=number]').fill('3');await row('user.surface.elevation').locator('input[type=number]').blur();await wait(300);
  assert.equal((await lastCall()).body.patch['bubble.user'].common.user.surface.elevation,3,'saving works again after reload');

  // Styles: add a style, set a key, remove it.
  await page.locator('details[data-part="styles"] summary').click();
  await page.locator('input[aria-label="New style name"]').fill('Bad Name');await page.getByRole('button',{name:'Add style'}).click();
  assert.match(await page.locator('details[data-part="styles"] .cfr-error').last().textContent(),/lowercase/);
  await page.locator('input[aria-label="New style name"]').fill('agent_glass');await page.getByRole('button',{name:'Add style'}).click();await wait(300);
  assert.deepEqual((await lastCall()).body.patch,{styles:{agent_glass:{border:'line'}}});
  const blur=row('styles.agent_glass.backdrop.blur_px');
  await blur.locator('input[type=number]').fill('18');await blur.locator('input[type=number]').blur();await wait(300);
  assert.deepEqual((await lastCall()).body.patch,{styles:{agent_glass:{backdrop:{blur_px:18}}}});
  // The new style is offered as a Style choice.
  assert.equal(await row('surface.style').locator('select option[value="agent_glass"]').count(),1);
  await page.getByRole('button',{name:'Remove style'}).click();await wait(300);
  assert.deepEqual((await lastCall()).body.patch,{styles:{agent_glass:null}});

  // Reset all: two steps, then the overlay is empty and every row is inherited again.
  await page.getByRole('button',{name:/Reset all to app values/}).click();
  await page.getByRole('button',{name:'Yes, reset all'}).click();await wait(300);
  call=await lastCall();assert.equal(call.method,'DELETE');assert.equal(typeof call.body.expected_revision,'number');
  assert.equal(await row('user.surface.fill').getAttribute('data-state'),'inherited');
  assert.equal(await page.evaluate(()=>JSON.stringify(stub.overlay)),'{}');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
