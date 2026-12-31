import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// The add-model form's Test row: which providers have it, what it sends, its result, and the
// "Not tested" mark in the provider list, and a provider of the person's own (Custom), on desktop and phone. Stubbed adapter; nothing leaves the page.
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
   const {providerPresets}=await import('/web/components/models/provider-presets.js');
   const file={base_url:'https://api.example.com/v1',api_style:'openai',models:[]};
   const presets=providerPresets([{...file,provider:'fresh',name:'Fresh',untested:true},{...file,provider:'hidden',name:'Hidden',listed:false},
    {provider:'faulty',name:'Faulty',base_url:'',error:'bad file'},{provider:'coded',name:'Coded',base_url:'https://coded.example.com'}]);
   window.sent=[];window.answers=[
    {passed:false,untested:true,reported:true,steps:[{name:'Model list',result:'skipped',detail:"No usable list; type the model's name"},
     {name:'Reply',result:'failed',detail:'The provider rejected the request because one of its fields is not supported there'}]},
    {passed:true,untested:false,reported:false,steps:[{name:'Model list',result:'passed',detail:'1 models'},{name:'Reply',result:'passed',detail:'Answered'},{name:'Tool call',result:'passed',detail:'Used a tool'}]}];
   const adapter={loadPresets:async()=>presets,loadConfig:async()=>({roster:[],role_assignments:{}}),
    fetchModels:async input=>{window.asked=input;if(input.provider==='custom')throw Error('No usable list');return {models:[{id:'model-a',name:'model-a',text_capable:true}]};},
    fetchModelInfo:async()=>({}),fetchModelUsage:async()=>({}),saveRoster:async({providers})=>{window.saved=providers.map(p=>({...p}));providers.forEach((p,i)=>{p.entry_id=p.entry_id||'saved-'+i;});return {providers};},
    testProvider:async input=>{window.sent.push(input);return window.answers.shift();}};
   window.table=mountModelTable(document.getElementById('host'),{adapter,agentLocalRoster:true,catalogOnly:true,inlineCatalogAdd:true,manualModelEntry:true,fetchFn:async()=>new Response('{}')});
   await window.table.reload();
   window.choose=id=>{const sel=[...document.querySelectorAll('select')].find(s=>[...s.options].some(o=>o.value==='fresh'));
    sel.value=id;sel.dispatchEvent(new Event('change'));};
  });
  const options=await page.evaluate(()=>[...[...document.querySelectorAll('select')].find(s=>[...s.options].some(o=>o.value==='fresh')).options]
   .map(o=>[o.value,o.textContent,o.disabled]));
  const option=id=>options.find(o=>o[0]===id);
  assert.deepEqual(option('fresh'),['fresh','Fresh (Not tested)',false],label+': an untested provider is marked and can be chosen');
  assert.equal(option('hidden'),undefined,label+': an unlisted provider is not offered');
  assert.equal(option('faulty')[2],true,label+': a provider with a broken file can not be chosen');
  const row=page.locator('.ac-provider-test'),button=row.locator('button'),text=row.locator('[role=status]');
  await page.evaluate(()=>window.choose('coded'));
  await row.waitFor({state:'hidden'});
  await page.evaluate(()=>window.choose('fresh'));
  await row.waitFor();
  assert.equal(await button.isDisabled(),true,label+': no test without a key');
  assert.match(await text.textContent(),/Nobody has tested this provider here yet.*Enter an API key first/);
  await page.evaluate(()=>{const key=document.querySelector('input[aria-label="API key"]');key.value='fixture-key';key.dispatchEvent(new Event('input'));});
  const item=page.locator('.ac-model-item',{hasText:'model-a'}).first();
  await item.waitFor();await item.evaluate(n=>n.click());
  await page.waitForFunction(()=>!document.querySelector('.ac-provider-test button').disabled);
  const press=async()=>{const at=await button.evaluate(b=>{b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};});
   assert.equal(await page.evaluate(p=>!!document.elementFromPoint(p.x,p.y)?.closest('.ac-provider-test button'),at),true,label+': the button is reachable');
   await page.mouse.click(at.x,at.y);};
  await press();
  await page.waitForFunction(()=>/did not pass/.test(document.querySelector('.ac-provider-test').textContent));
  assert.deepEqual(await page.evaluate(()=>window.sent[0]),{provider:'fresh',api_key:'fixture-key',model:'model-a'});
  assert.match(await text.textContent(),/✗ Reply: .*You can still add the model\. The administrators were told\./);
  if(process.env.SHOTS)await page.screenshot({path:`${process.env.SHOTS}/provider-test-${label}-failed.png`});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,label+': no sideways page scroll');
  await press();
  await page.waitForFunction(()=>/This provider works/.test(document.querySelector('.ac-provider-test').textContent));
  assert.equal(await page.evaluate(()=>[...document.querySelectorAll('option')].find(o=>o.value==='fresh').textContent),'Fresh',label+': a passed test lifts the mark');
  if(process.env.SHOTS)await page.screenshot({path:`${process.env.SHOTS}/provider-test-${label}-passed.png`});
  // A provider of the person's own: its address and format are asked, any model name can be typed.
  await page.evaluate(()=>{window.answers=[{passed:true,untested:false,reported:false,steps:[{name:'Reply',result:'passed',detail:'Answered'}]}];window.choose('_custom');});
  const style=page.locator('.list-row',{hasText:'API style'}).locator('select');
  await style.waitFor();
  assert.match(await text.textContent(),/You have not tested this provider yet.*Enter a base URL first/);
  await page.evaluate(()=>{const set=(input,value)=>{input.value=value;input.dispatchEvent(new Event('input'));};
   set([...document.querySelectorAll('.list-row')].find(r=>r.textContent.startsWith('Base URL')).querySelector('input'),'https://llm.example.com/v1/');
   set(document.querySelector('input[aria-label="API key"]'),'fixture-own');});
  // Left alone, the menu's first choice is used.
  await page.waitForFunction(()=>window.asked.provider==='custom'&&window.asked.api_style==='openai');
  await style.evaluate(s=>{s.value='anthropic';s.dispatchEvent(new Event('change'));});
  await page.waitForFunction(()=>window.asked.provider==='custom'&&window.asked.api_style==='anthropic');
  assert.equal(await page.evaluate(()=>window.asked.base_url),'https://llm.example.com/v1');
  await page.evaluate(()=>{const search=document.querySelector('.ac-model-search,input[placeholder*="odel"]');search.value='own-model';search.dispatchEvent(new Event('input'));});
  const typed=page.locator('.ac-model-item',{hasText:'own-model'}).first();
  await typed.waitFor();await typed.evaluate(n=>n.click());
  await page.waitForFunction(()=>!document.querySelector('.ac-provider-test button').disabled);
  await press();
  await page.waitForFunction(()=>/This provider works/.test(document.querySelector('.ac-provider-test').textContent));
  const custom={base_url:'https://llm.example.com/v1',api_style:'anthropic'};
  assert.deepEqual(await page.evaluate(()=>window.sent.at(-1)),{provider:'custom',api_key:'fixture-own',model:'own-model',custom});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,label+': no sideways page scroll with Custom');
  if(process.env.SHOTS)await page.screenshot({path:`${process.env.SHOTS}/custom-${label}.png`,fullPage:true});
  await page.evaluate(()=>document.querySelector('.ac-model-inline-plus').click());
  await page.waitForFunction(()=>window.saved?.length);
  const {provider,base_url,api_style,model,untested}=await page.evaluate(()=>window.saved[0]);
  assert.deepEqual({provider,base_url,api_style,model,untested},{provider:'custom',...custom,model:'own-model',untested:false});
  // Any other provider has its format in its file.
  await page.evaluate(()=>window.choose('fresh'));
  await style.waitFor({state:'hidden'});
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
