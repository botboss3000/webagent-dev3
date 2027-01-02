// The shared dropdown joins its list on the side the list opens, whatever the field's rounding,
// and the model catalog's results list hands wheel scrolling back to the page at its ends.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const html=`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">
<link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css">
<link rel="stylesheet" href="/web/components/models/model-table.css">
<style>
 body{margin:0}
 /* A page rule more specific than the shared one, like the Models page's rounded job fields. */
 main#host .round .ac-input{border-radius:12px}
 main#host .pill .ac-input{border-radius:999px}
 main#host .square .ac-input{border-radius:0}
 .slot{padding:8px 12px;width:260px}
 #spacer{height:1400px}
</style>
<main id="host"><div class="slot round"></div><div class="slot pill"></div><div class="slot square"></div>
<div id="scroll-fixture" style="padding:12px;width:300px"></div><div id="spacer"></div></main>`;
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end(html);return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(path.join(root,'web')+'/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
const wait=ms=>new Promise(r=>setTimeout(r,ms));
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const phone of [false,true]){
  const context=await browser.newContext({hasTouch:phone,isMobile:phone,viewport:phone?{width:390,height:700}:{width:1200,height:800}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {createSelect}=await import('/web/components/config-controls/config-controls.js');
   const options=Array.from({length:8},(_,i)=>['m'+i,'Model '+i]);
   for(const kind of ['round','pill','square']){
    const select=createSelect({label:kind,options,value:'m2'});
    document.querySelector('.'+kind).append(select.element);
   }
  });
  const radii=sel=>page.evaluate(sel=>{
   const el=document.querySelector(sel);if(!el)return null;const s=getComputedStyle(el);
   return {tl:parseFloat(s.borderTopLeftRadius),tr:parseFloat(s.borderTopRightRadius),br:parseFloat(s.borderBottomRightRadius),bl:parseFloat(s.borderBottomLeftRadius),h:el.getBoundingClientRect().height,
    top:el.getBoundingClientRect().top,bottom:el.getBoundingClientRect().bottom,left:el.getBoundingClientRect().left,width:el.getBoundingClientRect().width};
  },sel);
  const press=async label=>{await page.locator(`select[aria-label="${label}"]`).dispatchEvent('mousedown',{button:0});await wait(250);};

  // Opening downward: the field's lower corners go square, the list's lower corners take its radius.
  await press('round');
  let field=await radii('select[aria-label="round"]'),list=await radii('.ctl-select-panel');
  assert.equal(await page.locator('.ctl-select-panel').getAttribute('data-placement'),'below');
  assert.deepEqual([field.tl,field.tr,field.bl,field.br],[12,12,0,0],'the field squares the side the list opens on');
  assert.deepEqual([list.tl,list.tr,list.bl,list.br],[0,0,12,12],'the list rounds its far end like the field');
  assert.ok(Math.abs(list.top-field.bottom)<=1.5&&Math.abs(list.left-field.left)<0.5&&Math.abs(list.width-field.width)<0.5,'the list lines up under the field');
  await page.keyboard.press('Escape');await wait(100);
  field=await radii('select[aria-label="round"]');
  assert.deepEqual([field.tl,field.tr,field.bl,field.br],[12,12,12,12],'closing gives the field its corners back');
  // Picking an option is another way to close.
  await press('round');await page.locator('.ctl-select-option',{hasText:'Model 5'}).click();await wait(100);
  field=await radii('select[aria-label="round"]');
  assert.deepEqual([field.bl,field.br],[12,12],'a pick gives the field its corners back');
  assert.equal(await page.locator('select[aria-label="round"]').inputValue(),'m5');

  // A pill keeps half its height at the far end, and so does its list.
  await press('pill');
  field=await radii('select[aria-label="pill"]');list=await radii('.ctl-select-panel');
  assert.ok(field.tl>=field.h/2&&field.bl===0&&field.br===0,'the pill squares only its joining corners');
  assert.ok(Math.abs(list.bl-field.h/2)<0.6&&Math.abs(list.br-field.h/2)<0.6&&list.tl===0,'the list matches the pill rounding');
  await page.mouse.click(5,5);await wait(100);
  assert.equal(await page.locator('.ctl-select-panel').count(),0,'an outside press closes it');
  field=await radii('select[aria-label="pill"]');
  assert.ok(field.bl>1&&field.br>1,'an outside press gives the field its corners back');

  // Another box scrolling on the page leaves an open list alone; the page moving the field closes it.
  await page.evaluate(()=>{const box=document.createElement('div');box.id='beside';box.style.cssText='position:fixed;right:0;bottom:0;width:40px;height:40px;overflow:auto';box.innerHTML='<div style="height:400px"></div>';document.body.append(box);});
  await press('pill');
  await page.evaluate(()=>{document.getElementById('beside').scrollTop=100;});await wait(100);
  assert.equal(await page.locator('.ctl-select-panel').count(),1,'an unrelated scroll keeps it open');
  await page.evaluate(()=>{document.getElementById('beside').remove();document.dispatchEvent(new Event('scroll'));});await wait(100);
  assert.equal(await page.locator('.ctl-select-panel').count(),0,'a scroll of the page closes it');

  // A square field stays square, open or closed.
  await press('square');
  list=await radii('.ctl-select-panel');field=await radii('select[aria-label="square"]');
  assert.deepEqual([list.tl,list.tr,list.bl,list.br,field.tl,field.bl],[0,0,0,0,0,0]);
  await page.keyboard.press('Escape');await wait(100);

  // Near the bottom of the window the list opens upward, and the joining side flips with it.
  await page.evaluate(()=>{const slot=document.querySelector('.round');slot.style.position='fixed';slot.style.bottom='4px';slot.style.left='0';});
  await press('round');
  field=await radii('select[aria-label="round"]');list=await radii('.ctl-select-panel');
  assert.equal(await page.locator('.ctl-select-panel').getAttribute('data-placement'),'above');
  assert.deepEqual([field.tl,field.tr,field.bl,field.br],[0,0,12,12],'opening upward squares the top corners');
  assert.deepEqual([list.tl,list.tr,list.bl,list.br],[12,12,0,0],'and rounds the list top');
  assert.ok(Math.abs(list.bottom-field.top)<=1.5,'the list sits on top of the field');
  await page.keyboard.press('Escape');await wait(100);
  field=await radii('select[aria-label="round"]');
  assert.deepEqual([field.tl,field.tr],[12,12]);
  await page.evaluate(()=>{const slot=document.querySelector('.round');slot.style.position='';slot.style.bottom='';slot.style.left='';});

  if(!phone){
   // The model catalog's results list: a wheel at its end, or over an empty list, scrolls the page.
   await page.evaluate(()=>{
    const host=document.getElementById('scroll-fixture');
    host.innerHTML='<div class="ac-model-results-panel" id="full"></div><div class="ac-model-results-panel" id="empty"><div class="ac-model-results-empty">No models match</div></div>';
    const full=document.getElementById('full');
    for(let i=0;i<30;i++){const row=document.createElement('div');row.className='ac-model-item';row.textContent='Model '+i;full.append(row);}
   });
   const box=async id=>page.locator('#'+id).boundingBox();
   // A wheel scroll lands asynchronously (smoothly): wait until the list or the page has moved, then
   // a little longer for the motion to finish, instead of a fixed 400 ms that ran short under load.
   const moved=()=>page.evaluate(()=>({list:[...document.querySelectorAll('.ac-model-results-panel')].map(n=>n.scrollTop).join(),page:scrollY}));
   const wheelOver=async(id,dy)=>{await page.evaluate(()=>window.scrollTo(0,0));await page.waitForFunction(()=>scrollY===0);
    const b=await box(id);const before=JSON.stringify(await moved());
    await page.mouse.move(b.x+b.width/2,b.y+b.height/2);await page.mouse.wheel(0,dy);
    const end=Date.now()+5000;while(JSON.stringify(await moved())===before&&Date.now()<end)await wait(25);
    for(let last='';;){const now=JSON.stringify(await moved());if(now===last)break;last=now;await wait(100);}};
   await wheelOver('full',120);
   let state=await page.evaluate(()=>({list:document.getElementById('full').scrollTop,page:scrollY}));
   assert.ok(state.list>0&&state.page===0,'a list with rows scrolls itself first');
   await page.evaluate(()=>{const el=document.getElementById('full');el.scrollTop=el.scrollHeight;});
   await wheelOver('full',120);
   state=await page.evaluate(()=>scrollY);
   assert.ok(state>0,'at the end of its rows the wheel scrolls the page');
   await wheelOver('empty',120);
   state=await page.evaluate(()=>scrollY);
   assert.ok(state>0,'an empty list lets the page scroll');
  }
  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('config-controls browser test passed');
}finally{await browser?.close();server.close();}
