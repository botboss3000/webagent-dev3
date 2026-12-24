import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/pages/agent/agents.css"><link rel="stylesheet" href="/web/pages/agent/guest-archive/guest-archive.css"><link rel="stylesheet" href="/web/shared-assets/shell/app.css"><main id="host" style="padding:12px;max-width:900px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":true,"duration_ms":17}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {renderGuestArchive}=await import('/web/pages/agent/guest-archive/page.js');
   const a='a'.repeat(64),b='b'.repeat(64),c='c'.repeat(64);
   window.fixture={deleted:[],archives:[
    {id:a,guest:'Guest 3f9a2c',title:'Opening hours',messages:4,bytes:2048,archived_at:1798000000,delete_after:1829536000,last_at:1797990000},
    {id:b,guest:'Guest 3f9a2c',title:'Refund',messages:2,bytes:1024,archived_at:1797900000,delete_after:1829436000,last_at:1797890000},
    {id:c,guest:'Guest 77d0e1',title:'',messages:1,bytes:900,archived_at:1797800000,delete_after:1829336000,last_at:null}]};
   const request=async(url,method='GET',body)=>{
    if(url==='/guest-archives?agent_id=one')return {archives:fixture.archives.filter(item=>!fixture.deleted.includes(item.id)),used_bytes:fixture.deleted.length===3?0:3972,space_bytes:107374182,keep_days:365,skipped:{chats:2,since:1797000000}};
    if(url==='/guest-archives/'+a+'?offset=0')return {total:2,offset:0,omitted:0,messages:[
     {role:'user',text:'<img src=x onerror="window.hacked=1">When are you open?',at:1797980000,attachments:[{name:'map.png',type:'image/png',size:4096,kept:false}]},
     {role:'assistant',text:'From 9 to 5.',at:1797980010}]};
    if(url==='/guest-archives/delete'&&method==='POST'){fixture.deleted.push(...body.ids);return {deleted:body.ids.length};}
    throw Error('Unscoped route '+url);
   };
   window.remount=()=>renderGuestArchive(document.querySelector('#host'),request,{agentId:'one'});await remount();
  });
  const groups=page.locator('.ga-group');
  assert.deepEqual(await groups.locator('.members-section-title').allTextContents(),['Guest 3f9a2c','Guest 77d0e1']);
  assert.match(await groups.first().locator('.members-section-count').textContent(),/^2 chats · deleted for good on /);
  assert.match(await page.locator('.ga-warning').textContent(),/Archive space full: 2 expired guest chats were deleted without a copy since /);
  assert.equal(await groups.nth(1).locator('tbody td').first().textContent(),'Untitled chat');
  const download=groups.first().locator('a.ac-btn').first();
  assert.equal(await download.getAttribute('href'),'/api/v3/guest-archives/'+'a'.repeat(64)+'/download');
  assert.equal(await download.getAttribute('download'),'');
  // Phone: the rows stack as cards with full-width, 44 px buttons.
  const open=groups.first().getByRole('button',{name:'Open'}).first();
  const box=await open.boundingBox();
  if(touch)assert.ok(box.height>=44,'touch target '+box.height);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  // Open shows guest text as text, never as HTML.
  await open.click();
  await page.locator('.ga-message').first().waitFor();
  assert.equal(await page.locator('.ga-text').first().textContent(),'<img src=x onerror="window.hacked=1">When are you open?');
  assert.equal(await page.locator('.ga-messages img').count(),0);
  assert.equal(await page.evaluate(()=>window.hacked),undefined);
  assert.deepEqual(await page.locator('.ga-who').allTextContents().then(t=>t.map(s=>s.split(' · ')[0])),['Guest','Agent']);
  assert.match(await page.locator('.ga-file').textContent(),/^Attachment not kept: map\.png \(image\/png, 4 KB\)$/);
  assert.equal(await page.getByRole('button',{name:'Show more'}).isHidden(),true);
  await page.getByRole('button',{name:'Back'}).click();
  // Delete asks once more, then removes the archive.
  const del=page.locator('.ga-group').nth(1).locator('.ga-actions .ga-delete');
  await del.click();
  assert.equal(await del.textContent(),'Press again to delete');
  assert.deepEqual(await page.evaluate(()=>fixture.deleted),[]);
  await del.click();
  await page.locator('.ga-group').nth(1).waitFor({state:'detached'});
  assert.deepEqual(await page.evaluate(()=>fixture.deleted),['c'.repeat(64)]);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  // Nothing stored reads as 0 KB (#609).
  assert.match(await page.locator('.ga-usage').textContent(),/^Archives use 4 KB of /);
  await page.evaluate(()=>{fixture.deleted=fixture.archives.map(item=>item.id);return remount();});
  assert.match(await page.locator('.ga-usage').textContent(),/^Archives use 0 KB of /);
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Guest archive: grouped by guest, space warning, download link, text-only Open, two-press Delete, touch and desktop widths.');
}finally{await browser?.close();await new Promise(r=>server.close(r));}
