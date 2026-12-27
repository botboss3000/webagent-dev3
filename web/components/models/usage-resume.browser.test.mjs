import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// USAGE-RESUME and CATALOG-BACKUPS (model-table.js): an agent page shows the usage-limit resume
// switch only on the caller's own bridge models, and flipping it saves the row's value; the catalog
// page shows a Backups list (saved as `backups`) and the switch on its bridge models.
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +'<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
   +'<link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css">'
   +'<link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/reference.css">'
   +'<main id="host" style="padding:12px;max-width:1100px"></main>');return;}
  const file=path.resolve(root,'.'+u);
  if(!['ui','web'].some(top=>file.startsWith(path.join(root,top)+'/')))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const [label,viewport,touch,light] of [['desktop dark',{width:1200,height:900},false,false],['phone light',{width:390,height:844},true,true]]){
  const context=await browser.newContext({viewport,hasTouch:touch,isMobile:touch});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
  const mount=(catalogOnly)=>page.evaluate(async(catalogOnly)=>{
   const {mountModelTable}=await import('/web/components/models/model-table.js');
   const host=document.getElementById('host');window.table?.destroy?.();host.replaceChildren();
   window.saves=[];
   const presets={deepseek:{name:'DeepSeek',base_url:'https://api.deepseek.com',validated:true,efforts:[],default_effort:'',models:[]},
    claude_bridge:{name:'Claude Bridge',base_url:'bridge://claude',validated:true,efforts:[],default_effort:'',models:[]}};
   const roster=catalogOnly
    ?[{entry_id:'opus',provider:'claude_bridge',model:'claude-opus',display_name:'Opus',catalog_origin:'platform'},
      {entry_id:'sonnet',provider:'claude_bridge',model:'claude-sonnet',display_name:'Sonnet',catalog_origin:'platform'}]
    :[{entry_id:'mine',provider:'claude_bridge',model:'claude-opus',display_name:'My bridge',own_entry:true},
      {entry_id:'cat',provider:'claude_bridge',model:'claude-opus',display_name:'Catalog bridge',catalog_origin:'platform'},
      {entry_id:'ds',provider:'deepseek',model:'deepseek-flash',display_name:'Own deepseek',own_entry:true}];
   const adapter={loadPresets:async()=>presets,loadConfig:async()=>({roster,role_assignments:{}}),
    fetchModelInfo:async()=>({}),fetchModelUsage:async()=>({}),
    saveRoster:async payload=>{window.saves.push(payload.providers.map(p=>({id:p.entry_id,resume:p.auto_resume_on_usage_reset,backups:p.backups})));return {};}};
   window.table=mountModelTable(host,{adapter,agentLocalRoster:true,catalogOnly,fetchFn:async()=>new Response('{}')});
   await window.table.reload();
   await new Promise(r=>setTimeout(r,100));
  },catalogOnly);
  const open=name=>page.evaluate(async name=>{
   const row=[...document.querySelectorAll('.ac-saved-injected:not(.ac-saved-head)')].find(r=>r.textContent.includes(name));
   row.querySelector('.ac-saved-name-click').click();await new Promise(r=>setTimeout(r,400));
   const resume=row.querySelector('.ac-model-meta-usage-resume');
   const box=resume?.getBoundingClientRect();
   return {resume:!!resume,backups:!!row.querySelector('.ac-model-meta-aliases')&&row.querySelector('.ac-model-meta-aliases .ac-model-meta-k').textContent,
    fits:!box||box.right<=innerWidth+1,overflow:document.documentElement.scrollWidth>innerWidth};
  },name);
  // Agent page: own bridge row only.
  await mount(false);
  const mine=await open('My bridge');
  assert.equal(mine.resume,true,label+': own bridge model has the switch');
  assert.equal(mine.fits,true,label+': the switch stays inside the view');
  assert.equal(mine.overflow,false,label+': no sideways page scroll');
  await page.locator('.ac-model-meta-usage-resume .conn-toggle-wrap').click();
  await page.waitForTimeout(500);
  const saved=await page.evaluate(()=>window.saves.at(-1));
  assert.equal(saved.find(r=>r.id==='mine').resume,true,label+': flipping the switch saves it on');
  await mount(false);
  assert.equal((await open('Catalog bridge')).resume,false,label+': a catalog bridge model shows no switch on an agent page');
  await mount(false);
  assert.equal((await open('Own deepseek')).resume,false,label+': a non-bridge model shows no switch');
  // Catalog page: Backups list and switch.
  await mount(true);
  const opus=await open('Opus');
  assert.equal(opus.backups,'Backups:',label+': a catalog model has a Backups list');
  assert.equal(opus.resume,true,label+': a catalog bridge model has the switch');
  await page.locator('.ac-model-meta-aliases select').selectOption('sonnet');
  await page.locator('.ac-model-meta-aliases button[aria-label="Add backup"], .ac-model-meta-aliases button[title="Add backup"]').first().click();
  await page.waitForTimeout(500);
  const catalogSave=await page.evaluate(()=>window.saves.at(-1));
  assert.deepEqual(catalogSave.find(r=>r.id==='opus').backups,['sonnet'],label+': adding a backup saves it');
  assert.deepEqual(errors,[],label+': no page errors');
  await context.close();
 }
 console.log('usage-resume: ok');
}finally{await browser?.close();server.close();}
