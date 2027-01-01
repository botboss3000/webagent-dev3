import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../..',import.meta.url).pathname);

// The bar's way out on a Builds page an edit broke: no lane, a lane whose panel never opens, a switch that does nothing. A
// page that works never sees it. The page's clock is moved forward, so nothing waits for real.
const LANE='<div class="qstrip" data-lane="live-preview"><button id="chip">On</button></div>';
const PANEL='<section class="lp-panel"><button class="lp-switch">switch</button><button class="lp-off">off</button></section>';
let posts=[],on=true;
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 if(url.pathname==='/api/v3/auth/me'){res.end('{"csrf_token":"fixture"}');return;}
 if(url.pathname==='/api/v3/admin/live-preview/bar'){res.end(JSON.stringify({on,own:false,groups:[],build:'b'}));return;}
 if(url.pathname==='/api/v3/admin/live-preview'){let raw='';for await(const part of req)raw+=part;posts.push(JSON.parse(raw));on=false;res.end('{}');return;}
 if(url.pathname==='/app'){res.setHeader('content-type','text/html');
  res.end('<!doctype html><link rel="stylesheet" href="/web/live-preview/bar.css"><body><main></main><script type="module" src="/web/live-preview/bar.js"></script>');return;}
 try{const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':'text/css');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('{}');}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const base='http://127.0.0.1:'+server.address().port;
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 const open=async(html,hash='#/admin/builds')=>{
  const page=await browser.newPage({viewport:{width:390,height:844}});posts=[];on=true;
  await page.clock.install();
  await Promise.all([page.waitForResponse(r=>r.url().endsWith('/bar')),page.goto(base+'/app'+hash)]);
  await page.evaluate(body=>{document.querySelector('main').innerHTML=body;
   document.querySelector('#chip')?.addEventListener('click',()=>{if(window.works)document.querySelector('main').insertAdjacentHTML('beforeend',window.works);});},html);
  return page;
 };
 const offered=async(page,ms)=>{await page.clock.runFor(ms);await page.waitForTimeout(100);await page.clock.runFor(1100);return page.getByRole('button',{name:'Turn preview off'}).isVisible();};

 let page=await open('');
 assert.equal(await offered(page,10000),false,'not before 20 seconds');
 assert.equal(await offered(page,12000),true,'no lane');
 await Promise.all([page.waitForEvent('load'),page.getByRole('button',{name:'Turn preview off'}).click()]);
 assert.deepEqual(posts,[{action:'switch',on:false}]);
 await page.close();

 page=await open('','#/admin/users');
 assert.equal(await offered(page,30000),false,'another page has no lane to miss');
 await page.close();

 page=await open(LANE);
 assert.equal(await offered(page,30000),false,'the lane is there');
 await page.click('#chip');
 assert.equal(await offered(page,3000),true,'a press that opens no panel');
 await page.close();

 page=await open(LANE+'<button id="other">Other</button>');
 await page.click('#chip');await page.click('#other');
 assert.equal(await offered(page,3000),false,'another press came after it');
 await page.close();

 page=await open(LANE);
 await page.evaluate(panel=>{window.works=panel;},PANEL);
 await page.click('#chip');
 assert.equal(await offered(page,3000),false,'the panel opened');
 await page.click('.lp-off');
 assert.equal(await offered(page,3000),false,'the switch gets its time');
 assert.equal(await offered(page,7000),true,'the preview is still on');
 await page.close();
 console.log('live preview bar browser test passed');
}finally{
 await browser?.close();
 server.close();
}
