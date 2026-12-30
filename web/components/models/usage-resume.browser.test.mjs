import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// USAGE-RESUME, CATALOG-BACKUPS and MODEL-HEALTH (model-table.js): an agent page shows the
// usage-limit resume switch only on the caller's own bridge models, and flipping it saves the
// row's value; the catalog page shows a Backups list (saved as `backups`) and the switch on its
// bridge models; inactive rows show their health badge, reason, Check now/Clear on agent and
// catalog-only pages, a disabled Checking... state, and no actions on catalog-credit rows.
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
  // MODEL-HEALTH: badge, reason, Check now/Clear, checking state and credit rows.
  const mountHealth=catalogOnly=>page.evaluate(async catalogOnly=>{
   const {mountModelTable}=await import('/web/components/models/model-table.js');
   const host=document.getElementById('host');window.table?.destroy?.();host.replaceChildren();
   window.healthCalls=[];
   const presets={deepseek:{name:'DeepSeek',base_url:'https://api.deepseek.com',validated:true,efforts:[],default_effort:'',models:[]}};
   const health=fields=>({active:true,reason:null,checking:false,can_clear:false,credit:false,backup_in_use:null,...fields});
   const agentRoster=[
    {entry_id:'two',provider:'deepseek',model:'model-two',display_name:'Two inactive',health:health({active:false,reason:'quota_exhausted',can_clear:true,backup_in_use:'Model one'})},
    {entry_id:'one',provider:'deepseek',model:'model-one',display_name:'One active',health:health({})},
    {entry_id:'checking',provider:'deepseek',model:'model-three',display_name:'Checking row',health:health({active:false,reason:'transient',checking:true,can_clear:true})},
    {entry_id:'credit',provider:'deepseek',model:'model-four',display_name:'Credit row',health:health({active:false,reason:'catalog_credit',credit:true})},
    {entry_id:'closed',provider:'deepseek',model:'model-five',display_name:'Closed row',health:health({active:false,reason:'administrators_only',credit:true})},
   ];
   const catalogRoster=[
    {entry_id:'opus',provider:'deepseek',model:'model-opus',display_name:'Opus inactive',catalog_origin:'platform',health:health({active:false,reason:'quota_exhausted',can_clear:true})},
    {entry_id:'creditcat',provider:'deepseek',model:'model-credit',display_name:'Credit catalog',catalog_origin:'platform',health:health({active:false,reason:'catalog_credit',credit:true})},
    {entry_id:'sonnet2',provider:'deepseek',model:'model-sonnet',display_name:'Sonnet active',catalog_origin:'platform',health:health({})},
   ];
   const adapter={loadPresets:async()=>presets,loadConfig:async()=>({roster:catalogOnly?catalogRoster:agentRoster,role_assignments:{}}),
    fetchModelInfo:async()=>({}),fetchModelUsage:async()=>({}),
    checkModelHealth:async id=>{window.healthCalls.push(['check',id]);return {requested:true,checking:true};},
    clearModelHealth:async id=>{window.healthCalls.push(['clear',id]);return {cleared:true,checking:true};}};
   window.table=mountModelTable(host,{adapter,agentLocalRoster:true,catalogOnly,fetchFn:async()=>new Response('{}')});
   await window.table.reload();
   await new Promise(r=>setTimeout(r,100));
  },catalogOnly);
  const rowInfo=name=>page.evaluate(name=>{
   const row=[...document.querySelectorAll('.ac-saved-injected:not(.ac-saved-head)')].find(r=>r.textContent.includes(name));
   if(!row)return null;
   const badge=row.querySelector('.ac-health-badge');
   const notice=row.querySelector('.ac-saved-notice');
   const more=row.querySelector('.ac-saved-roles-btn');
   return {badge:badge?.textContent||'',badgeShown:badge?badge.offsetParent!==null:false,
    notice:notice?{hidden:notice.hidden,label:notice.getAttribute('aria-label')||''}:null,more:!!more};
  },name);
  const openRow=async name=>{
   await page.evaluate(name=>{
    const row=[...document.querySelectorAll('.ac-saved-injected:not(.ac-saved-head)')].find(r=>r.textContent.includes(name));
    row.querySelector('.ac-saved-roles-btn').click();
   },name);
   await page.locator('.popover.is-open .ac-saved-roles-popover').waitFor();
  };
  const healthMenu=()=>page.evaluate(()=>[...document.querySelectorAll('.popover.is-open .ac-saved-roles-popover .popover-item')]
   .map(b=>({text:b.textContent,disabled:b.disabled,section:b.closest('.ac-pm-section')?.querySelector('.ac-pm-section-title')?.textContent||''})));
  await mountHealth(false);
  const healthTwo=await rowInfo('Two inactive');
  assert.equal(healthTwo.badge,'Inactive',label+': inactive row shows the badge');
  assert.equal(healthTwo.badgeShown,true,label+': the health badge is visible');
  assert.equal(healthTwo.notice.hidden,false,label+': health reason marker shows without rowNotice');
  assert.match(healthTwo.notice.label,/Quota used up/,label+': the reason is in the notice label');
  assert.equal(healthTwo.more,true,label+': an inactive row has a More button');
  await openRow('Two inactive');
  const twoActions=await healthMenu();
  assert.deepEqual(twoActions.filter(a=>a.section==='Health').map(a=>a.text),['Check now','Clear'],label+': Health has Check now and Clear');
  assert.equal(twoActions.find(a=>a.text==='Check now').disabled,false,label+': Check now starts enabled');
  await page.locator('.popover.is-open .ac-saved-roles-popover .popover-item',{hasText:'Check now'}).click();
  await page.waitForFunction(()=>window.healthCalls.length===1);
  assert.deepEqual(await page.evaluate(()=>window.healthCalls),[['check','two']],label+': Check now calls the server');
  await openRow('Two inactive');
  await page.locator('.popover.is-open .ac-saved-roles-popover .popover-item',{hasText:'Clear'}).click();
  await page.waitForFunction(()=>window.healthCalls.length===2);
  assert.deepEqual(await page.evaluate(()=>window.healthCalls),[['check','two'],['clear','two']],label+': Clear calls the server');
  const healthChecking=await rowInfo('Checking row');
  assert.equal(healthChecking.badge,'Checking\u2026',label+': a running probe shows Checking');
  await openRow('Checking row');
  const checkingActions=(await healthMenu()).filter(a=>a.section==='Health');
  assert.deepEqual(checkingActions.map(a=>[a.text,a.disabled]),[['Checking\u2026',true],['Checking\u2026',true]],label+': both buttons are disabled while checking');
  const healthCredit=await rowInfo('Credit row');
  assert.equal(healthCredit.badge,'Inactive',label+': a credit-refused row is inactive');
  assert.match(healthCredit.notice.label,/Catalog credit used up/,label+': the credit reason is shown');
  const healthClosed=await rowInfo('Closed row');
  assert.match(healthClosed.notice.label,/Not available for this account/,label+': a model for administrators only names its reason');
  await openRow('Credit row');
  const creditActions=await healthMenu();
  assert.equal(creditActions.some(a=>a.section==='Health'),false,label+': no Health section for a credit row');
  assert.equal(creditActions.some(a=>/Check now|Clear/.test(a.text)),false,label+': no Check now or Clear for a credit row');
  const healthActive=await rowInfo('One active');
  assert.equal(healthActive.badge,'',label+': an active row has no badge');
  assert.equal(healthActive.notice.hidden,true,label+': an active row hides the notice marker');
  // Catalog-only page: inactive rows get a More button with only the Health section.
  await mountHealth(true);
  const healthOpus=await rowInfo('Opus inactive');
  assert.equal(healthOpus.badge,'Inactive',label+': catalog row badge');
  assert.equal(healthOpus.more,true,label+': an inactive catalog row has a More button');
  await openRow('Opus inactive');
  const opusActions=await healthMenu();
  assert.deepEqual(opusActions.map(a=>[a.section,a.text]),[['Health','Check now'],['Health','Clear']],label+': catalog-only Health actions');
  await page.locator('.popover.is-open .ac-saved-roles-popover .popover-item',{hasText:'Check now'}).click();
  await page.waitForFunction(()=>window.healthCalls.length===1);
  assert.deepEqual(await page.evaluate(()=>window.healthCalls),[['check','opus']],label+': catalog Check now calls the server');
  const healthCreditCat=await rowInfo('Credit catalog');
  assert.equal(healthCreditCat.badge,'Inactive',label+': credit catalog row is inactive');
  assert.equal(healthCreditCat.more,false,label+': credit catalog row has no More button');
  const healthSonnet=await rowInfo('Sonnet active');
  assert.equal(healthSonnet.more,false,label+': an active catalog row has no More button');
  assert.equal(healthSonnet.notice.hidden,true,label+': an active catalog row hides the notice');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,label+': no sideways page scroll with health rows');
  assert.deepEqual(errors,[],label+': no page errors');
  await context.close();
 }
 console.log('usage-resume: ok');
}finally{await browser?.close();server.close();}
