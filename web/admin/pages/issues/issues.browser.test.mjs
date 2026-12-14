import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The table rows arrive newest-updated first with a resolved row among them, so the page's
// defaults (sorted by entry number, resolved hidden) have to reorder and filter them.
const rows=()=>[
 {entry:53,title:'Third',feature:'broker',kind:'bug',status:'in_progress',priority:'normal',occurrences:1,comments:0,created_by:'admin',created_at:1700000300,updated_at:1700000300,claimed_task:'',resolution_commit:''},
 {entry:101,title:'Done long ago',feature:'broker',kind:'bug',status:'resolved',priority:'normal',occurrences:1,comments:0,created_by:'admin',created_at:1700000400,updated_at:1700000400,claimed_task:'',resolution_commit:'abc123'},
 {entry:52,title:'Fixture entry',feature:'Agent tools',kind:'friction',status:'open',priority:'high',occurrences:1,comments:1,created_by:'admin',created_at:1700000200,updated_at:1700000200,claimed_task:'',resolution_commit:''}
];
const entry52=()=>({entry:{entry:52,feature:'Agent tools',kind:'friction',status:'open',priority:'high',title:'Fixture entry',
 body:'The awkward part',detail:'The cost',error_signature:'fixture-sig',merged_into:null,claimed_by:'',claimed_task:'',claimed_at:0,
 created_by:'admin',created_at:1700000200,updated_at:1700000200,resolution_commit:'',resolution_note:'',resolved_at:0,
 verified_at:1700000600,verified_by:'admin',verified_commit:'abc123'},
 occurrences:[{occurrence:1,session_id:'s1',note:'Filed',error_signature:'fixture-sig',created_by:'admin',created_at:1700000200}],
 comments:[{comment:7,body:'Filed in this fixture',created_by:'admin',created_at:1700000200}],
 links:[{kind:'suggested',score:0.51,direction:'to',other:53,other_title:'Third',other_status:'in_progress',created_by:'admin',created_at:1700000200}]});

let revised=false;const posts=[];
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');res.setHeader('content-type','application/json');
 if(url.pathname==='/api/v3/auth/me'){res.end(JSON.stringify({is_admin:true,csrf_token:'fixture'}));return;}
 if(url.pathname==='/api/v3/admin/issues'){res.end(JSON.stringify({entries:rows(),limit:5000}));return;}
 if(url.pathname==='/api/v3/admin/issues/52'){
  const detail=entry52();
  if(revised){detail.entry.title='Fixture entry revised';
   detail.comments.push({comment:9,body:'Revised title.\nPrevious title: Fixture entry',created_by:'admin',created_at:1700000500});}
  res.end(JSON.stringify(detail));return;}
 if(url.pathname==='/api/v3/admin/issues/manage'&&req.method==='POST'){
  const body=await new Promise((resolve,reject)=>{let raw='';req.on('data',chunk=>raw+=chunk);req.on('end',()=>resolve(JSON.parse(raw)));req.on('error',reject);});
  posts.push(body);revised=body.action==='revise';
  res.end(JSON.stringify({action:'revise',entry:52,revised:true,changed:['title'],comment:9}));return;}
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><section id="issues"></section>'+
   '<script type="module">import {mountIssues} from "/web/admin/pages/issues/issues-page.js";await mountIssues(document.querySelector("#issues"));</script>');return;}
 try{
  const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
  res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('{}');}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
let browser;
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of[false,true]){
  revised=false;posts.length=0;
  const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:900},isMobile:mobile,hasTouch:mobile});
  const page=await context.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/fixture');
  // Default view: entry numbers ascending, the resolved row filtered out, the filter marked.
  await page.waitForFunction(()=>document.querySelectorAll('tr.dt-row').length===2);
  assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('tr.dt-row td:first-child')].map(td=>td.textContent)),['52','53']);
  assert.match(await page.locator('.dt-count').innerText(),/2 of 3 entries/);
  assert.equal(await page.locator('.dt-head[aria-label="Status (filtered)"]').count(),1);
  // The entry detail: the revise form is prefilled with the entry's words.
  await page.locator('tr.dt-row').first().click();
  await page.waitForFunction(()=>!document.querySelector('.it-detail').hidden);
  assert.match(await page.locator('.it-detail h3').innerText(),/#52 Fixture entry/);
  assert.equal(await page.locator('[aria-label="Title"]').inputValue(),'Fixture entry');
  assert.equal(await page.locator('[aria-label="Body"]').inputValue(),'The awkward part');
  // Verification and relations: the stamped premise and the suggestion with its score.
  const detailText=await page.locator('.it-detail').innerText();
  assert.match(detailText,/Verified at[\s\S]*abc123/);
  assert.match(detailText,/Related \(1\)/);
  assert.match(detailText,/suggested · #53 Third · \(in progress\) · 0\.51/);
  // Revise the title; the refusal-free store answer reloads the entry with the trail comment.
  await page.locator('[aria-label="Title"]').fill('Fixture entry revised');
  await page.getByRole('button',{name:'Revise'}).last().click();
  await page.waitForFunction(()=>document.body.innerText.includes('Revised title.'));
  assert.deepEqual(posts,[{action:'revise',entry:52,title:'Fixture entry revised',error_signature:'fixture-sig',body:'The awkward part',detail:'The cost'}]);
  assert.match(await page.locator('.it-detail h3').innerText(),/#52 Fixture entry revised/);
  assert.equal(errors.length,0);
  await context.close();
 }
 console.log('issues page: revise action, default sort and resolved-hidden view pass on desktop and phone widths');
}finally{
 await browser?.close();server.close();
}
