import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// Empty system slots offer the System default, decision jobs the Decision default and empty
// mode and media slots the Modes default.
const root=path.resolve(new URL('../../../../',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><main id="host"></main>');return;}
  if(u.startsWith('/config/')){res.setHeader('content-type','application/json');res.end('{}');return;}
  const file=path.resolve(root,'.'+u);
  if(!['ui','web'].some(top=>file.startsWith(path.join(root,top)+'/')))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 const page=await browser.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.goto('http://127.0.0.1:'+server.address().port+'/');
 const labels=await page.evaluate(async()=>{
  const {renderPickers,SYSTEM_SLOTS}=await import('/web/pages/agent/model/pickers.js');
  const roster={entry_ids:['m1'],roles:{},mode_models:{}};
  const draft={roster:()=>roster,capabilities:()=>['text','image','voice','decision','transcription'],modelName:(id)=>id,
   view:()=>({draft:{roster}}),save:async()=>{}};
  const host=document.getElementById('host');
  renderPickers(host,draft,[['mode','ask','Ask','','text'],...SYSTEM_SLOTS.map(s=>['role',...s]),['role','compaction','Compaction','','text']],{canEdit:true});
  return Object.fromEntries([...host.querySelectorAll('[data-model-slot]')].map(el=>{
   const select=el.tagName==='SELECT'?el:el.querySelector('select');
   const first=select?select.options[0].textContent:(el.textContent||'');
   return [el.dataset.modelSlot,first.trim()];
  }));
 });
 for(const slot of ['role:compaction','role:session_naming','role:run_status','role:admission','role:manager','role:helper'])
  assert.match(labels[slot],/System default/,slot);
 for(const slot of ['role:decision','role:scout'])
  assert.match(labels[slot],/Decision default/,slot);
 for(const slot of ['mode:ask','role:image','role:voice','role:dictation'])
  assert.match(labels[slot],/Modes default/,slot);
 assert.deepEqual(errors,[]);
}finally{await browser?.close();server.close();}
