// Browser fixture: File Manager questions use the shared confirm dialog and its failures show in the
// page's own notice, at phone and desktop width. The server is a stub; no file is touched.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css'];
let calls=[],refuse='';
const json=(res,value,status=200)=>{res.statusCode=status;res.setHeader('content-type','application/json');res.end(JSON.stringify(value));};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body><main id="host" style="height:100vh"></main></body>');return;}
  if(u==='/api/v3/auth/me')return json(res,{user_id:'admin',is_admin:true,csrf_token:'fixture'});
  if(u==='/api/v3/file-manager'){
   let body='';for await(const part of req)body+=part;const call=JSON.parse(body);
   if(call.action==='tree')return json(res,{path:'/code',project_root:'/code',parent:null,entries:[{name:'notes.txt',path:'/code/notes.txt',is_dir:false,size:5}]});
   if(call.action==='read')return json(res,{path:'/code/notes.txt',content:'hello',binary:false,encoding:'utf-8',size:5,sha256:'a'});
   if(['write','delete','rename'].includes(call.action)){calls.push(call.new_path||call.action);return refuse?json(res,{error:refuse},403):json(res,{path:call.path,sha256:'b'});}
   return json(res,{});
  }
  if(!u.startsWith('/web/'))return json(res,{},404);
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.html')?'text/html':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const phone of [false,true]){
  calls=[];refuse='';
  const context=await browser.newContext({viewport:phone?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  page.on('dialog',d=>{errors.push('browser popup: '+d.message());void d.dismiss();});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{const {start}=await import('/web/admin/pages/file-manager/page.js');await start(document.querySelector('#host'));});
  const row=page.locator('.files-tree-row',{hasText:'notes.txt'}),dialog=page.getByRole('dialog'),gone=()=>page.locator('.confirm-dialog').waitFor({state:'detached'});
  const remove=async()=>{await row.click({button:'right'});await page.getByRole('menuitem',{name:'Delete…'}).click();await dialog.waitFor();};
  await row.waitFor();
  await page.waitForFunction(()=>[...document.styleSheets].some(sheet=>sheet.href?.includes('/files.css')));
  // The menu drops its history entry as the question opens; the question stays.
  await remove();await page.waitForTimeout(150);
  assert.equal(await dialog.getAttribute('aria-label'),'Delete the file “notes.txt”?');
  assert.deepEqual(await dialog.locator('p').allTextContents(),['/code/notes.txt','This cannot be undone.']);
  await dialog.getByRole('button',{name:'Cancel'}).click();await gone();
  await remove();await page.keyboard.press('Escape');await gone();
  assert.deepEqual(calls,[],'Cancel and Escape delete nothing');
  refuse='The file is locked';
  await remove();await dialog.getByRole('button',{name:'Delete'}).click();
  await page.getByRole('status').filter({hasText:'Delete failed: The file is locked'}).waitFor();
  assert.deepEqual(calls,['delete']);
  // A missing Host Admin grant keeps its own approval form instead of a failure notice.
  refuse='Host Admin must authorize this folder';
  await remove();await dialog.getByRole('button',{name:'Delete'}).click();
  await page.locator('.files-toast-grant .files-toast-form').waitFor();
  assert.equal(await page.getByText('Delete failed').count(),0);
  // Another failure leaves the open form, and what is typed in it, alone.
  await page.getByLabel('Host approval passphrase').fill('typed');refuse='The file is locked';
  await remove();await dialog.getByRole('button',{name:'Delete'}).click();
  const failure=page.getByRole('dialog',{name:'Delete failed: The file is locked'});await failure.waitFor();
  await failure.getByRole('button',{name:'OK'}).click();await gone();
  assert.equal(await page.getByLabel('Host approval passphrase').inputValue(),'typed');
  refuse='';
  await remove();await dialog.getByRole('button',{name:'Delete'}).click();await gone();
  await page.waitForTimeout(100);assert.equal(calls.length,4);
  await row.click({button:'right'});await page.getByRole('menuitem',{name:'Rename…'}).click();
  await page.getByLabel('New name').fill('later.txt');await page.keyboard.press('Enter');await gone();
  for(let i=0;i<50&&calls.length<5;i++)await page.waitForTimeout(20);assert.equal(calls[4],'/code/later.txt');
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('File Manager dialogs: delete question, failure notice and approval form at phone and desktop width.');
}finally{await browser?.close();server.close();}
