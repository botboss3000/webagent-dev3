import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// Saving the agent Model page's draft must not raise the old "Model changes saved" notice.
const root=path.resolve(new URL('../../../../',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/components/models/models-base.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  if(u.startsWith('/config/')){res.setHeader('content-type','application/json');res.end('{}');return;}
  if(u.startsWith('/api/v3/')){res.statusCode=404;res.setHeader('content-type','application/json');res.end('{"detail":"stub"}');return;}
  const file=path.resolve(root,'.'+u);
  if(!['ui','web'].some(top=>file.startsWith(path.join(root,top)+'/')))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const state={revision:2,publishCalls:0,
    draft:{roster:{agent_id:'one',entry_ids:['m1'],roles:{standard:{entry_id:'m1'},compaction:{entry_id:'m1'}},efforts:{},aliases:{},compaction:{}},compaction:{}},
    published:{roster:{agent_id:'one',entry_ids:['m1'],roles:{standard:{entry_id:'m1'}},efforts:{},aliases:{},compaction:{}},compaction:{}}};
   window.stub=state;
   const clone=v=>structuredClone(v);
   const catalog=()=>({can_manage:true,caller_id:'u1',agent_owner_id:'u1',
    catalog:{entries:{m1:{id:'m1',owner_id:'u1',connection_id:'c1',upstream_model:'deepseek-flash',display_name:'Fixture model',capabilities:['text','decision'],allowed_agents:['one'],revision:1}},
     connections:{c1:{id:'c1',owner_id:'u1',transport:'deepseek',credential_ref:'provider_credential:x',allowed_agents:['one'],revision:1,revoked:false}},
     agent_models:{one:clone(state.published.roster)},platform_sources:{}},adoptions:{}});
   const defaults={trigger_percent:60,ceiling_tokens:128000,output_tokens:4096,tail_percent:15,tail_floor_tokens:8000,summary_tokens:4000,max_summary_tokens:16000,summary_reserve_tokens:16000,merge_percent:15,merge_floor_tokens:8000,min_fold_tokens:1000};
   const drift=()=>({revision:state.revision,draft:clone(state.draft),published:clone(state.published),stale:false,problems:[],
    models:{m1:{name:'Fixture model',context_tokens:128000,max_output_tokens:8192,limits:{output_tokens:4096,trigger_tokens:100000}}},
    defaults,pending_keys:[],fixed_tokens:0});
   const request=async(url,method='GET',body)=>{
    const [path]=url.split('?');
    if(method==='GET'&&path==='/models/agents/one/identity')return {member_access:{},execution_modes:[]};
    if(method==='GET'&&path==='/agents/one/embed')return {config:{enabled:false}};
    if(method==='GET'&&path==='/models/catalog')return catalog();
    if(method==='GET'&&path==='/models/agents/one/model-draft')return drift();
    if(method==='GET'&&path==='/models/providers')return {providers:[{provider:'deepseek',name:'DeepSeek',base_url:'https://api.deepseek.com',validated:true,efforts:[],models:[]}]};
    if(method==='GET'&&path==='/models/connections/c1')return {connected:true,account_email:'',authorization:null};
    if(method==='GET'&&path==='/models/me/catalog')return {entries:[],available_platform_models:[],selected_platform_ids:[],aliases:{},revision:1,default_entry_id:null};
    if(method==='GET'&&path==='/models/agents/one/credentials')return {credentials:[]};
    if(method==='GET'&&path==='/models/bridge/clients')return {clients:[]};
    if(method==='POST'&&path==='/models/agents/one/model-draft/publish'){
     if(body.revision!==state.revision)throw Object.assign(Error('changed'),{status:409});
     state.publishCalls++;state.published=clone(state.draft);state.revision++;return drift();
    }
    if(method==='PUT'&&path==='/models/agents/one/model-draft'){
     if(body.revision!==state.revision)throw Object.assign(Error('changed'),{status:409});
     state.draft=clone(body.draft);state.revision++;return drift();
    }
    throw Object.assign(Error('Unstubbed route '+method+' '+url),{status:404});
   };
   const {mountSelectionTable}=await import('/web/pages/agent/agent-models/page.js');
   await mountSelectionTable(document.getElementById('host'),{request,agentId:'one',onAssignment:async()=>{}});
  });
  const shelf=page.locator('.save-pill');
  await page.waitForSelector('.save-pill.has-changes');
  assert.equal(await shelf.locator('.save-pill-count').textContent(),'1','the draft change is offered for saving');
  await shelf.locator('.save-pill-save').click();
  await page.waitForFunction(()=>window.stub.publishCalls===1);
  await new Promise(r=>setTimeout(r,600));
  assert.equal(await page.locator('[data-notification-key="model-published"]').count(),0,'no model-published notification after Save');
  assert.equal(await page.getByText('Model changes saved',{exact:false}).count(),0,'no "Model changes saved" toast');
  assert.equal(await page.locator('.save-pill.has-changes').count(),0,'the saved draft leaves nothing to save');
  // The Compaction slider: a key moves the trigger, and Save includes an edit still waiting to be saved.
  assert.doesNotMatch(await page.locator('.mcs').innerText(),/NaN|Infinity|null/,'the slider shows real sizes');
  const nudge=()=>document.querySelector('.mcs-mk-trigger').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',bubbles:true}));
  await page.evaluate(nudge);
  await page.waitForSelector('.save-pill.has-changes');
  await page.evaluate(()=>{
   document.querySelector('.mcs-mk-trigger').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',bubbles:true}));
   document.querySelector('.save-pill-save').click();
  });
  await page.waitForFunction(()=>window.stub.publishCalls===2);
  assert.equal(await page.evaluate(()=>window.stub.published.compaction.trigger_percent),62,'Save published the last edit');
  // "Models / Providers" shows one kind of row at a time.
  const shown=()=>page.evaluate(()=>['[data-mt-uid]','.mt-provider-row'].map(s=>[...document.querySelectorAll('.ac-saved-injected'+s)].filter(e=>e.offsetHeight).length));
  assert.deepEqual(await shown(),[1,0],'models first');
  await page.getByRole('button',{name:'Providers',exact:true}).click();
  assert.deepEqual(await shown(),[0,1],'then providers');
  await page.getByRole('button',{name:'Models',exact:true}).click();
  assert.deepEqual(await shown(),[1,0],'and back');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,'no sideways scroll');
  // Max ceiling: automatic until edited, up to the model's full limit, blank returns to automatic.
  await page.evaluate(async()=>{
   const {createCatalogLimits,rowLimit}=await import('/web/pages/agent/agent-models/compaction.js');
   const model={context_tokens:900000,full_context_tokens:1000000,context_source:'reported',limits:{ceiling_tokens:900000,output_tokens:64000,trigger_tokens:540000}};
   const draft={view:()=>({models:{b1:model},draft:{compaction:{}}})};
   const host=document.createElement('div');host.id='ceiling-catalog';document.body.append(host);
   createCatalogLimits(draft).mount(host,window['ceiling-catalog']={entry_id:'b1',compaction:null},async()=>{});
   // On an agent the same limit is a column of the models table.
   const row={entry_id:'b1',compaction:null},limit=()=>rowLimit(draft,row,'ceiling_tokens',async()=>{});
   const before=limit();await limit().save(950000);const set=limit().current;
   let refused='';try{await limit().save(1000001);}catch(error){refused=error.message;}
   const kept=limit().current;await limit().save(undefined);
   window.agentCeiling={placeholder:before.placeholder,current:before.current,set,refused,kept,row:row.compaction};
  });
  assert.deepEqual(await page.evaluate(()=>window.agentCeiling),{placeholder:'900,000 (automatic)',current:null,set:950000,
   refused:'Enter a whole number from 32,768 to 1,000,000, or leave it blank for automatic.',kept:950000,row:null});
  for(const id of ['ceiling-catalog']){
   const line=page.locator('#'+id+' .ct-line',{hasText:'Max ceiling:'});
   const set=async value=>{await line.locator('.ct-v').click();await line.locator('.ct-field').fill(value);await line.locator('.ct-field').press('Enter');await line.locator('.ct-v').waitFor();};
   assert.match(await line.textContent(),/900,000 \(automatic, 10% below 1,000,000\)/);
   await set('950,000');
   assert.match(await line.textContent(),/950,000 \(set here\)/);
   assert.deepEqual(await page.evaluate(id=>window[id].compaction,id),{ceiling_tokens:950000});
   await set('1000001');
   assert.match(await line.locator('.ct-error').textContent(),/32,768 to 1,000,000/,'never past the full limit');
   assert.deepEqual(await page.evaluate(id=>window[id].compaction,id),{ceiling_tokens:950000});
   await set('');
   assert.equal(await page.evaluate(id=>window[id].compaction,id),null,'blank is automatic again');
  }
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,'the ceiling line fits');
  // An agent with no model yet: the server names no ceiling and the slider still draws.
  await page.evaluate(async()=>{
   const {mountCompactionCard}=await import('/web/pages/agent/agent-models/compaction-slider.js');
   const host=document.createElement('div');host.id='bare';document.body.append(host);
   mountCompactionCard(host,{view:()=>({draft:{compaction:{}},published:{compaction:{}},models:{},defaults:{ceiling_tokens:null}}),roster:()=>({entry_ids:[]}),save:async()=>{}},{canManage:true});
  });
  assert.match(await page.locator('#bare .mcs-ceil').textContent(),/^Ceiling [1-9]/,'a fallback ceiling');
  assert.doesNotMatch(await page.locator('#bare').innerText(),/NaN|Infinity/);
  // A model whose tokens hold few bytes has less room for the fixed context: the card names it, and Resolve lowers the output.
  const dense=await page.evaluate(async()=>{
   const {mountCompactionCard}=await import('/web/pages/agent/agent-models/compaction-slider.js');
   const mount=ratio=>{
    const host=document.createElement('div');host.id='dense-'+ratio;document.body.append(host);
    let compaction={output_tokens:30000,trigger_percent:70};
    return mountCompactionCard(host,{view:()=>({draft:{compaction,roster:{entry_ids:['d1'],compaction:{}}},published:{compaction:{}},fixed_tokens:40000,
     models:{d1:{name:'Dense model',context_tokens:128000,full_context_tokens:128000,max_output_tokens:64000,bytes_per_token:ratio}},
     defaults:{trigger_percent:60,ceiling_tokens:128000,output_tokens:30000,tail_percent:15,tail_floor_tokens:8000,summary_tokens:4000,max_summary_tokens:12288,summary_reserve_tokens:12288,merge_percent:15,merge_floor_tokens:8000,min_fold_tokens:1000}}),
     roster:()=>({entry_ids:['d1']}),save:async next=>{compaction=next.compaction;}},{canManage:true});
   };
   window.denseCard=mount(2);
   return {open:mount(4).problems('d1'),dense:window.denseCard.problems('d1')};
  });
  assert.deepEqual(dense.open,[],'4 bytes per token fits');
  assert.equal(dense.dense.length,1);
  assert.match(dense.dense[0],/can take 104,576 tokens on this model, and one request holds 98,000/);
  assert.match(await page.locator('#dense-2').innerText(),/Sets Output to 23k/i,'Resolve offers a lower output reservation');
  if(process.env.SHOTS)await page.locator('#dense-2').screenshot({path:process.env.SHOTS+'/dense-'+(touch?'phone':'desktop')+'.png'});
  await page.locator('#dense-2').getByRole('button',{name:'Resolve'}).click();
  assert.deepEqual(await page.evaluate(()=>window.denseCard.problems('d1')),[],'Resolve makes it fit');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,'the warning fits');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
console.log('agent model save: no model-published toast, slider edits, max ceiling and the providers view, desktop and phone pass');
