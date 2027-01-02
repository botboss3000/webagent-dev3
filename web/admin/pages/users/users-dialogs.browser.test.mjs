// Browser fixture: App Administrator appointments ask in the shared confirm dialog. Cancel puts the
// tier select back; approving sends one change. Ending an appointment, removing passkeys, moving account
// levels and uninstalling a module ask the same way.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const LOST='user-'+'0123456789abcdef'.repeat(4);
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css','admin/pages/users/users.css'];
const tier=(id,name)=>({id,name,revision:1,max_sessions:5,max_active_runs:1,model_policy:null});
const TIERS={revision:3,order:['administrator','plus','pro','free','anonymous'],tiers:[tier('administrator','Administrator'),tier('plus','Plus'),tier('pro','Pro'),tier('free','Free'),tier('anonymous','Anonymous')]};
const ANSWERS={'/api/v3/auth/me':{user_id:'admin',is_admin:true,csrf_token:'fixture'},'/api/v3/admin/access/tiers':TIERS,'/api/v3/admin/access/registration':{access_mode:'admin_approval',revision:1},'/api/v3/abilities':{abilities:[]},
 '/api/v3/admin/access/accounts':{accounts:[{user_id:'ann',username:'ann',role:'user',tier_id:'free',status:'active',access_revision:2,profile:{unreadable:true},session_count:null,message_count:null},{user_id:'bob',username:'bob',role:'administrator',tier_id:'administrator',status:'active',access_revision:4}],unreadable:[LOST]},
 '/api/v3/admin/modules':{modules:[{id:'automation',label:'Automation',installed:true,available:true}]}};
let sent=[],asked=[];
const PEOPLE=[{user_id:'user-'+'ab'.repeat(32),username:'carla',display_name:'Carla Client',role:'user',status:'active',access_revision:5},{user_id:'user-'+'cd'.repeat(32),username:'user-'+'cd'.repeat(32),role:'guest',status:'suspended',access_revision:3},{user_id:'user-'+'ef'.repeat(32),username:'wanda',role:'user',status:'pending',access_revision:1}];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body><main id="host"></main></body>');return;}
  if(u.startsWith('/api/')){
   if(u==='/api/v3/admin/access/client-accounts'){const q=new URL(req.url,'http://localhost').searchParams;asked.push(q.toString());res.setHeader('content-type','application/json');res.end(JSON.stringify(!q.toString()?{groups:1}:{people:PEOPLE,more:false}));return;}
   if(req.method!=='GET'){let body='';for await(const part of req)body+=part;sent.push([u.slice(7),body?JSON.parse(body):null,req.method]);}
   res.setHeader('content-type','application/json');res.end(JSON.stringify(ANSWERS[u]||{}));return;
  }
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [390,1200]){
  sent=[];
  const page=await browser.newPage({viewport:{width,height:844}});page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  page.on('dialog',d=>{errors.push('browser popup: '+d.message());void d.dismiss();});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{const {mountUsers}=await import('/web/admin/pages/users/users-page.js');await mountUsers(document.querySelector('#host'));});
  // An account whose record cannot be read: by its ID, with nothing to press, and the others stay.
  const closed=page.locator('section.members-section',{hasText:'Cannot be read'});
  assert.equal(await closed.locator('.members-unreadable').textContent(),LOST);
  assert.equal(await closed.getByRole('button').count(),0);
  // A damaged profile or database of one person: their row stays, with what is missing.
  assert.deepEqual(await page.locator('.members-damaged').allTextContents(),['Damaged: profile, chats']);
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'nothing wider than the screen');
  if(process.env.SHOTS){await closed.scrollIntoViewIfNeeded();await page.screenshot({path:`${process.env.SHOTS}/users-unreadable-${width}.png`});}
  const select=page.getByLabel('Tier for ann'),dialog=page.getByRole('dialog'),gone=()=>page.locator('.confirm-dialog').waitFor({state:'detached'});
  const until=async(count)=>{for(let i=0;i<100&&sent.length<count;i++)await page.waitForTimeout(20);assert.equal(sent.length,count);};
  for(const refuse of [()=>dialog.getByRole('button',{name:'Cancel'}).click(),()=>page.keyboard.press('Escape')]){
   await select.selectOption('administrator');await dialog.waitFor();await refuse();await gone();
   assert.equal(await select.inputValue(),'free','the tier goes back');
  }
  assert.equal(sent.length,0);
  await select.selectOption('administrator');await dialog.getByRole('button',{name:'Appoint'}).click();await until(1);
  assert.equal(sent[0][1].tier_id,'administrator');
  // Each question: Cancel and Escape send nothing, its red button sends one request.
  const asks=async(open,title,approve)=>{const before=sent.length;
   for(const refuse of [()=>dialog.getByRole('button',{name:'Cancel'}).click(),()=>page.keyboard.press('Escape')]){
    await open();await dialog.waitFor();assert.equal(await dialog.getAttribute('aria-label'),title);await refuse();await gone();}
   assert.equal(sent.length,before);
   await open();await dialog.getByRole('button',{name:approve}).and(page.locator('.btn-danger')).click();await gone();await until(before+1);return sent.at(-1);};
  const bob=page.getByRole('row').filter({hasText:'bob'});
  assert.equal((await asks(()=>bob.getByRole('button',{name:'Remove admin'}).click(),'End the App Administrator appointment of bob?','Remove admin'))[1].tier_id,'free');
  assert.deepEqual(await asks(()=>bob.getByRole('button',{name:'Remove passkeys & authenticator'}).click(),'Remove every passkey and the authenticator app of bob?','Remove'),['/admin/access/accounts/bob/second-factors',null,'DELETE']);
  // Somebody in a client's accounts: found by the agent, suspended after the question, restored again.
  const part=page.locator('details.client-people'),carla=part.locator('.client-person',{hasText:'Carla Client'});
  asked=[];await part.locator('summary').click();
  await part.getByRole('button',{name:'Find'}).click();
  assert.match(await part.getByRole('status').textContent(),/Type an agent/);
  await part.getByLabel('Agent',{exact:true}).fill('shop');await part.getByLabel('Username starts with').fill('car');
  await part.getByRole('button',{name:'Find'}).click();await carla.waitFor();
  assert.deepEqual(asked,['','agent=shop&search=car']);
  assert.equal(await part.locator('.client-person').nth(2).getByRole('button').count(),0,'somebody waiting for approval has no button');
  ANSWERS['/api/v3/admin/access/client-accounts/'+PEOPLE[0].user_id]={person:{user_id:PEOPLE[0].user_id,status:'suspended',access_revision:6}};
  const sentNow=await asks(()=>carla.getByRole('button',{name:'Suspend Carla Client'}).click(),'Suspend Carla Client?','Suspend');
  assert.deepEqual(sentNow,['/admin/access/client-accounts/'+PEOPLE[0].user_id,{expected_revision:5,suspended:true},'PUT']);
  await carla.getByRole('button',{name:'Restore Carla Client'}).waitFor();
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'the people of a client fit the screen');
  if(process.env.SHOTS){await part.scrollIntoViewIfNeeded();await page.screenshot({path:`${process.env.SHOTS}/client-people-${width}.png`});}
  ANSWERS['/api/v3/admin/access/client-accounts/'+PEOPLE[0].user_id]={person:{user_id:PEOPLE[0].user_id,status:'active',access_revision:7}};
  await carla.getByRole('button',{name:'Restore Carla Client'}).click();await dialog.getByRole('button',{name:'Restore'}).click();await gone();
  await carla.getByRole('button',{name:'Suspend Carla Client'}).waitFor();
  assert.deepEqual(sent.at(-1)[1],{expected_revision:6,suspended:false});
  await part.getByLabel('Or their ID on the client’s website').fill('Customer 57');
  assert.equal(await part.getByLabel('Username starts with').inputValue(),'');
  await part.getByRole('button',{name:'Find'}).click();await carla.waitFor();
  assert.equal(asked.at(-1),'agent=shop&website_id=Customer+57');
  await part.getByLabel('Or a person’s ID here').fill('user-1');
  for(const label of ['Agent','Or their ID on the client’s website'])assert.equal(await part.getByLabel(label,{exact:true}).inputValue(),'');
  await page.evaluate(async()=>{const {mountModules}=await import('/web/admin/pages/modules/modules-page.js');await mountModules(document.querySelector('#host'));});
  assert.equal((await asks(()=>page.getByRole('button',{name:'Uninstall'}).click(),'Uninstall Automation?','Uninstall'))[1].action,'uninstall');
  sent.length=1;
  await page.evaluate(async()=>{const {mountPolicies}=await import('/web/admin/pages/user-policies/user-policies-page.js');await mountPolicies(document.querySelector('#host'));});
  await page.locator('details.list-item > summary',{hasText:'Plus'}).click();
  const move=page.getByRole('button',{name:'Move down'}).first();
  await move.click();await dialog.getByRole('button',{name:'Cancel'}).click();await gone();assert.equal(sent.length,1);
  await move.click();
  assert.match(await dialog.locator('p').first().textContent(),/Administrator → Pro → Plus → Free/);
  await dialog.getByRole('button',{name:'Change order'}).click();await until(2);
  assert.deepEqual(sent[1][1].order,['administrator','pro','plus','free','anonymous']);
  assert.deepEqual(errors,[]);await page.close();
 }
 console.log('Users and account levels: questions, Cancel and approve at phone and desktop width.');
}finally{await browser?.close();server.close();}
