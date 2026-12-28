import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// MODEL-DETAIL-COLUMNS and MODEL-ROW-MENU (model-table.js): a view with room shows every column,
// one with less scrolls sideways between Model and More, which stay in place, and in a view of 500 px
// or less Model, Usage and More fill it at rest and the name gives way as the details scroll in. The header's line is there in every view. The row's More menu sets its effort, removes it (two presses) and, for the caller's
// own model only, deletes it from My Models.
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +'<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
   +'<link rel="stylesheet" href="/web/components/data-table/data-table.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/reference.css">'
   +'<main id="host" style="padding:12px;max-width:1100px"></main>');return;}
  const file=path.resolve(root,'.'+u);
  if(!['ui','web'].some(top=>file.startsWith(path.join(root,top)+'/')))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const [label,viewport,touch] of [['desktop',{width:1200,height:900},false],['between',{width:620,height:900},false],['phone',{width:390,height:844},true]]){
  const context=await browser.newContext({viewport,hasTouch:touch,isMobile:touch});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  // Kept only for the diagnosis below: the Delete click once hung for 6 s (1 in 40 suite runs) with no cause found.
  const trail=[];const pending=new Set();let dialogOpen=null;
  const note=line=>{trail.push(Date.now()%100000+' '+line);if(trail.length>60)trail.shift();};
  page.on('console',m=>note('console.'+m.type()+' '+m.text().slice(0,160)));
  page.on('dialog',d=>{dialogOpen=d.type()+' '+d.message().slice(0,60);note('dialog '+dialogOpen);});
  page.on('request',r=>pending.add(r.method()+' '+r.url().replace(/^https?:\/\/[^/]+/,'')));
  for(const done of ['requestfinished','requestfailed'])page.on(done,r=>pending.delete(r.method()+' '+r.url().replace(/^https?:\/\/[^/]+/,'')));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  const mount=(menu)=>page.evaluate(async(menu)=>{
   const {mountModelTable}=await import('/web/components/models/model-table.js');
   const host=document.getElementById('host');window.table?.destroy?.();host.replaceChildren();
   window.calls={saves:[],deleted:[]};
   const presets={deepseek:{name:'DeepSeek',base_url:'https://api.deepseek.com',validated:true,efforts:['low','high'],default_effort:'high',models:[]}};
   const roster=[{entry_id:'own',provider:'deepseek',model:'deepseek-flash',display_name:'Fixture own',own_entry:true},
    {entry_id:'shared',provider:'deepseek',model:'deepseek-pro',display_name:'Fixture shared'}];
   const adapter={loadPresets:async()=>presets,loadConfig:async()=>({roster,role_assignments:{standard:'own'}}),
    fetchModelInfo:async()=>({context:1000000,max_output:64000}),fetchModelUsage:async()=>({}),
    saveRoster:async payload=>{window.calls.saves.push(payload.providers.map(p=>[p.entry_id,p.default_effort||'']));return {};},
    deleteMyModel:async id=>{window.calls.deleted.push(id);}};
   const detailColumns=[
    {key:'provider',label:'Provider',width:104,value:(p,info,ctx)=>ctx.providerName},
    {key:'context',label:'Max ctx',value:(p,info)=>info.context?info.context/1e6+'M':''},
    {key:'max_output',label:'Max out',value:(p,info)=>info.max_output?info.max_output/1e3+'K':''},
    {key:'blank',label:'Blank',value:()=>''},
    {key:'effort',label:'Effort',value:p=>p.default_effort||'Default'}];
   window.table=mountModelTable(host,{adapter,agentLocalRoster:true,detailColumns,rowMenuActions:menu,fetchFn:async()=>new Response('{}')});
   await window.table.reload();
   await new Promise(r=>setTimeout(r,100));
  },menu);
  await mount(true);
  const layout=await page.evaluate(()=>{
   const list=document.querySelector('.ac-model-saved-list');const box=list.getBoundingClientRect();
   const row=list.querySelector('.ac-saved-injected:not(.ac-saved-head) .ac-saved-row');
   const at=sel=>row.querySelector(sel).getBoundingClientRect();
   const head=list.querySelector('.ac-saved-injected.ac-saved-head');
   return {narrow:list.classList.contains('is-narrow'),line:parseFloat(getComputedStyle(head).borderBottomWidth),under:parseFloat(getComputedStyle(row.parentNode).borderTopWidth),scrolls:list.scrollWidth>list.clientWidth+1,
    listLeft:box.left,listRight:box.right,
    name:[at('.ac-saved-name-click').left,at('.ac-saved-name-click').right],usage:at('.ac-saved-usage').left,more:at('.ac-saved-roles-cell').right,
    firstCol:at('.ac-saved-col').left,
    cells:[...row.querySelectorAll('.ac-saved-col')].map(c=>c.textContent),
    heads:[...head.querySelectorAll('.ac-saved-col')].map(c=>c.textContent),
    headAligned:Math.abs(head.querySelector('.ac-saved-col[data-col="effort"]').getBoundingClientRect().left-row.querySelector('.ac-saved-col[data-col="effort"]').getBoundingClientRect().left)<1,
    ctxHidden:getComputedStyle(row.querySelector('.ac-saved-ctx')).display==='none',
    overflow:document.documentElement.scrollWidth>innerWidth};
  });
  const where=label;
  assert.deepEqual(layout.heads,['Provider','Max ctx','Max out','Blank','Effort'],where+': a header per column');
  assert.deepEqual(layout.cells,['DeepSeek','1M','64K','—','Default'],where+': each detail, a dash when blank');
  assert.ok(layout.headAligned,where+': header and cells line up');
  assert.ok(layout.ctxHidden,where+': the inline context readout gives way to the columns');
  assert.ok(layout.line>0&&layout.under===0,where+': the line is the header\'s own');
  assert.ok(layout.more<=layout.listRight+1,where+': Model, Usage and More stay in view');
  assert.ok(layout.firstCol>=layout.usage,where+': the details follow Usage at every width');
  // Scrolled to the end, the name and More are where they were, on an opaque ground over the rest.
  const pinned=await page.evaluate(async()=>{
   const list=document.querySelector('.ac-model-saved-list'),rows=[...list.querySelectorAll('.ac-saved-injected:not(.ac-saved-head) .ac-saved-row.datatable-row')],spots=['.datatable-lead','.datatable-main','.datatable-end'];
   const at=()=>rows.map(row=>spots.map(s=>{const r=row.querySelector(':scope > '+s).getBoundingClientRect();return [Math.round(r.left),Math.round(r.right)];}));
   const before=at(),ground=getComputedStyle(rows[1].querySelector(':scope > .datatable-main')).backgroundColor;list.scrollLeft=list.scrollWidth;await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
   const last=rows[1].querySelector('.ac-saved-col:nth-last-child(2)').getBoundingClientRect(),after=at(),moved=list.scrollLeft;list.scrollLeft=0;
   return {before,after,moved,ground,lastRight:last.right,endLeft:after[1][2][0]};
  });
  const still=at=>at.map(([lead,name,end])=>[lead,label==='phone'?name[0]:name,end]);
  assert.deepEqual(still(pinned.after),still(pinned.before),where+': the name and More stay in place');
  if(layout.scrolls){
   assert.ok(pinned.moved>0,where+': it scrolled');
   assert.doesNotMatch(pinned.ground,/rgba\(0, 0, 0, 0\)|transparent/,where+': they cover what goes under them');
   assert.ok(pinned.lastRight<=pinned.endLeft+1,where+': the last detail can be scrolled clear of More');
  }
  if(label!=='phone'){
   assert.equal(layout.narrow,false,where+': the columns stand side by side');
   assert.equal(layout.scrolls,label==='between',where+': it scrolls sideways only when they don\'t all fit');
   assert.ok(layout.firstCol<layout.listRight-60,where+': the details start in view');
   assert.ok(layout.name[1]-layout.name[0]>=190,where+': the name keeps a readable width');
  }else{
   assert.equal(layout.narrow,true,where+': narrow table');
   assert.equal(layout.scrolls,true,where+': the details scroll in from the right');
   assert.ok(Math.abs(layout.usage-layout.name[1]-2)<=2&&layout.firstCol>=layout.more-24-6,where+': Model, Usage and More fill the view '+JSON.stringify(layout));
   const name=pinned.after[1][1];
   assert.ok(name[1]-name[0]>=120&&pinned.endLeft-name[1]>=100,where+': scrolled, the name gives way and stays readable '+JSON.stringify(pinned));
  }
  assert.equal(layout.overflow,false,where+': the page itself never scrolls sideways');
  // A row's details stay at the view's width while the list is scrolled.
  const detail=await page.evaluate(async()=>{
   const list=document.querySelector('.ac-model-saved-list');list.scrollLeft=list.scrollWidth;
   await new Promise(r=>requestAnimationFrame(r));
   list.querySelector('.ac-saved-name-click').click();
   await new Promise(r=>setTimeout(r,300));
   list.scrollLeft=list.scrollWidth;await new Promise(r=>requestAnimationFrame(r));
   const body=list.querySelector('.ac-saved-injected.expanded > .list-body').getBoundingClientRect();const box=list.getBoundingClientRect();
   return {left:body.left-box.left,right:box.right-body.right};
  });
  assert.ok(Math.abs(detail.left)<2&&detail.right>-2,where+': an opened row\'s details stay in view ('+JSON.stringify(detail)+')');
  // The More menu: effort, remove, delete.
  const own=page.locator('.ac-saved-injected[data-entry-id="own"] .ac-saved-roles-btn');
  // Bring it into view first: a scroll after the menu opens closes it.
  await own.scrollIntoViewIfNeeded();await page.waitForTimeout(150);
  await own.click();
  await page.locator('.popover.is-open .ac-saved-roles-popover').waitFor();
  const menuFacts=await page.evaluate(()=>{const pop=document.querySelector('.popover.is-open .ac-saved-roles-popover');
   return {slider:!!pop.querySelector('input[type=range]'),actions:[...pop.querySelectorAll('.popover-item')].map(b=>b.textContent),
    fits:(r=>r.left>=0&&r.right<=innerWidth)(pop.getBoundingClientRect())};});
  assert.deepEqual(menuFacts.actions,['Remove from agent','Delete from My Models'],where+': the menu\'s actions');
  assert.ok(menuFacts.slider,where+': the menu sets the effort');
  assert.ok(menuFacts.fits,where+': the menu fits the window');
  await page.evaluate(()=>{const s=document.querySelector('.popover.is-open .ac-saved-roles-popover input[type=range]');s.value='2';s.dispatchEvent(new Event('input'));s.dispatchEvent(new Event('change'));});
  await page.waitForFunction(()=>window.calls.saves.length===1);
  assert.deepEqual(await page.evaluate(()=>window.calls.saves[0]),[['own','high'],['shared','']],where+': effort saved on the row');
  assert.equal(await page.locator('.ac-saved-injected[data-entry-id="own"] .ac-saved-col[data-col="effort"]').textContent(),'high',where+': the effort column follows');
  const deleteButton=page.locator('.popover.is-open .ac-saved-roles-popover .popover-item',{hasText:'Delete from My Models'});
  try{await deleteButton.click();}
  catch(error){
   // Everything a diagnosis needs, printed so the broker's job receipt keeps it. A dialog left open blocks the
   // page, so each read is bounded.
   const bounded=(promise,ms=1500)=>Promise.race([promise.catch(e=>'failed: '+e.message),new Promise(r=>setTimeout(()=>r('no answer in '+ms+' ms'),ms))]);
   const box=await bounded(deleteButton.boundingBox());
   const state=await bounded(page.evaluate(b=>({viewport:[innerWidth,innerHeight],scroll:[scrollX,scrollY],
    popovers:[...document.querySelectorAll('.ac-saved-roles-popover')].map(n=>n.hidden?'hidden':'open'),
    atPoint:b&&typeof b==='object'?(e=>e&&(e.tagName+'.'+e.className+' "'+(e.textContent||'').trim().slice(0,40)+'"'))(document.elementFromPoint(b.x+b.width/2,b.y+b.height/2)):null,
    calls:window.calls}),box));
   console.error('DIAGNOSIS '+where+' Delete click: '+JSON.stringify({error:error.message.split('\n')[0],dialogOpen,box,state,pending:[...pending],trail}));
   throw error;
  }
  // Cancel keeps the model and the menu behind the dialog; the second time Delete is approved.
  const ask=page.getByRole('dialog',{name:'Delete “Fixture own” from My Models?'});
  await ask.getByRole('button',{name:'Cancel'}).click();await page.locator('.confirm-dialog').waitFor({state:'detached'});
  assert.equal(await page.evaluate(()=>window.calls.deleted.length),0,where+': Cancel deletes nothing');
  await deleteButton.click();await ask.getByRole('button',{name:'Delete'}).click();
  await page.waitForFunction(()=>window.calls.deleted.length===1);
  assert.deepEqual(await page.evaluate(()=>window.calls.deleted),['own'],where+': deleted from My Models');
  // Another person's model has no Delete; Remove asks for a second press.
  const shared=page.locator('.ac-saved-injected[data-entry-id="shared"] .ac-saved-roles-btn');
  await shared.scrollIntoViewIfNeeded();await page.waitForTimeout(150);
  await shared.click();
  await page.locator('.popover.is-open .ac-saved-roles-popover').waitFor();
  const remove=page.locator('.popover.is-open .ac-saved-roles-popover .popover-item');
  assert.deepEqual(await remove.allTextContents(),['Remove from agent'],where+': no Delete for a model that is not the caller\'s');
  await remove.click();
  assert.equal(await remove.textContent(),'Press again to remove from this agent',where+': first press arms');
  assert.equal(await page.evaluate(()=>window.calls.saves.length),1,where+': nothing removed yet');
  await remove.click();
  await page.waitForFunction(()=>window.calls.saves.length===2);
  assert.deepEqual(await page.evaluate(()=>window.calls.saves[1].map(([id])=>id)),['own'],where+': removed from the roster');
  // A viewer who can't change the roster gets no actions.
  await mount(false);
  await page.locator('.ac-saved-roles-btn').first().click();
  await page.locator('.popover.is-open .ac-saved-roles-popover').waitFor();
  assert.equal(await page.locator('.popover.is-open .ac-saved-roles-popover .popover-item').count(),0,where+': read only: no actions');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
