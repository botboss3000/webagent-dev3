import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/pages/agent/agents.css"><link rel="stylesheet" href="/web/shared-assets/shell/app.css"><link rel="stylesheet" href="/web/components/option-list/option-list.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":true,"duration_ms":17}');return;}
  const file=u.startsWith('/shared/')?path.resolve(root,u.slice(8)):path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {renderCreateAgent}=await import('/web/pages/new-agent/create-page.js');
   const {vibrationConfigReady}=await import('/web/components/vibrate/vibrate.js');await vibrationConfigReady;
   window.pulses=[];Object.defineProperty(navigator,'vibrate',{configurable:true,value:n=>{pulses.push(n);return true;}});
   window.calls=[];window.created=[];window.fail=true;
   const request=async(path,method,body)=>{calls.push({path,method,body});if(fail){fail=false;throw Error('Temporarily unavailable');}return {id:'agent-x',name:body.name,assignment_required:true};};
   renderCreateAgent(document.getElementById('host'),request,{onCreated:async value=>{created.push(value);}});
  });
  const submit=page.getByRole('button',{name:'Create agent',exact:true});
  const press=()=>touch?submit.tap():submit.click();
  await page.getByLabel(/^Name/).fill('   ');await press();
  assert.equal(await page.getByRole('status').innerText(),'Enter a name for the agent.');
  assert.equal(await page.evaluate(()=>calls.length),0);
  await page.getByLabel(/^Name/).fill('  Research assistant ');
  await press();
  await page.getByText('Agent not created: Temporarily unavailable').waitFor();
  await press();
  await page.getByText('Created Research assistant.').waitFor();
  const calls=await page.evaluate(()=>calls);
  assert.deepEqual(calls.map(call=>[call.path,call.method,call.body.name,call.body.description]),[['/models/agents','POST','Research assistant',null],['/models/agents','POST','Research assistant',null]]);
  assert.equal(calls[0].body.client_request_id,calls[1].body.client_request_id,'an unchanged retry reuses its request ID');
  assert.deepEqual(await page.evaluate(()=>created),[{id:'agent-x',name:'Research assistant',assignment_required:true}]);
  assert.equal(await page.getByLabel(/^Name/).inputValue(),'','the form resets after creation');
  await page.evaluate(()=>{fail=true;});
  await page.getByLabel(/^Name/).fill('Writer');await press();
  await page.getByText('Agent not created: Temporarily unavailable').waitFor();
  await page.getByLabel(/^Description/).fill('Drafts posts');await press();
  await page.getByText('Created Writer.').waitFor();
  const ids=(await page.evaluate(()=>calls)).map(call=>call.body.client_request_id);
  assert.equal(new Set(ids).size,3,'a new agent and a changed draft each get a new request ID');
  assert.equal((await page.evaluate(()=>calls)).at(-1).body.description,'Drafts posts');
  // Chat style: the two built-in choices write nothing; a template PATCHes its overlay onto the new agent.
  const style=page.getByLabel(/^Chat style/);
  await page.locator('option[value="basil-ember"]').waitFor({state:'attached'});
  assert.equal(await style.inputValue(),'none');
  assert.ok(!(await page.evaluate(()=>calls)).some(call=>call.method==='PATCH'),'no template writes no chat style');
  await page.getByLabel(/^Name/).fill('Kitchen');await style.selectOption('basil-ember');await press();
  await page.getByText('Created Kitchen.').waitFor();
  const patch=(await page.evaluate(()=>calls)).at(-1);
  assert.equal(patch.path,'/agents/agent-x/chat-config/web');assert.equal(patch.method,'PATCH');assert.equal(patch.body.expected_revision,0);
  assert.equal(patch.body.patch.appearance.common.appearance.theme.font.family,'dm-sans');
  assert.equal(await style.inputValue(),'none','the style resets after creation');
  assert.equal(await submit.evaluate(el=>getComputedStyle(el).webkitTapHighlightColor),'rgba(0, 0, 0, 0)');
  if(touch)assert.ok((await page.evaluate(()=>pulses)).length>0,'touch submit vibrates');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'no horizontal overflow');
  assert.ok(await style.evaluate(el=>el.getBoundingClientRect().right<=el.closest('.ac-list').getBoundingClientRect().right),'the template list stays inside its card');
  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('PASS create agent: required name, chat style template, trimmed body, idempotent retry, new ID per draft, reset after create, tap highlight, touch vibration, no overflow');
}finally{await browser?.close();server.close();}
