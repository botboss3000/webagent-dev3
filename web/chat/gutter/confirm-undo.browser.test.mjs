// Browser fixture: the undo question in the shared dialog keeps its answers and the chat's panel look.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css','chat/gutter/gutter.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body></body>');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [360,1200])for(const light of [false,true]){
  const page=await browser.newPage({viewport:{width,height:740}});page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async light=>{document.body.classList.toggle('light-mode',light);const {confirmUndo}=await import('/web/chat/gutter/confirm-undo.js');
   window.ask=(...args)=>{window.answer=undefined;void confirmUndo(...args).then(value=>{window.answer=value;});};},light);
  const dialog=page.getByRole('dialog',{name:'Undo this message and all later messages?'});
  const answer=async(args,act)=>{await page.evaluate(list=>ask(...list),args);await dialog.waitFor();await act();await page.locator('.confirm-dialog').waitFor({state:'detached'});return page.evaluate(()=>window.answer);};
  const press=name=>()=>dialog.getByRole('button',{name,exact:true}).click();
  assert.equal(await answer([false],press('Undo')),'replace');
  assert.equal(await answer([false],press('Cancel')),null);
  assert.equal(await answer([false,{stop:true}],press('Stop and undo')),'replace');
  assert.equal(await answer([true],press('Clear & replace')),'replace');
  assert.equal(await answer([true],press('Keep current')),'keep');
  assert.equal(await answer([true],press('Append')),'append');
  const look=await answer([true,{stop:true,blocked:'Something is still running in this chat.'}],async()=>{
   const facts=await dialog.evaluate(d=>{d.style.setProperty('--ap-misc-fill','rgb(1, 2, 3)');const r=d.getBoundingClientRect();
    return {focus:document.activeElement.textContent,paragraphs:d.querySelectorAll('p').length,fits:r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight&&d.scrollWidth<=d.clientWidth,fill:getComputedStyle(d).backgroundColor};});
   assert.deepEqual(facts,{focus:'Cancel',paragraphs:4,fits:true,fill:'rgb(1, 2, 3)'});
   if(process.env.SHOTS){await dialog.evaluate(d=>d.style.removeProperty('--ap-misc-fill'));await page.screenshot({path:`${process.env.SHOTS}/undo${width}${light?1:0}.png`});}
   await page.keyboard.press('Escape');});
  assert.equal(look,null);
  assert.deepEqual(errors,[]);await page.close();
 }
 console.log('Undo question: every answer, Cancel, Escape and the chat panel look; phone and desktop, dark and light.');
}finally{await browser?.close();server.close();}
