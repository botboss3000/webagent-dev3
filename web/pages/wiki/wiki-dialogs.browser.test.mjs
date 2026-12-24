// Browser fixture: restoring a wiki version asks in the shared dialog. Cancel and Escape send nothing.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css','pages/wiki/wiki.css'];
const ANSWERS={'/api/v3/auth/me':{user_id:'admin',is_admin:true,csrf_token:'fixture'},'/api/v3/wiki/articles/a':{slug:'a',title:'A',body:'x',content:'x',can_edit:true,revision:2,status:'published'},
 '/api/v3/wiki/articles':{articles:[{slug:'a',title:'A',status:'published'}],can_edit:true},'/api/v3/wiki/articles/a/backlinks':{backlinks:[]},'/api/v3/wiki/articles/a/history':{current_revision:2,revisions:[{revision:2,revision_id:'r2',updated_at:2,title:'A'},{revision:1,revision_id:'r1',updated_at:1,title:'A'}]}};
let sent=[];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body><main id="host"></main></body>');return;}
  if(u.startsWith('/api/')){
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
  await page.evaluate(async()=>{const {start}=await import('/web/pages/wiki/page.js');await start(document.querySelector('#host'));document.dispatchEvent(new CustomEvent('webagent:wiki-show',{detail:{slug:'a'}}));});
  const dialog=page.getByRole('dialog'),gone=()=>page.locator('.confirm-dialog').waitFor({state:'detached'});
  const until=async(count)=>{for(let i=0;i<100&&sent.length<count;i++)await page.waitForTimeout(20);assert.equal(sent.length,count);};
  const refused=async(open)=>{for(const refuse of [()=>dialog.getByRole('button',{name:'Cancel'}).click(),()=>page.keyboard.press('Escape')]){await open();await dialog.waitFor();await refuse();await gone();}assert.equal(sent.length,0);};
  await page.locator('[data-act="history"]').click();
  const restore=()=>page.getByRole('button',{name:'Restore',exact:true}).first().click();
  await refused(restore);
  await restore();assert.equal(await dialog.getAttribute('aria-label'),'Restore this version?');await dialog.getByRole('button',{name:'Restore'}).click();await gone();await until(1);
  assert.equal(sent[0][2],'PATCH');assert.equal(sent[0][1].action,'restore');assert.equal(sent[0][1].revision_id,'r1');
  assert.deepEqual(errors,[]);await page.close();
 }
 console.log('Wiki restore question at phone and desktop width.');
}finally{await browser?.close();server.close();}
