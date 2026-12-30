// Browser fixture: billing on the Users page. The monthly amount of a gifted Plus starts at $0 and saves
// on its own; an account's panel holds the administrator's switch, billing's own value, corrections that
// are never made twice, and a blocked purchase. Without billing the page says so.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/config-controls/config-controls.css','components/list/list.css','components/config-rows/config-rows.css','components/confirm-dialog/confirm-dialog.css','admin/pages/users/users.css'];
const TIERS={revision:3,order:['administrator','plus','free','anonymous'],tiers:[['administrator','Administrator'],['plus','Plus'],['free','Free'],['anonymous','Anonymous']].map(([id,name])=>({id,name,revision:1}))};
const user=(id,tier,more={})=>({user_id:id,username:id,role:'user',tier_id:tier,status:'active',access_revision:1,catalog_models:null,granted_tier:null,paid_until:null,...more});
let state,sent,replies=[];
const reset=(configured)=>{sent=[];state={configured,connected:configured,unknown:true,gifts:{gift:0,both:2000},
 accounts:[user('boss','administrator',{role:'administrator'}),user('gift','plus'),user('both','plus',{granted_tier:'plus',paid_until:1999999999}),user('payer','plus',{granted_tier:'free',paid_until:1999999999}),user('free','free')],
 marks:configured?{catalog_access:{free:{allowed:false,reason:'used_up'},gift:{allowed:true,reason:null}},purchases_blocked:['free']}:{catalog_access:{},purchases_blocked:[]}};};
const refuse=(status,body)=>({status,body});
function answer(method,url,body){
 const route=url.pathname.slice(7);
 if(method!=='GET')sent.push([method,route,body]);
 if(route==='/auth/me')return {user_id:'boss',is_admin:true,csrf_token:'fixture'};
 if(route==='/admin/access/tiers')return TIERS;
 if(route==='/admin/access/accounts')return {accounts:state.accounts,billing:state.marks};
 if(route==='/admin/billing')return {configured:state.configured,connected:state.connected};
 const away=refuse(503,{error:'unavailable',message:'Billing is unavailable. Try again later.'});
 if(route==='/admin/billing/gift-allowances'){
  if(!state.connected)return away;
  const users=url.searchParams.get('users').split(',');state.asked=users;
  return {allowances:users.map(id=>({user:id,monthly_cents:state.gifts[id],used_cents:id==='both'?525:0,month_ends:1,gift_active:true}))};
 }
 if(route==='/admin/billing/gift-allowances/gift'){state.gifts.gift=body.monthly_cents;return {result:'saved',monthly_cents:body.monthly_cents,gift_active:true};}
 if(route.endsWith('/catalog-models')){state.accounts.find(a=>route.includes('/'+a.user_id+'/')).catalog_models=body.allowed;return {};}
 if(route==='/admin/billing/adjustments'){
  if(replies.length)return replies.shift();
  if(state.unknown){state.unknown=false;return refuse(504,{error:'result_unknown',message:'Billing did not answer, so the result is unknown. You can try again.'});}
  if(body.amount_cents<-500)return refuse(409,{error:'not_enough',message:'There is less than you want to take away.',available_cents:500});
  return {result:'duplicate',credit_cents:500,allowance_left_cents:0,owed_cents:0};
 }
 if(route==='/admin/billing/purchase-block/free/clear'){state.marks.purchases_blocked=[];return {result:'cleared'};}
 return {};
}
const server=http.createServer(async(req,res)=>{
 try{
  const url=new URL(req.url,'http://localhost'),u=url.pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body style="background:var(--bg-0);color:var(--fg-1);font-family:sans-serif;margin:0"><main id="host" style="padding:12px;max-width:1400px"></main></body>');return;}
  if(u.startsWith('/api/v3/')){
   let body='';for await(const part of req)body+=part;
   const result=answer(req.method,url,body?JSON.parse(body):null),refused=Number.isInteger(result.status);
   if(result.half){res.writeHead(200,{'content-type':'application/json','content-length':'500'});res.write('{"result":',()=>req.socket.destroy());return;}
   if(result.page){res.statusCode=502;res.setHeader('content-type','text/html');res.end('<h1>Bad gateway</h1>');return;}
   res.statusCode=refused?result.status:200;res.setHeader('content-type','application/json');res.end(JSON.stringify(refused?result.body:result));return;
  }
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const [width,light] of [[390,true],[390,false],[1400,false],[1400,true]]){
  const context=await browser.newContext({viewport:{width,height:844},reducedMotion:'reduce'});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const shot=async name=>{if(process.env.SHOTS)await page.screenshot({path:`${process.env.SHOTS}/users-${name}-${width}-${light?'light':'dark'}.png`,fullPage:true});};
  const fits=async()=>assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'nothing wider than the screen');
  const mount=async(configured,connected=configured)=>{
   reset(configured);state.connected=connected;
   await page.goto('http://127.0.0.1:'+server.address().port+'/');
   if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
   await page.evaluate(async()=>{const {mountUsers}=await import('/web/admin/pages/users/users-page.js');await mountUsers(document.querySelector('#host'));});
  };
  // The request arrives and the connection breaks before its answer.
  await page.route('**/admin/billing/adjustments',async route=>{if(!replies[0]?.lost)return route.continue();await route.fetch();await route.abort('connectionreset');});
  const row=name=>page.getByRole('row').filter({has:page.locator('.members-user-name',{hasText:new RegExp('^'+name+'$')})});
  const panel=page.locator('[data-account-manager]');
  const open=async name=>{await row(name).getByRole('button',{name:'Catalog & billing'}).click();await panel.waitFor();};

  // Without billing: no amount to type, and the panel keeps only the administrator's own switch.
  await mount(false);
  assert.equal(await page.getByLabel(/^Monthly amount/).count(),0);
  assert.equal(await row('boss').getByRole('button',{name:'Catalog & billing'}).count(),0);
  await open('gift');
  await panel.getByText('Billing isn\'t set up').waitFor();
  assert.equal(await panel.getByLabel('Amount').count(),0);
  await panel.getByRole('combobox',{name:'Catalog models'}).selectOption('no');
  for(let i=0;i<100&&!sent.length;i++)await page.waitForTimeout(20);
  assert.deepEqual(sent,[['PUT','/admin/access/accounts/gift/catalog-models',{allowed:false}]]);
  await fits();await shot('not-set-up');

  // The monthly amount: only where an administrator gave the level, $0 until somebody enters one.
  await mount(true);
  assert.deepEqual(state.asked,['gift','both']);
  const monthly=page.getByLabel('Monthly amount in dollars for gift');
  assert.equal(await monthly.inputValue(),'0.00');
  await row('both').getByText('$5.25 used this month').waitFor();
  const save=row('gift').getByRole('button',{name:'Save',exact:true});
  assert.equal(await save.isDisabled(),true);
  await monthly.fill('10001');await save.click();await row('gift').getByText('Enter dollars from 0 to 10,000').waitFor();
  assert.equal(sent.length,0);
  await monthly.fill('12.5');await save.click();await row('gift').getByText('Saved').waitFor();
  assert.deepEqual(sent.at(-1),['PUT','/admin/billing/gift-allowances/gift',{monthly_cents:1250}]);
  assert.equal(await monthly.inputValue(),'12.50');

  // Billing's value beside the administrator's own switch.
  await open('free');
  await panel.getByText('Because the allowance and credit are used up.').waitFor();
  // A correction whose result is unknown: only the very same one can be sent again.
  const amount=panel.getByLabel('Amount'),why=panel.getByRole('textbox',{name:'Reason',exact:true}),send=panel.getByRole('button',{name:'Correct',exact:true});
  await amount.fill('5');await send.click();await panel.getByText('Enter a reason.').waitFor();
  assert.equal(sent.length,1);
  await why.fill('Lost a call');await send.click();
  await panel.getByText('Billing did not answer, so the result is unknown. You can try again.').waitFor();
  assert.equal(await amount.isDisabled(),true);
  await fits();await shot('unknown');
  await panel.getByRole('button',{name:'Try again'}).click();
  await panel.getByText('Corrected. Now: $5.00 credit, $0.00 allowance left, $0.00 owed.').waitFor();
  const [first,again]=sent.slice(-2).map(([,,body])=>body);
  assert.deepEqual(first,again);assert.match(first.reference,/^[0-9a-f-]{36}$/);
  assert.deepEqual({...first,reference:''},{user:'free',what:'credit',amount_cents:500,reason:'Lost a call',reference:''});
  await amount.fill('-9');await why.fill('Too much');await send.click();
  await panel.getByText('There is less than you want to take away. There is $5.00.').waitFor();
  assert.notEqual(sent.at(-1)[2].reference,first.reference);
  assert.equal(await amount.isDisabled(),false);
  // However an answer gets lost, and whatever follows it, the same correction stays in the form until billing judged it.
  const gone=refuse(503,{error:'unavailable',message:'Billing is unavailable right now. Try again.'}),unknown=refuse(504,{error:'result_unknown',message:'Billing did not answer.'});
  const retry=panel.getByRole('button',{name:'Try again'}),noAnswer='No answer came, so the result is unknown.';
  for(const [lost,says] of [[unknown,'Billing did not answer.'],[{lost:true},noAnswer],[{half:true},noAnswer],[{page:true},noAnswer]]){
   const from=sent.length;replies=[lost,gone,refuse(409,{error:'not_administrator',message:'Not known yet.'})];
   await amount.fill('5');await why.fill('Once');await send.click();await panel.getByText(says).waitFor();
   for(const next of ['Billing is unavailable right now.','Not known yet.']){
    await retry.click();await panel.getByText(next).waitFor();
    assert.equal(await amount.isDisabled(),true);assert.equal(await send.count(),0);
   }
   await retry.click();await send.waitFor();
   assert.equal(await amount.inputValue(),'');
   const all=sent.slice(from).map(([,,body])=>body);
   assert.equal(all.length,4);for(const body of all)assert.deepEqual(body,all[0]);
  }
  // Billing found no such correction and refuses it: the form is free again.
  replies=[unknown];await amount.fill('-9');await why.fill('Too much');await send.click();await retry.click();
  await panel.getByText('There is $5.00.').waitFor();assert.equal(await amount.isDisabled(),false);
  // Nothing was sent and nothing is unknown: the form stays free.
  replies=[gone];await send.click();await panel.getByText('Billing is unavailable right now.').waitFor();
  assert.equal(await amount.isDisabled(),false);assert.equal(await retry.count(),0);
  // The blocked purchase, with a reason.
  const clear=panel.getByRole('button',{name:'Clear the block'});
  await clear.click();await panel.getByText('Enter a reason.').waitFor();
  await panel.getByLabel('Buying is blocked').fill('Paid in the end');await clear.click();await panel.waitFor({state:'detached'});
  assert.deepEqual(sent.at(-1),['POST','/admin/billing/purchase-block/free/clear',{reason:'Paid in the end'}]);
  await open('free');assert.equal(await panel.getByText('Buying is blocked').count(),0);

  // Billing away: the rest of the page works, and the amounts say why they are missing.
  await mount(true,false);
  assert.equal(await monthly.isDisabled(),true);
  await row('gift').getByText('Billing is unavailable. Try again later.').waitFor();
  await open('gift');await panel.getByText('Billing is not reachable.').waitFor();
  await fits();await shot('away');
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Users billing: monthly amounts, switch, corrections and blocked purchases at both widths and themes.');
}finally{await browser?.close();server.close();}
