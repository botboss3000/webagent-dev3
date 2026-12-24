// Storage panel "What uses your storage": the breakdown rows, zero rows hidden, no overflow at
// phone width and one row per part at desktop width.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{try{const file=path.resolve(root,'.'+new URL(req.url,'http://localhost').pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/html');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const MIB=1024*1024;
let browser;try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const width of [390,1280]){
  const page=await browser.newPage({viewport:{width,height:850}});const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/web/pages/sessions/sessions.html');
  await page.evaluate(async MIB=>{
   document.head.innerHTML='<link rel="stylesheet" href="/web/pages/sessions/sessions.css">';document.body.innerHTML='';
   await new Promise(r=>{const link=document.head.firstChild;if(link.sheet)r();else link.onload=r;});
   const request=async url=>{
    if(url==='/storage')return {used_bytes:31*MIB,limit_bytes:100*MIB,warning_percent:80,full:false,auto_cleanup:null};
    if(url==='/storage/sessions')return {sessions:[{id:'s1',title:'Big chat with a rather long title that wraps',status:'active',last_active_at:Date.now()/1000,bytes:12*MIB}],breakdown:{history:12*MIB,files:5*MIB,folders:0,ui_elements:2*MIB,other:12*MIB}};
    throw Error('Unexpected '+url);
   };
   const {openStoragePanel}=await import('/web/pages/sessions/js/storage-panel.js');
   openStoragePanel({request});
   await new Promise(r=>setTimeout(r,300));
  },MIB);
  const rows=await page.evaluate(()=>[...document.querySelectorAll('.storage-panel-use')].map(row=>({part:row.dataset.part,label:row.querySelector('dt').firstChild.textContent,help:row.querySelector('dt .storage-panel-help')?.textContent||'',value:row.querySelector('dd').textContent,top:Math.round(row.getBoundingClientRect().top)})));
  assert.deepEqual(rows.map(r=>[r.label,r.value,r.help]),[
   ['Chats and history','12 MB',''],['Attached files','5 MB',''],['Saved UI elements','2 MB','Not removed here.'],['Other account data','12 MB','Records of past answers, notes and settings. A chat\'s records go when you delete the chat.']],'zero-byte folders row hidden');
  assert.equal(new Set(rows.map(r=>r.top)).size,rows.length,'one row per part');
  assert.ok(await page.evaluate(()=>!document.querySelector('.storage-panel-uses').hidden));
  const overflow=await page.evaluate(()=>{const panel=document.querySelector('.storage-panel');return {doc:document.documentElement.scrollWidth>innerWidth,panel:panel.scrollWidth>panel.clientWidth};});
  assert.deepEqual(overflow,{doc:false,panel:false},'no horizontal overflow at '+width);
  // Each value sits inside the panel on the same line as or under its label.
  const inside=await page.evaluate(()=>{const p=document.querySelector('.storage-panel').getBoundingClientRect();return [...document.querySelectorAll('.storage-panel-use dd')].every(dd=>{const r=dd.getBoundingClientRect();return r.left>=p.left&&r.right<=p.right;});});
  assert.ok(inside,'values stay inside the panel at '+width);
  assert.deepEqual(errors,[]);
  await page.close();
 }
 // The owner's guest archive is its own row, with where to delete it.
 {
  const page=await browser.newPage({viewport:{width:390,height:850}});const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/web/pages/sessions/sessions.html');
  const rows=await page.evaluate(async MIB=>{
   document.body.innerHTML='';
   const request=async url=>{
    if(url==='/storage')return {used_bytes:3*MIB,limit_bytes:100*MIB,warning_percent:80,full:false,auto_cleanup:null};
    if(url==='/storage/sessions')return {sessions:[],breakdown:{history:2*MIB,guest_archives:MIB}};
    throw Error('Unexpected '+url);
   };
   const {openStoragePanel}=await import('/web/pages/sessions/js/storage-panel.js');
   openStoragePanel({request});
   await new Promise(r=>setTimeout(r,300));
   return [...document.querySelectorAll('.storage-panel-use')].map(row=>[row.querySelector('dt').firstChild.textContent,row.querySelector('dd').textContent,row.querySelector('dt .storage-panel-help')?.textContent||'']);
  },MIB);
  assert.deepEqual(rows,[['Chats and history','2 MB',''],['Guest archive','1 MB',"Your agents' guests' chats. Delete them on the agent's Guest archive page."]]);
  assert.deepEqual(errors,[]);
  await page.close();
 }
 console.log('storage panel breakdown: ok');
}finally{await browser?.close();server.close();}
