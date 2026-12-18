import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

function makeServer() {
  const server=http.createServer(async(req,res)=>{
    const url=new URL(req.url,'http://localhost');
    if(url.pathname==='/api/v3/auth/me'){res.setHeader('content-type','application/json');res.end(JSON.stringify({is_admin:true,csrf_token:'fixture'}));return;}
    if(url.pathname==='/admin/performance'){
      const days=Number(url.searchParams.get('window_days')||30);
      res.setHeader('content-type','application/json');
      res.end(JSON.stringify({window_days:days,totals:{},problems:{},tests:{},builders:[],auditors:[],audits:[],summary:null}));
      return;
    }
    if(url.pathname==='/fixture'){
      res.setHeader('content-type','text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><section id="perf"></section>'+
       '<script type="module">import {mountPerformance} from "/web/admin/pages/performance/performance-page.js";await mountPerformance(document.querySelector("#perf"));</script>');
      return;
    }
    try{
      const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
      res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
      res.end(await fs.readFile(file));
    }catch{res.statusCode=404;res.end('{}');}
  });
  return server;
}

let browser;
try{
  browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
  const server=makeServer();
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const base='http://127.0.0.1:'+server.address().port;
  // Default window when nothing is stored.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'30');
    assert.deepEqual(errors,[]);
    await context.close();
  }
  // A stored valid window is selected on mount.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.addInitScript(()=>{try{localStorage.setItem('webagent.performance.windowDays','90');}catch{}})
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'90');
    await context.close();
  }
  // Choosing a window persists and survives a reload.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    await page.selectOption('.pt-window','7');
    await page.waitForTimeout(100);
    await page.reload();
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'7');
    await context.close();
  }
  // An invalid stored value is ignored.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.addInitScript(()=>{try{localStorage.setItem('webagent.performance.windowDays','42');}catch{}})
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'30');
    await context.close();
  }
  // Storage being blocked does not break the page.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.addInitScript(()=>{window.localStorage={getItem(){throw new Error('blocked');},setItem(){throw new Error('blocked');}};});
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'30');
    assert.deepEqual(errors,[]);
    await context.close();
  }
  await new Promise(resolve=>server.close(resolve));
}finally{await browser?.close();}
