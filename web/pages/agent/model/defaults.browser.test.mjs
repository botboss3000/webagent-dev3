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
 for(const slot of ['role:compaction','role:session_naming','role:run_status','role:manager','role:helper'])
  assert.match(labels[slot],/System default/,slot);
 for(const slot of ['role:decision','role:scout','role:review_decision'])
  assert.match(labels[slot],/Decision default/,slot);
 for(const slot of ['mode:ask','role:image','role:voice','role:dictation'])
  assert.match(labels[slot],/Modes default/,slot);
 // Message review: one tile with two pickers; only its decision model offers None, which is saved as
 // an empty entry and shown again, unlike the default, which removes the choice.
 const review=await page.evaluate(async()=>{
  const {renderPickers,SYSTEM_SLOTS}=await import('/web/pages/agent/model/pickers.js');
  let roster={entry_ids:['m1'],roles:{},mode_models:{}};const saved=[];
  const draft={roster:()=>roster,capabilities:()=>['text','decision'],modelName:id=>id,
   view:()=>({draft:{roster}}),save:async next=>{roster=next.roster;saved.push(structuredClone(roster.roles));}};
  const host=document.getElementById('host');
  const paint=()=>renderPickers(host,draft,SYSTEM_SLOTS.map(s=>['role',...s]),{canEdit:true});paint();
  const pick=key=>host.querySelector('[data-model-slot="role:'+key+'"]');
  const noneOffers=[...host.querySelectorAll('select')].filter(s=>[...s.options].some(o=>/^None/.test(o.textContent))).map(s=>s.dataset.modelSlot);
  const sameTile=pick('review_decision').closest('.model-job-pair')===pick('manager').closest('.model-job-pair');
  const names=[pick('review_decision'),pick('manager')].map(s=>s.getAttribute('aria-label'));
  const choose=async label=>{const s=pick('review_decision');s.value=[...s.options].find(o=>o.textContent.startsWith(label)).value;s.dispatchEvent(new Event('change',{bubbles:true}));await new Promise(r=>setTimeout(r,50));paint();return pick('review_decision').selectedOptions[0].textContent;};
  const shown=[await choose('None'),await choose('m1'),await choose('Decision default')];
  return {noneOffers,sameTile,names,shown,saved};
 });
 assert.deepEqual(review,{noneOffers:['role:review_decision'],sameTile:true,names:['Message review: decision model','Message review: text model'],
  shown:['None (text model only)','m1','Decision default'],saved:[{review_decision:{entry_id:''}},{review_decision:{entry_id:'m1'}},{}]});
 // The save pill names the choice, and undoing it brings no empty model into the list.
 const undone=await page.evaluate(async()=>{
  const {draftChanges,draftedEntries}=await import('/web/pages/agent/model/draft-shelf.js');
  const setup=entry_id=>({roster:{entry_ids:['m1'],roles:{review_decision:{entry_id}}}});
  const view={draft:setup('m1'),published:setup('')};
  const back={draft:setup(''),published:setup('m1')};
  const [change]=draftChanges(view,id=>id);
  return {labels:[change.label,draftChanges(back,id=>id)[0].label],after:change.next().roster,tinted:[...draftedEntries(view)]};
 });
 assert.deepEqual(undone,{labels:['Message review: decision model: none → m1','Message review: decision model: m1 → none'],
  after:{entry_ids:['m1'],roles:{review_decision:{entry_id:''}}},tinted:['m1']});
 assert.deepEqual(errors,[]);
}finally{await browser?.close();server.close();}
