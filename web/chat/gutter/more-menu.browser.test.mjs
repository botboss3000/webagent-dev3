// Browser fixture: the More menu near a vertical edge opens toward the roomier side and stays inside the viewport.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/gutter/gutter.css"><button id="more" style="position:fixed;right:10px;bottom:10px">More</button>');return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [260,390,1280]){
  const page=await (await browser.newContext({viewport:{width,height:700},reducedMotion:'reduce'})).newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  const open=async()=>{
   await page.evaluate(async()=>{
    const {openMoreMenu}=await import('/web/chat/gutter/more-menu.js');
    const ctx={getRun:()=>({usage:{known_cost_usd:0.12},model:{model:'m'},context_summary:{envelope_bytes:400}}),refresh:async()=>{}};
    openMoreMenu(document.querySelector('#more'),{id:'message-123456789',run_id:'r1'},'agent',{},ctx);
   });
   await page.locator('.popover.is-open').waitFor();await page.waitForTimeout(350);
  };
  const close=async()=>{await page.keyboard.press('Escape');await page.locator('.popover').waitFor({state:'detached'});};
  const inside=async()=>{const box=await page.locator('.popover').boundingBox();return box.x>=0&&box.y>=0&&box.x+box.width<=width&&box.y+box.height<=700;};

  await open();
  assert.equal(await page.locator('.popover').getAttribute('data-placement'),'above','opens above near the bottom edge');
  assert.ok(await inside(),`the whole panel is inside the ${width}x700 viewport near the bottom edge`);
  await close();

  await page.evaluate(()=>{const button=document.querySelector('#more');button.style.top='10px';button.style.left='10px';button.style.right='auto';button.style.bottom='auto';});
  await open();
  assert.equal(await page.locator('.popover').getAttribute('data-placement'),'below','opens below near the top edge');
  assert.ok(await inside(),`the whole panel is inside the ${width}x700 viewport near the top edge`);
  await close();

  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
  assert.deepEqual(errors,[]);
 }
}finally{await browser?.close();server.close();}
