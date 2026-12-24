// Browser fixture: App Administrator appointments ask in the shared confirm dialog. Cancel puts the
// tier select back; approving sends one change. Account levels ask before they move.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css','admin/pages/users/users.css'];
const tier=(id,name)=>({id,name,revision:1,max_sessions:5,max_active_runs:1,model_policy:null});
const TIERS={revision:3,order:['administrator','plus','pro','free','anonymous'],tiers:[tier('administrator','Administrator'),tier('plus','Plus'),tier('pro','Pro'),tier('free','Free'),tier('anonymous','Anonymous')]};
const ANSWERS={'/api/v3/auth/me':{user_id:'admin',is_admin:true,csrf_token:'fixture'},'/api/v3/admin/access/tiers':TIERS,'/api/v3/admin/access/registration':{access_mode:'admin_approval',revision:1},'/api/v3/abilities':{abilities:[]},
 '/api/v3/admin/access/accounts':{accounts:[{user_id:'ann',username:'ann',role:'user',tier_id:'free',status:'active',access_revision:2}]}};
let sent=[];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body><main id="host"></main></body>');return;}
  if(u.startsWith('/api/')){
   if(req.method==='PUT'){let body='';for await(const part of req)body+=part;sent.push([u.slice(7),JSON.parse(body)]);}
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
  const select=page.getByLabel('Tier for ann'),dialog=page.getByRole('dialog'),gone=()=>page.locator('.confirm-dialog').waitFor({state:'detached'});
  const until=async(count)=>{for(let i=0;i<100&&sent.length<count;i++)await page.waitForTimeout(20);assert.equal(sent.length,count);};
  for(const refuse of [()=>dialog.getByRole('button',{name:'Cancel'}).click(),()=>page.keyboard.press('Escape')]){
   await select.selectOption('administrator');await dialog.waitFor();await refuse();await gone();
   assert.equal(await select.inputValue(),'free','the tier goes back');
  }
  assert.equal(sent.length,0);
  await select.selectOption('administrator');await dialog.getByRole('button',{name:'Appoint'}).click();await until(1);
  assert.equal(sent[0][1].tier_id,'administrator');
  await page.evaluate(async()=>{const {mountPolicies}=await import('/web/admin/pages/user-policies/user-policies-page.js');await mountPolicies(document.querySelector('#host'));});
  await page.locator('details.ac-row > summary',{hasText:'Plus'}).click();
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
