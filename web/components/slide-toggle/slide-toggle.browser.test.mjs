// The slide toggle in Chromium: its mark stands on the chosen one, slides to another and follows a new size, by mouse,
// keyboard and setValue; a toggle drawn anew for a change slides too; with reduced motion it jumps.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><main id="host"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const reducedMotion of ['no-preference','reduce']){
  const page=await (await browser.newContext({reducedMotion,viewport:{width:390,height:600}})).newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {createSlideToggle}=await import('/web/components/slide-toggle/slide-toggle.js');window.said=[];
   const options=[['desktop','Desktop'],['phone','Phone'],['widget','Widget']].map(([value,label])=>({value,label})),host=document.getElementById('host');
   window.toggle=createSlideToggle({label:'Layout',options,value:'phone',round:true,onChange:id=>said.push(id)});host.append(toggle.element);
   const draw=value=>{document.getElementById('anew')?.remove();const one=createSlideToggle({label:'Anew',keep:'test',options,value,onChange:draw}).element;one.id='anew';host.append(one);};draw('desktop');
  });
  const at=(id='[aria-label="Layout"]')=>page.evaluate(id=>{const box=document.querySelector(id),mark=box.querySelector('.slide-toggle-mark').getBoundingClientRect(),on=box.querySelector('[aria-checked="true"]').getBoundingClientRect();return {off:Math.abs(mark.left-on.left)+Math.abs(mark.width-on.width),width:mark.width};},id);
  // Its stylesheet loads after it is drawn, and the mark follows the size that gives.
  await page.waitForFunction(()=>{const mark=document.querySelector('.slide-toggle-mark').getBoundingClientRect(),on=document.querySelector('[aria-label="Layout"] [aria-checked="true"]').getBoundingClientRect();
   return mark.width>20&&Math.abs(mark.left-on.left)+Math.abs(mark.width-on.width)<2;},null,{timeout:6000}).catch(()=>assert.fail('it starts on the chosen one'));
  const moves=async(press,id)=>{await press();const first=(await at(id)).off;await page.waitForTimeout(500);assert.ok((await at(id)).off<2,'it ends on the chosen one');return first;};
  const slid=await moves(()=>page.evaluate(()=>document.querySelector('[aria-label="Layout"] button:last-child').click()));
  if(reducedMotion==='reduce')assert.ok(slid<2,'no motion');else assert.ok(slid>20,'it slides there');
  await page.locator('[aria-label="Layout"] button').last().focus();await page.keyboard.press('ArrowRight');
  assert.deepEqual(await page.evaluate(()=>said),['widget','desktop'],'the arrows go round');
  await moves(()=>page.evaluate(()=>toggle.setValue('phone')));assert.equal(await page.evaluate(()=>said.length),2,'setValue says nothing');
  await page.evaluate(()=>{toggle.element.style.setProperty('--toggle-pad','4px');});await page.waitForTimeout(100);assert.ok((await at()).off<2,'it follows a new size');
  const anew=await moves(()=>page.evaluate(async()=>{document.querySelector('#anew button:last-child').click();await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));}),'#anew');
  if(reducedMotion!=='reduce')assert.ok(anew>10,'drawn anew, it slides too');
  assert.deepEqual(errors,[]);
 }
 console.log('slide toggle: pass');
}finally{await browser?.close();server.close();}
