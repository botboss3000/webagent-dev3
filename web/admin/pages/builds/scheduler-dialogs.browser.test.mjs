// Browser fixture: abandoning a task on the Builds page and its three-step completion ask in the shared
// dialog. Cancel and Escape send nothing. The server is a stub; no task is touched.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css','admin/pages/builds/builds.css'];
const ANSWERS={'/api/v3/auth/me':{user_id:'admin',is_admin:true,csrf_token:'fixture'},'/api/v3/admin/builds':{},'/api/v3/admin/builds/scheduler':{revision:8,epoch:2}};
let sent=[];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body><main id="host"></main></body>');return;}
  if(u.startsWith('/api/')){
   if(req.method!=='GET'){let body='';for await(const part of req)body+=part;if(!body.includes('"resources"'))sent.push([u.slice(7),body?JSON.parse(body):null,req.method]);}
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
  await page.evaluate(async()=>{const {schedulerPanel}=await import('/web/admin/pages/builds/scheduler.js');const panel=schedulerPanel();document.querySelector('#host').append(panel.root);
   window.show=()=>panel.update({resources:{phases:{}},scheduler:{total:1,tasks:[{id:'k1',label:'fixture-task',state:'owned',owned_by_caller:true,generation:1,revision:7,epoch:1,scopes:['path:a'],requested:[]}]}});await show();
   for(const d of panel.root.querySelectorAll('details'))d.open=true;});
  const dialog=page.getByRole('dialog'),gone=()=>page.locator('.confirm-dialog').waitFor({state:'detached'});
  const until=async(count)=>{for(let i=0;i<100&&sent.length<count;i++)await page.waitForTimeout(20);assert.equal(sent.length,count);};
  const refused=async(open)=>{for(const refuse of [()=>dialog.getByRole('button',{name:'Cancel'}).click(),()=>page.keyboard.press('Escape')]){await open();await dialog.waitFor();await refuse();await gone();}assert.equal(sent.length,0);};
  const abandon=()=>page.getByRole('button',{name:'Abandon task'}).click();
  await refused(async()=>{await page.evaluate(()=>show());await abandon();});
  await page.evaluate(()=>show());await abandon();await dialog.getByLabel('Reason, sent to the owning chat').fill('  No longer needed ');
  await dialog.getByRole('button',{name:'Abandon'}).click();await until(1);
  assert.equal(sent[0][0],'/admin/builds/tasks/fixture-task/control');assert.equal(sent[0][1].action,'abandon');assert.equal(sent[0][1].reason,'No longer needed');
  const steps=async(last)=>{await page.waitForTimeout(100);await page.evaluate(()=>show());await page.getByRole('button',{name:'Verify and complete'}).click();
   await dialog.getByLabel('Latest synchronized release job ID').fill('job');await page.keyboard.press('Enter');
   await dialog.getByLabel(/Exact verified release commit/).fill('c0de');await page.keyboard.press('Enter');
   await dialog.getByLabel('Acceptance check you performed successfully').fill('Looked');await dialog.getByRole('button',{name:last}).click();await gone();};
  await steps('Cancel');await page.waitForTimeout(100);assert.equal(sent.length,1);
  await steps('Complete');await until(3);
  assert.deepEqual([sent[1][1].action,sent[1][1].job_id,sent[1][1].commit,sent[1][1].acceptance],['acceptance','job','c0de',[{check:'Looked',passed:true}]]);
  assert.deepEqual([sent[2][1].action,sent[2][1].expected_revision],['complete',8]);
  assert.deepEqual(errors,[]);await page.close();
 }
 console.log('Builds dialogs: abandon with a reason and three-step completion at phone and desktop width.');
}finally{await browser?.close();server.close();}
