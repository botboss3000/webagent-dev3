// Browser fixture: the webhook setup page stands outside the app shell, so it loads the shared
// confirm dialog's styles itself. Cancel keeps the token; approving asks the server for a new one.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
let asked=[];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  // The markup of webhooks.rs, shortened.
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/web/pages/webhook-setup/setup.css"><main data-webhook-id="hook"><h1>Orders</h1><section class="new-token"><button type="button" data-show-token>Show the token now (only once)</button> <button type="button" data-new-token>Make a new token</button><div class="new-token-result" role="status" aria-live="polite"></div></section></main><script type="module" src="/web/pages/webhook-setup/setup.js"></script></html>');return;}
  if(u.startsWith('/api/')){if(req.method==='POST')asked.push(u);res.setHeader('content-type','application/json');res.end(JSON.stringify({csrf_token:'fixture',header:'Authorization: sample'}));return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [360,1200])for(const colorScheme of ['dark','light']){
  asked=[];
  const page=await browser.newPage({viewport:{width,height:800},colorScheme});page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  page.on('dialog',d=>{errors.push('browser popup: '+d.message());void d.dismiss();});
  await page.goto('http://127.0.0.1:'+server.address().port+'/',{waitUntil:'networkidle'});
  const dialog=page.getByRole('dialog',{name:'Make a new token?'}),open=()=>page.locator('[data-new-token]').click();
  await open();
  const look=await dialog.evaluate(d=>{const s=getComputedStyle(d),r=d.getBoundingClientRect(),light=c=>{const n=document.createElement('canvas').getContext('2d',{willReadFrequently:true});n.fillStyle=c;n.fillRect(0,0,1,1);return n.getImageData(0,0,1,1).data[0]>127;};
   return {fits:r.left>=0&&r.right<=innerWidth,padding:s.paddingTop,lightBox:light(s.backgroundColor),lightText:light(s.color)};});
  assert.deepEqual(look,{fits:true,padding:'20px',lightBox:colorScheme==='light',lightText:colorScheme==='dark'},width+' '+colorScheme);
  await dialog.getByRole('button',{name:'Cancel'}).click();assert.deepEqual(asked,[]);
  await open();await dialog.getByRole('button',{name:'Make a new token'}).click();
  await page.getByText('Authorization: sample').waitFor();
  assert.deepEqual(asked,['/api/v3/core/webhooks/hook/token']);
  assert.deepEqual(errors,[]);
  if(process.env.SHOTS){await page.screenshot({path:`${process.env.SHOTS}/wh${width}${colorScheme}.png`});await open();await page.screenshot({path:`${process.env.SHOTS}/whd${width}${colorScheme}.png`});}
  await page.close();
 }
 console.log('Webhook setup: token question styled, Cancel and approve, phone and desktop, dark and light.');
}finally{await browser?.close();server.close();}
