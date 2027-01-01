// Stopping a build and clearing a retained-work reminder on the Builds page: both are sent once with the
// administrator's CSRF token, a repeat after a lost answer is the same request, somebody who is no administrator any more
// sends nothing, and the comparison with the queue only reads and shows names as text.
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const now=Math.floor(Date.now()/1000),KEPT='a'.repeat(64);
let admin=true,reviewed=false,lost=false,preflight=null,writes=[];
const job=()=>({job_id:'job-q1',task_id:'queue-task',operation:'build_deploy',status:'queued',phase:'queued',created_at:now-300,queue_place:1,summary:'Change for queue-task',
 session_name:'Queue chat',session_id:'sess-q',queue_preflight:preflight,cancellation:{available:true,mode:'queued',affected_job_ids:['job-q1','job-q2']}});
const kept=()=>reviewed?[]:[{id:KEPT,task_id:'retained-task',origin:'codex',notification:'Investigate unique edits.',retained_bytes:1024,session_id:null}];
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost'),reply=(body,status=200)=>{res.writeHead(status,{'content-type':'application/json'});res.end(JSON.stringify(body));};
 if(req.method==='POST'&&!url.pathname.endsWith('/scheduler')){
  let raw='';for await(const part of req)raw+=part;
  writes.push({path:url.pathname,token:req.headers['x-csrf-token'],body:raw});
  if(lost){res.writeHead(502,{'content-type':'text/html'});return res.end('<h1>Bad gateway</h1>');}
  if(url.pathname.endsWith('/review')){reviewed=true;return reply({status:'reviewed'});}
  return reply({disposition:'stop_requested'});
 }
 if(url.pathname==='/api/v3/auth/me')return reply({is_admin:admin,csrf_token:'fixture-csrf'});
 if(url.pathname==='/api/v3/admin/builds')return reply({jobs:[job()],resources:{},leftovers:kept(),leftover_total:kept().length,board:{notes:[]},synchronization:null,scheduler:{tasks:[],total:0,offset:0,next_offset:null}});
 if(url.pathname.startsWith('/api/'))return reply({});
 if(url.pathname==='/fixture'){
  res.setHeader('content-type','text/html');
  return res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+['shell/tokens.css','components/button/button.css','components/list/list.css','components/popover/popover.css','admin/pages/builds/builds.css'].map(css=>`<link rel="stylesheet" href="/web/${css}">`).join('')
   +'<section id="tab-builds"></section><script type="module">import {mountBuilds} from "/web/admin/pages/builds/builds.js";mountBuilds(document.querySelector("#tab-builds"));</script>');
 }
 try{
  const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('{}');}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const mobile of [false,true]){
  admin=true;reviewed=false;lost=false;writes=[];
  preflight={status:'conflicts',truncated:true,peers:[{job_id:'peer/unsafe',reason:'Conflicting edits',conflict_count:1,paths:['web/<script>.js'],paths_truncated:true}]};
  const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1280,height:900},isMobile:mobile,hasTouch:mobile});
  const page=await context.newPage();page.setDefaultTimeout(10000);const errors=[];page.on('pageerror',error=>errors.push(error.message));
  const open=async()=>{await page.goto('http://127.0.0.1:'+server.address().port+'/fixture?job_id=job-q1');await page.locator('#tab-builds .task-panel').waitFor();};
  const text=selector=>page.evaluate(wanted=>[...document.querySelectorAll(wanted)].map(node=>node.textContent).join('\n'),selector);
  await open();
  assert.match(await text('.tp-preflight'),/peer\/unsafe · Conflicting edits[\s\S]*Conflicting files: web\/<script>\.js \(more files omitted\)[\s\S]*Partial queue preview/);
  assert.equal(writes.length,0,'comparing writes nothing');
  preflight={status:'unavailable',peers:[]};await open();
  assert.match(await text('.tp-preflight'),/Source comparison unavailable; admission will check again\./);

  // Stop: the answer is lost, so the repeat must carry the same request.
  const stop=async()=>{
   if(!await page.locator('#tab-builds .task-panel [data-queue="do-stop"]').isVisible())await page.locator('#tab-builds .task-panel').getByText('Controls',{exact:true}).first().click();
   await page.locator('#tab-builds .task-panel [data-queue="do-stop"]').click();await page.locator('#tab-builds .task-panel [data-queue="yes"]').click();
  };
  const sent=async count=>{for(let i=0;i<200&&writes.length<count;i++)await page.waitForTimeout(25);assert.equal(writes.length,count);};
  lost=true;await stop();await sent(1);
  lost=false;await page.locator('#tab-builds .task-panel [data-queue="yes"]:enabled').click();await sent(2);
  assert.deepEqual(writes.map(write=>[write.path,write.token]),Array(2).fill(['/api/v3/admin/builds/job-q1/cancel','fixture-csrf']));
  assert.equal(writes[0].body,writes[1].body,'the same request');
  const asked=JSON.parse(writes[0].body);assert.match(asked.request_id,/^[0-9a-f-]{36}$/);assert.deepEqual(asked.expected_job_ids,['job-q1','job-q2']);

  // The reminder about kept work: refused for somebody who lost administrator access, else sent once; nothing is stopped or deleted.
  writes=[];
  const review=page.getByRole('button',{name:'Mark reviewed',includeHidden:true});
  await review.waitFor({state:'attached'});
  assert.equal(await page.getByText('Open originating conversation').count(),0,'no link without a session');
  admin=false;await review.evaluate(node=>node.click());
  await page.getByText('Administrator access required').first().waitFor({state:'attached'});
  assert.equal(writes.length,0);
  admin=true;await review.evaluate(node=>node.click());await review.waitFor({state:'detached'});
  assert.deepEqual(writes.map(write=>[write.path,write.token]),[['/api/v3/admin/builds/leftovers/'+KEPT+'/review','fixture-csrf']]);
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Builds page: stop keeps one request, retained work is reviewed once by an administrator, the queue comparison only reads; phone and desktop.');
}finally{await browser?.close();server.close();}
