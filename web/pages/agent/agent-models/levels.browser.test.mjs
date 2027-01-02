// Browser fixture: the Models page at a level below Operator (levels.js) with the page's save pill:
// picking the level draws its models, a model is taken away, a default is chosen, a lower level
// follows, and Save sends one patch.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/pages/agent/agent-models/model.css"><link rel="stylesheet" href="/web/components/save-pill/save-pill.css"><style>.save-pill.is-inline{position:fixed;right:16px;bottom:16px;margin:0}</style><main id="host"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [390,1280]){
  const page=await (await browser.newContext({viewport:{width,height:900}})).newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {createModelLevels}=await import('/web/pages/agent/agent-models/levels.js');
   const {mountSavePill}=await import('/web/components/save-pill/save-pill.js');
   const host=document.querySelector('#host'),box=document.createElement('div');host.append(box);
   const names={operator:{name:'Operator'},member:{name:'Member'},visitor:{name:'Visitor'}},order=['operator','member','visitor'];
   const models={big:'Big model',small:'Small model',voice:'Voice model'};
   window.dropShelf=()=>shelf.destroy();window.raiseShelf=(...at)=>shelf.raise(...at);window.calls=[];let revision=0,overlay={};
   const request=async(url,method='GET',body)=>{if(method==='PATCH'){calls.push(structuredClone(body));overlay=body.patch;revision++;}return {overlay:structuredClone(overlay),revision};};
   let shelf=null;
   const levels=createModelLevels(box,{request,agentId:'one',order,names,modes:[['plan','Plan']],changed:()=>shelf.set({changes:levels.changes()}),
    draft:{roster:()=>({entry_ids:['big','small','voice'],roles:{standard:{entry_id:'big'}}}),capabilities:id=>id==='voice'?['voice']:['text'],modelName:id=>models[id]}});
   await levels.ready;
   shelf=mountSavePill(host,{leavePrompt:null,onReset:async()=>levels.reset(),onSave:async()=>{await levels.save();shelf.set({changes:levels.changes()});}});
   const show=id=>{levels.draw(id);shelf.setLevel({levels:order.map(l=>({id:l,name:names[l].name})),value:id,onChange:show});};show('operator');
  });
  const pick=async name=>{await page.locator('.save-pill-level').click();await page.getByRole('menuitemradio',{name}).click();await page.waitForFunction(()=>!document.querySelector('.save-pill-popover'));},choice=id=>page.locator(`[data-entry="${id}"]`);
  assert.equal(await page.locator('.model-level-list').count(),0,'Operators have the page itself');
  await pick('Member');
  assert.equal(await page.locator('.model-level-choice').count(),2,'text models only');
  await choice('big').click();
  assert.equal(await choice('big').isChecked(),false);
  // The last one stays.
  await choice('small').click();
  assert.equal(await choice('small').isChecked(),true);
  await pick('Visitor');
  assert.equal(await choice('big').isDisabled(),true,'a level never has more than the one above');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
  assert.equal(await page.locator('.save-pill-count').textContent(),'1');
  await page.waitForTimeout(700);
  assert.equal(await page.evaluate(()=>{const p=document.querySelector('.save-pill').getBoundingClientRect(),s=document.querySelector('.save-pill-split').getBoundingClientRect();return s.width>60&&s.right<=p.right&&p.left>=0&&p.right<=innerWidth;}),true,'the pill widened to hold Save');
  // On the line of a closed sheet's heading with no room for both, Save stands alone; with room the level is there too.
  for(const [room,level] of [[150,false],[400,true]]){
   await page.evaluate(room=>raiseShelf(true,0,room),room);await page.waitForTimeout(600);
   assert.equal(await page.locator('.save-pill-level').isVisible(),level,'the level in '+room+' px');
   assert.equal(await page.locator('.save-pill-save').isVisible(),true);assert.ok(await page.locator('.save-pill').evaluate(pill=>pill.offsetWidth)<=room);
  }
  await page.evaluate(()=>raiseShelf(false));
  // The app's round chat button stands above the Save pill and what it opens (#630).
  const clear=()=>page.evaluate(()=>{
   const a=document.querySelector('.wa-chat-launcher').getBoundingClientRect(),b=(document.querySelector('.save-pill-popover')||document.querySelector('.save-pill')).getBoundingClientRect();
   return {launcher:a.bottom,shelf:b.top,fromBottom:innerHeight-a.bottom,ok:a.bottom<=b.top,height:b.height};
  });
  await page.addStyleTag({url:'/web/chat/widget/window.css'});
  await page.evaluate(()=>{const el=document.createElement('div');el.className='wa-chat-launcher';el.dataset.position='bottom-right';el.style.position='fixed';el.innerHTML='<button class="wa-launcher-main"></button>';document.body.append(el);});
  await page.locator('.save-pill-more').click();
  await page.waitForSelector('.save-pill-popover.is-open');
  await page.waitForTimeout(400);
  const stands=await clear();
  assert.equal(stands.ok,true,'the button clears the list: '+JSON.stringify(stands));
  assert.ok(stands.fromBottom>=119.5,'never lower than its usual place');
  await page.locator('.save-pill-save').click();
  await page.waitForFunction(()=>calls.length===1&&!document.querySelector('.save-pill.has-changes'));
  assert.deepEqual(await page.evaluate(()=>calls[0]),{patch:{levels:{member:{entry_ids:['small']}}},expected_revision:0});
  // The name follows the agent's order, not the order the level's list was saved in, as the server does.
  await page.evaluate(async()=>{
   const {createModelLevels}=await import('/web/pages/agent/agent-models/levels.js');
   const box=document.createElement('div');box.id='ordered';document.body.append(box);
   const levels=createModelLevels(box,{request:async()=>({overlay:{levels:{member:{entry_ids:['small','big']}}},revision:1}),agentId:'two',order:['operator','member'],names:{},modes:[],changed:()=>{},
    draft:{roster:()=>({entry_ids:['big','small'],roles:{}}),capabilities:()=>['text'],modelName:id=>id}});
   await levels.ready;levels.draw('member');
  });
  assert.match(await page.locator('#ordered').innerText(),/As the level above \(big\)/);
  // Leaving the page takes the pill away and the round button goes back to its usual place.
  await page.evaluate(()=>dropShelf());
  assert.equal(await page.evaluate(()=>getComputedStyle(document.querySelector('.wa-chat-launcher')).bottom),'120px');
  assert.deepEqual(errors,[]);
 }
}finally{await browser?.close();server.close();}
