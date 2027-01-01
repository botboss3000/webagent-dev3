import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// MODEL-DETAIL-COLUMNS (model-table.js, model-columns.js): a view with room shows every column,
// one with less scrolls sideways between Model and More, which stay in place, and in a view of 500 px
// or less Model, Usage and More fill it at rest and the name gives way as the details scroll in. The header's line is there in every view. Every detail is a cell: effort and backups open a popover, a number
// is typed in place, Leave takes two presses and Delete is for the caller's own model only.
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
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  const mount=editable=>page.evaluate(async editable=>{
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
    'effort','backup','provider',
    {key:'context',label:'Max Ctx',value:(p,info)=>info.context?info.context/1e6+'M':''},
    {key:'max_output',label:'Max Out',value:(p,info)=>info.max_output?info.max_output/1e3+'K':''},
    {key:'blank',label:'Blank',value:()=>''},
    {key:'limit',label:'Limit',value:()=>'100K',edit:()=>({kind:'number',name:'Limit',current:100000,placeholder:'',save:async n=>{window.calls.limit=n;}})},'leave','delete'];
   window.table=mountModelTable(host,{adapter,agentLocalRoster:true,detailColumns,columnsId:'fixture',editable,fetchFn:async()=>new Response('{}')});
   await window.table.reload();
   await new Promise(r=>setTimeout(r,100));
  },editable);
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
  assert.deepEqual(layout.heads,['Effort','Backup','Provider','Max Ctx','Max Out','Blank','Limit','Leave','Delete'],where+': a header per column');
  assert.deepEqual(layout.cells.slice(0,7).map(t=>t.replace('✓','').trim()),['Def','0','DeepSeek','1M','64K','—','100K'],where+': each detail, a dash when blank');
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
  // Everything about a model is in its columns, so nothing opens under a row.
  assert.equal(await page.locator('.ac-model-saved-list .list-body').count(),0,where+': nothing opens');
  const cell=(id,key)=>page.locator('.ac-saved-injected[data-entry-id="'+id+'"] [data-col="'+key+'"]');
  const pop=page.locator('.popover.is-open');
  // Effort opens a small popover with the slider; the cell follows in a short word.
  await cell('own','effort').getByRole('button').click();await pop.locator('input[type=range]').waitFor();
  assert.ok(await pop.evaluate(n=>{const r=n.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth;}),where+': the popover fits the window');
  await pop.locator('input[type=range]').evaluate(s=>{s.value='2';s.dispatchEvent(new Event('input'));s.dispatchEvent(new Event('change'));});
  await page.waitForFunction(()=>window.calls.saves.length===1);
  assert.deepEqual(await page.evaluate(()=>window.calls.saves[0]),[['own','high'],['shared','']],where+': effort saved on the row');
  assert.match(await cell('own','effort').innerText(),/High/,where+': the effort column follows');
  await page.keyboard.press('Escape');await pop.waitFor({state:'detached'});
  // Backups: their number, and a popover to add one.
  assert.match(await cell('own','backup').innerText(),/0/);
  await cell('own','backup').getByRole('button').click();await pop.locator('select').selectOption('shared');await pop.getByRole('button',{name:'Add backup'}).click();
  await page.waitForFunction(()=>window.calls.saves.length===2);
  assert.match(await cell('own','backup').innerText(),/1/,where+': the number of backups follows');
  await page.keyboard.press('Escape');
  // A number is typed in its cell.
  await cell('own','limit').getByRole('button').click();await cell('own','limit').locator('input').fill('180k');await page.keyboard.press('Enter');
  await page.waitForFunction(()=>window.calls.limit===180000);
  // A press outside an open field only ends the editing; the next one opens the other field.
  await cell('own','limit').getByRole('button').click();await cell('own','limit').locator('input').waitFor();
  await cell('shared','limit').getByRole('button').click();
  assert.equal(await page.locator('.mt-cell-field').count(),0,where+': only ended');
  await cell('shared','limit').getByRole('button').click();
  assert.equal(await cell('shared','limit').locator('input').count(),1,where+': the next press opens');
  await page.keyboard.press('Escape');
  // Delete asks first and is offered for the caller's own model only.
  const ask=page.getByRole('dialog',{name:'Delete “Fixture own” from My Models?'});
  await cell('own','delete').getByRole('button').click();
  await ask.getByRole('button',{name:'Cancel'}).click();await page.locator('.confirm-dialog').waitFor({state:'detached'});
  assert.equal(await page.evaluate(()=>window.calls.deleted.length),0,where+': Cancel deletes nothing');
  await cell('own','delete').getByRole('button').click();await ask.getByRole('button',{name:'Delete'}).click();
  await page.waitForFunction(()=>window.calls.deleted.length===1);
  assert.deepEqual(await page.evaluate(()=>window.calls.deleted),['own'],where+': deleted from My Models');
  assert.equal(await cell('shared','delete').getByRole('button').count(),0,where+': no Delete for a model that is not the caller\'s');
  // Leave takes a second press.
  const saves=await page.evaluate(()=>window.calls.saves.length),leave=cell('shared','leave').getByRole('button');
  await leave.click();await page.waitForTimeout(500);
  assert.equal(await page.evaluate(()=>window.calls.saves.length),saves,where+': the first press only arms it');
  await leave.click();await page.waitForFunction(n=>window.calls.saves.length>n,saves);
  assert.deepEqual(await page.evaluate(()=>window.calls.saves.at(-1).map(([id])=>id)),['own'],where+': it left the agent');
  // A viewer who can't change the roster gets plain text.
  await mount(false);
  assert.equal(await page.locator('[data-col="effort"] button, [data-col="leave"] button, [data-col="delete"] button').count(),0,where+': read only: nothing to press');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
