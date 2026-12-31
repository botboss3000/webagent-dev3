import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// Model page default helpers (model-table.js): adding the first decision-capable model marks it the
// Decision default (#383), and when one model holds both the Modes and System defaults while a
// cheaper text model is listed, the status line suggests that one as System default without
// moving it (#384). Stubbed roster; nothing leaves the page.
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +'<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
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
 for(const [label,viewport,touch] of [['desktop',{width:1200,height:900},false],['phone',{width:390,height:844},true]]){
  const context=await browser.newContext({viewport,hasTouch:touch,isMobile:touch});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {mountModelTable}=await import('/web/components/models/model-table.js');
   window.saves=[];let next=0;
   const presets={deepseek:{name:'DeepSeek',base_url:'https://api.deepseek.com',validated:true,models:[]}};
   // "pricey" holds both required defaults; "cheap" is a cheaper text model by its published price.
   const roster=[{entry_id:'pricey',provider:'deepseek',model:'deepseek-pro',display_name:'Pricey'},
    {entry_id:'cheap',provider:'deepseek',model:'deepseek-flash',display_name:'Cheap'}];
   const prices={'deepseek-pro':[10,30],'deepseek-flash':[1,2]};
   const adapter={loadPresets:async()=>presets,
    loadConfig:async()=>({roster,role_assignments:{standard:'pricey',system_default:'pricey'}}),
    fetchModels:async()=>({models:[{id:'deepseek-reasoner',name:'deepseek-reasoner',text_capable:true,decision_capable:true}]}),
    fetchModelInfo:async model=>prices[model]?{cost_input:prices[model][0],cost_output:prices[model][1]}:{},fetchModelUsage:async()=>({}),
    // The server assigns ids; the page reads them back from the same row objects.
    saveRoster:async payload=>{for(const p of payload.providers)if(!p.entry_id)p.entry_id='new'+(++next);
     window.saves.push({ids:payload.providers.map(p=>p.entry_id),roles:{...payload.role_assignments}});return {};}};
   window.table=mountModelTable(document.getElementById('host'),{adapter,agentLocalRoster:true,fetchFn:async()=>new Response('{}')});
   await window.table.reload();
  });
  // The add-model form rows (all but the model search row) are shared config rows, and the
  // Display name help badge sits in its title like other config rows.
  const rows=await page.evaluate(()=>[...document.querySelectorAll('.ac-model-config .ac-model-cfg-row:not(.ac-model-cfg-model)')]
   .filter(r=>r.children.length).map(r=>r.classList.contains('cfr-row')&&!!r.querySelector(':scope > .list-control.ac-model-cfg-control')));
  assert.ok(rows.length>=5&&rows.every(Boolean),label+': add-model rows use cfr-row and list-control');
  assert.equal(await page.locator('.ac-model-config .list-title > .ac-field-tip').count()>0,true,label+': the Display name help sits in its title');
  // Choose the provider, give a key, pick the decision model and add it.
  await page.evaluate(()=>{const sel=[...document.querySelectorAll('select')].find(s=>[...s.options].some(o=>o.value==='deepseek'));
   sel.value='deepseek';sel.dispatchEvent(new Event('change'));
   const key=document.querySelector('input[aria-label="API key"]');key.value='fixture';key.dispatchEvent(new Event('input'));});
  const item=page.locator('.ac-model-item',{hasText:'deepseek-reasoner'}).first();
  await item.waitFor();
  await item.evaluate(n=>n.click());
  await page.locator('.ac-model-add-control button',{hasText:/^Add$/}).evaluate(b=>b.click());
  const status=page.locator('.ac-model-cfg-status');
  await page.waitForFunction(()=>/costs less/.test(document.querySelector('.ac-model-cfg-status')?.textContent||''));
  const last=await page.evaluate(()=>window.saves.at(-1));
  assert.equal(last.roles.decision_default,'new1',label+': the first decision model becomes the Decision default');
  assert.equal(last.roles.system_default,'pricey',label+': the System default is never moved by the suggestion');
  assert.equal(last.roles.standard,'pricey',label+': the Modes default stays');
  const text=await status.textContent();
  assert.match(text,/Pricey serves both Modes and System tasks\. Cheap costs less/,label+': names the cheaper model');
  assert.ok(await status.isVisible(),label+': the suggestion is on screen');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,label+': no sideways page scroll');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
