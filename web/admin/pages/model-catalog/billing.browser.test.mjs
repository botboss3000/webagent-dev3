// Browser fixture: billing on the Model Catalog page. Without billing the page says so and asks for no
// price; with it, prices save on their own with a question for a large change, "Administrators only"
// goes with the catalog's Save, and held payments and the start of charging are decided on the card.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const {centsOf,markupOf,priceOf,priceText,withMarkup}=await import(new URL('../../billing-money.js',import.meta.url));

// Amounts are exact: no rounding of what was typed, and owners pay the ceiling, as billing charges.
assert.deepEqual(['0','3','0.000001','10,000','10000.000001','1.0000001','-1','.5','1e3',''].map(priceOf),[0,3e6,1,1e10,null,null,null,null,null,null]);
assert.deepEqual([centsOf('4.1'),centsOf('-5'),centsOf('-5',{minus:true}),centsOf('1.005')],[410,null,-500,null]);
assert.deepEqual([markupOf('30'),markupOf('12.5'),markupOf('1000.01')],[3000,1250,null]);
assert.deepEqual([withMarkup(3e6,3000),withMarkup(1,3000),withMarkup(1,0)],[3.9e6,2,1]);
assert.deepEqual([3e6,28e3,1,1.25e6,1e10].map(priceText),['3.00','0.028','0.000001','1.25','10000.00']);

const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/config-controls/config-controls.css','components/list/list.css','components/config-rows/config-rows.css','components/card/card.css','components/confirm-dialog/confirm-dialog.css','components/models/model-table.css'];
const entry=(id,name,transport,more={})=>({id,display_name:name,upstream_model:id+'-1',transport,capabilities:['text'],...more});
const PRICE=(id,input,output,more={})=>({entry_id:id,model:id+'-1',input,cached_input:input/10,cache_write:null,output,long_context:null,markup_bp:null,...more});
const HELD={held_id:'h1',amount_minor:1000,currency:'usd',received_at:1798000000,kind:'plus',user:'ann',other_user:'lost-id',needs_credit_cents:false,payment_ref:'pay_1',method:'card',reason:'second_plan'};
let state,sent;
const reset=(configured)=>{
 const entries={flash:entry('flash','Flash','deepseek'),pro:entry('pro','Pro','deepseek'),opus:entry('opus','Opus','claude_bridge',{bridge_client:'pc'}),home:entry('home','Home','local')};
 sent=[];
 state={roster:{revision:4,draft:structuredClone(entries),published_revision:4,history:[{revision:4,entries}]},
  prices:{revision:7,markup_bp:3000,saved_at:1,entries:[PRICE('flash',3e6,15e6)]},
  overview:configured?{configured:true,connected:true,situation:'on',state:'waiting',charging_since:null,bridges_closed:false,paused:false,unread_calls:3,waiting_changes:0,
   service:{state:'waiting',check_reason:null,test_mode:true,held_payments:[HELD],held_payments_total:1,unpriced_models:[{entry_id:'pro',model:'pro-1'}],unpriced_models_total:1},service_error:null}
   :{configured:false,connected:false,situation:'never_connected',state:null,charging_since:null,bridges_closed:false,paused:false,unread_calls:null,waiting_changes:0,service:null,service_error:null}};
};
const refuse=(status,body)=>({status,body});
function answer(method,route,body){
 if(method!=='GET')sent.push([method,route,body]);
 if(route==='/auth/me')return {user_id:'admin',is_admin:true,csrf_token:'fixture'};
 if(route==='/models/providers')return {providers:['deepseek','claude_bridge','local'].map(provider=>({provider,name:provider,base_url:'',validated:true,models:[]}))};
 if(route==='/admin/models/catalog'){if(method==='PUT'){state.roster.revision++;state.roster.draft=body.entries;}return {roster:state.roster,models:{},pending_keys:[]};}
 if(route==='/admin/models/catalog/publish'){state.roster.published_revision=++state.roster.revision;state.roster.history.push({revision:state.roster.revision,entries:state.roster.draft});return {};}
 if(route==='/admin/access/accounts')return {accounts:[{user_id:'ann',username:'ann',role:'user'},{user_id:'bob',username:'bob',role:'user'},{user_id:'g1',username:'guest',role:'guest'}],unreadable:['lost-id']};
 if(route==='/admin/billing')return state.overview;
 if(route==='/admin/billing/prices'){
  if(method==='GET')return state.prices;
  if(body.revision!==state.prices.revision)return refuse(409,{error:'revision_conflict',message:'Prices changed since you opened this page. Reload and try again.'});
  const large=body.entries.filter(next=>{const old=state.prices.entries.find(p=>p.entry_id===next.entry_id);return old&&next.input>3*old.input;});
  if(large.length&&!body.confirm_large_change)return refuse(409,{error:'confirm_large_change',message:'Confirm to save it.',models:large.map(({entry_id,model})=>({entry_id,model}))});
  for(const next of body.entries)state.prices.entries=[...state.prices.entries.filter(p=>p.entry_id!==next.entry_id),next];
  if(body.markup_bp!=null)state.prices.markup_bp=body.markup_bp;
  return {result:'saved',revision:++state.prices.revision};
 }
 if(route==='/admin/billing/start'){
  if(state.prices.entries.length<2)return refuse(409,{error:'unpriced_models',message:'Some published models have no price yet.',models:[{entry_id:'pro',model:'pro-1'}]});
  Object.assign(state.overview,{state:'charging',charging_since:1798000000,bridges_closed:true});return {result:'started'};
 }
 if(route==='/admin/billing/held-payments/h1'){
  if(body.decision==='assign'&&!body.credit_cents)return refuse(400,{error:'bad_request',field:'credit_cents',message:'Billing does not accept one of the values.'});
  Object.assign(state.overview.service,{held_payments:[],held_payments_total:0});return {result:'settled'};
 }
 if(route.startsWith('/models/bridge/clients'))return {clients:[]};
 return {};
}
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body style="background:var(--bg-0);color:var(--fg-1);font-family:sans-serif;margin:0"><main id="host" style="padding:12px;max-width:1100px"></main></body>');return;}
  if(u.startsWith('/api/v3/')){
   let body='';for await(const part of req)body+=part;
   const result=answer(req.method,u.slice(7),body?JSON.parse(body):null);
   res.statusCode=result.status||200;res.setHeader('content-type','application/json');res.end(JSON.stringify(result.status?result.body:result));return;
  }
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.html')?'text/html':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const [width,light] of [[390,true],[390,false],[1200,false],[1200,true]]){
  const context=await browser.newContext({viewport:{width,height:844},reducedMotion:'reduce'});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const shot=async name=>{if(process.env.SHOTS)await page.screenshot({path:`${process.env.SHOTS}/catalog-${name}-${width}-${light?'light':'dark'}.png`,fullPage:true});};
  const fits=async()=>assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'nothing wider than the screen');
  const mount=async(configured)=>{
   reset(configured);
   await page.goto('http://127.0.0.1:'+server.address().port+'/');
   if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
   await page.evaluate(async()=>{const {mountAppModels}=await import('/web/admin/pages/model-catalog/models-page.js');await mountAppModels(document.querySelector('#host'));});
  };
  const card=page.getByRole('region',{name:'Billing'}),dialog=page.getByRole('dialog');
  const row=name=>page.locator('#ac-model-host [data-entry-id="'+name+'"]');
  const open=async name=>{await row(name).locator('.ac-saved-name-click').click();const price=row(name).locator('.catalog-price');if(name!=='home')await price.waitFor();return price;};
  const only=price=>price.getByLabel('Administrators only');

  // Without billing: said once, no price to type, and "Administrators only" goes with the draft.
  await mount(false);
  await card.getByText('Billing isn\'t set up. Nobody pays').waitFor();
  assert.equal(await card.getByRole('button').count(),0);
  let price=await open('flash');
  await price.getByText('None needed').waitFor();
  assert.equal(await price.getByRole('textbox').count(),0);
  await only(price).evaluate(box=>box.click());
  for(let i=0;i<100&&!sent.length;i++)await page.waitForTimeout(20);
  assert.equal(sent[0][2].entries.flash.administrators_only,true);
  assert.equal('administrators_only' in sent[0][2].entries.pro,false);
  price=await open('opus');
  assert.equal(await only(price).isChecked(),false);assert.equal(await only(price).isDisabled(),true);
  await open('home');assert.equal(await row('home').locator('.catalog-price').count(),0);
  await fits();await shot('not-set-up');

  // With billing: its state, and a price that says what owners pay while it is typed.
  await mount(true);
  await card.getByText('Not charging yet').waitFor();
  await card.getByText('3 calls').waitFor();
  await card.getByText('Nobody was charged for these calls: Pro.').waitFor();
  price=await open('flash');
  const pays=price.locator('.catalog-price-pays'),field=name=>price.getByLabel(name,{exact:true});
  assert.equal(await pays.textContent(),'Owners pay $3.90 in / $19.50 out per million tokens.');
  await field('Input').fill('3.5');
  assert.equal(await pays.textContent(),'Owners pay $4.55 in / $19.50 out per million tokens.');
  await field('Own markup').fill('0');
  assert.equal(await pays.textContent(),'Owners pay $3.50 in / $15.00 out per million tokens.');
  await field('Input').fill('three');
  assert.match(await pays.textContent(),/^Input: enter dollars/);
  assert.equal(sent.length,0,'typing sends nothing');
  // A large change asks; Cancel keeps the old price, and Change sends it again confirmed.
  await field('Input').fill('30');
  assert.equal(await field('Longer than').isVisible(),false);
  await price.getByLabel('Other prices for long context').evaluate(box=>box.click());
  await field('Longer than').fill('200,000');await field('Input, long context').fill('60');await field('Cached input, long context').fill('6');await field('Output, long context').fill('90');
  await fits();await shot('price');
  const save=price.getByRole('button',{name:'Save price'});
  await save.click();await dialog.waitFor();
  assert.match(await dialog.textContent(),/Flash/);
  await dialog.getByRole('button',{name:'Cancel'}).click();await price.getByText('Not saved.').waitFor();
  assert.equal(state.prices.revision,7);
  await save.click();await dialog.getByRole('button',{name:'Change'}).click();await price.getByText('Saved',{exact:true}).waitFor();
  assert.deepEqual(sent.at(-1),['PUT','/admin/billing/prices',{revision:7,confirm_large_change:true,entries:[{entry_id:'flash',model:'flash-1',input:3e7,cached_input:3e5,cache_write:null,output:15e6,markup_bp:0,
   long_context:{above_input_tokens:200000,input:6e7,cached_input:6e6,cache_write:null,output:9e7}}]}]);
  assert.ok(!sent.some(([,route])=>route.includes('catalog')),'a price never touches the catalog');
  // Somebody else saved: the sentence says to reload, and Reload shows their price.
  state.prices.revision++;state.prices.entries[0].output=21e6;
  await field('Input').fill('31');await save.click();
  await price.getByText('Prices changed since you opened this page. Reload and try again.').waitFor();
  await price.getByRole('button',{name:'Reload'}).click();
  await page.waitForFunction(()=>document.querySelector('[data-entry-id="flash"] .catalog-price [aria-label="Output"]')?.value==='21.00');

  // The general markup reaches the open model without a markup of its own.
  price=await open('pro');
  assert.equal(await price.locator('.catalog-price-pays').textContent(),'No price yet.');
  await card.getByLabel('General markup').fill('50');await card.getByRole('button',{name:'Save markup'}).click();await card.getByText('Saved',{exact:true}).waitFor();
  assert.equal(state.prices.markup_bp,5000);
  assert.equal(await field('Own markup').getAttribute('placeholder'),'50');
  await field('Input').fill('1');await field('Cached input').fill('0.1');await field('Output').fill('2');
  assert.equal(await price.locator('.catalog-price-pays').textContent(),'Owners pay $1.50 in / $3.00 out per million tokens.');

  // Charging starts only with every price; the models without one are named.
  const start=card.getByRole('button',{name:'Start charging'});
  await start.click();await shot('start');await dialog.getByRole('button',{name:'Start charging'}).click();
  await card.getByText('Some published models have no price yet. Pro.').waitFor();
  await price.getByRole('button',{name:'Save price'}).click();await price.getByText('Saved',{exact:true}).waitFor();
  await start.click();await dialog.getByRole('button',{name:'Start charging'}).click();
  await card.getByText(/^Charging since/).waitFor();
  assert.deepEqual(sent.at(-1),['POST','/admin/billing/start',{prices_revision:state.prices.revision}]);
  assert.equal(await start.count(),0);
  price=await open('opus');
  assert.equal(await only(price).isChecked(),true);assert.equal(await only(price).isDisabled(),true);

  // A held payment: a reason first, then an amount when billing finds it needs one now.
  await card.getByRole('button',{name:/\$10\.00 · Plus/}).click();
  await page.getByText('This payment belongs to an account that cannot be read: lost-id.').waitFor();
  const give=card.getByRole('button',{name:'Give it to the account'});
  await give.waitFor();
  assert.equal(await card.getByLabel('Account').inputValue(),'ann');
  assert.equal(await card.getByLabel('Credit to give').isVisible(),false);
  await give.click();await card.getByText('Enter a reason.').waitFor();
  await card.getByLabel('Reason').fill('Bought twice');
  await give.click();await card.getByText('This payment needs an amount of credit now.').waitFor();
  await fits();await shot('held');
  await card.getByLabel('Credit to give').fill('10');await give.click();
  await card.getByText('Payments That Wait For A Decision').waitFor({state:'detached'});
  assert.deepEqual(sent.at(-1)[2],{reason:'Bought twice',decision:'assign',user:'ann',credit_cents:1000});

  // Billing away: the page still opens, and prices say why they are missing.
  state.overview.connected=false;state.overview.service=null;
  await card.getByRole('button',{name:'Refresh'}).click();await card.getByText('Not reachable').waitFor();
  await fits();await shot('charging');
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Model Catalog billing: not set up, prices, start, held payments and "Administrators only" at both widths and themes.');
}finally{await browser?.close();server.close();}
