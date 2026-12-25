// Browser fixture: "Report an issue" in the shared popover files the run, then takes an optional note.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/gutter/gutter.css"><button id="more">More</button>');return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [390,1280]){
  const page=await (await browser.newContext({viewport:{width,height:800},reducedMotion:'reduce'})).newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {bindReport}=await import('/web/chat/gutter/debug-rows.js');
   const {openPopover}=await import('/web/components/popover/popover.js');
   window.calls=[];window.fail=true;
   const ctx={request:async(url,method,body)=>{calls.push([url,method,body]);if(body.note&&fail){fail=false;throw Error('Try later');}return body.note?{noted:true}:{entry:7,created:true};}};
   const list=document.createElement('div');list.className='bubble-more';
   const row=document.createElement('button');row.className='bubble-more-row';row.id='report';const label=document.createElement('span');label.textContent='Report an issue';row.append(label);list.append(row);
   bindReport(row,label,{session_id:'s'},{id:'r'},ctx);
   openPopover({anchor:document.querySelector('#more'),content:list,label:'More',role:'menu',placement:'below',width:260,className:'bubble-more-popover'});
  });
  await page.locator('#report').click();
  await page.getByText('Reported as #7').waitFor();
  const field=page.getByLabel('Note for this report'),send=page.getByRole('button',{name:'Add note'});
  assert.equal(await send.isDisabled(),true,'an empty note is not sent');
  await field.click();
  assert.equal(await field.evaluate(e=>document.activeElement===e),true,'a press focuses the field');
  await page.keyboard.type('The list was empty');
  await send.click();
  await page.getByText('Try later').waitFor();
  assert.equal(await field.inputValue(),'The list was empty','a failed note keeps its words');
  await send.click();
  await page.getByText('Note added').waitFor();
  assert.deepEqual(await page.evaluate(()=>calls),[['/sessions/s/runs/r/report','POST',{}],...Array(2).fill(['/sessions/s/runs/r/report','POST',{note:'The list was empty'}])]);
  // Anyone but an administrator gets no entry number back: the row says only Reported.
  const plain=await page.evaluate(async()=>{
   const {bindReport}=await import('/web/chat/gutter/debug-rows.js');
   const row=document.createElement('button');const label=document.createElement('span');label.textContent='Report an issue';row.append(label);document.body.append(row);
   bindReport(row,label,{session_id:'s'},{id:'r2'},{request:async()=>({created:true,already_sent:false})});
   row.click();await new Promise(r=>setTimeout(r,50));return label.textContent;
  });
  assert.equal(plain,'Reported','no entry number for a non-administrator');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
  assert.deepEqual(errors,[]);
 }
}finally{await browser?.close();server.close();}
