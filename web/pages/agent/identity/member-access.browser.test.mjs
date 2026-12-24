// Member access tells owners what happens at the agent's people-at-once limit (visitors wait in
// line, never refused) and shows its new-guests limit with the plan ceiling and own number, the
// last day's count, messages per visitor, guest chat retention and the busy message visitors see,
// readable at phone and desktop widths.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/components/subpage-list/subpage-list.css"><link rel="stylesheet" href="/web/pages/agent/agents.css"><link rel="stylesheet" href="/web/pages/agent/identity/identity.css"><link rel="stylesheet" href="/web/shared-assets/shell/app.css"><link rel="stylesheet" href="/web/components/option-list/option-list.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/model-analytics.css"><link rel="stylesheet" href="/web/components/models/save-indicator.css"><link rel="stylesheet" href="/web/pages/agent/abilities/ability-table.css"><link rel="stylesheet" href="/web/chat/core/confirm-panel.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/models/reference.css"><main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":true,"duration_ms":17}');return;}
  const file=u.startsWith('/shared/')?path.resolve(root,u.slice(8)):path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {renderIdentity}=await import('/web/pages/agent/identity/page.js');
   const agent={name:'Fixture',description:'',revision:3,can_manage:true,owner_limits:{agent_users_at_once:3,agent_users:50,visitor_daily_turns:30,guest_retention_days:365},new_guests:{per_day:10,plan_limit:10,own_limit:25,last_24_hours:4,retention_days:365,archive_days:365},member_access:{visitor_access:false,app_login_members:true,conversation_privacy:'operator_reviewable'},capability_levels:{revision:0,order:['operator','member','visitor'],levels:Object.fromEntries([['operator','Operator'],['member','Member'],['visitor','Visitor']].map(([id,name])=>[id,{id,name,revision:1,...(id==='visitor'?{daily_turns:50}:{}),ability_permissions:{},tool_permissions:{},ability_exposure:{},tool_exposure:{},skill_exposure:{}}]))},default_execution_mode:'ask',execution_modes:[{id:'ask',label:'Ask',description:'Ask first',prompt:'Ask prompt',builtin:true},{id:'auto',label:'Auto',description:'Act',prompt:'Auto prompt',builtin:true}],shared_chat:{shareable:false,admin_view:false,admin_join:false,help:false,initial_active:true},manager_incoming_message:{enabled:false,criteria:''},message_visibility:{mode:'manual'},closing_message:{notification_guidance:'Saved closing'},closing_protocol:{flags:['complete'],notification_target_words:5},voice_output:{enabled:false,voice:'af_heart'},voice_catalog:[{id:'af_heart',name:'Heart',group:'English'}]};
   const widget={revision:5,config:{enabled:false,guest_access:false,allowed_origins:[]}};
   const request=async(url,method='GET')=>{
    if(method!=='GET')throw Error('No writes in this test');
    if(url==='/agents/one/embed')return structuredClone(widget);
    if(url==='/models/agents/one/identity')return structuredClone(agent);
    throw Error('Unscoped route '+url);
   };
   await renderIdentity(document.querySelector('#host'),request,{agentId:'one'});
  });
  await page.locator('.spl-row',{hasText:'Member access'}).first().click();
  await page.waitForFunction(()=>{const detail=document.querySelector('.spl-detail');return detail&&!detail.hidden;});
  const detail=page.locator('.spl-detail');
  const text=await detail.innerText();
  assert.match(text,/People at once: when this many people have replies going, anyone else waits in line/);
  assert.match(text,/feel it as a delayed reply/);
  assert.match(text,/Higher plans allow more people at once/);
  assert.match(text,/New guests per day: 10 \(the lower of the owner's plan \(10\) and this agent's own number \(25\)\)\./);
  assert.match(text,/New guests in the last 24 hours: 4\./);
  assert.match(text,/Messages per visitor per 24 hours: 30 \(the Visitor level below, capped by the owner's plan at 30\)\./);
  assert.match(text,/Guest chats are kept 365 days after their last use \(the owner's plan\), then kept for the owner 365 more days in the Guest archive, then deleted\./);
  assert.match(text,/This agent is busy, try later/);
  assert.equal(await page.getByLabel('People at once',{exact:true}).getAttribute('placeholder'),'Plan limit: 3');
  // Nothing spills sideways: the page never scrolls horizontally and the new text stays on screen.
  const fits=await page.evaluate(()=>{const note=document.querySelector('.member-new-guests').getBoundingClientRect();
   return document.documentElement.scrollWidth<=innerWidth&&note.left>=0&&note.right<=innerWidth;});
  assert.equal(fits,true,'Member access overflows at '+(touch?'phone':'desktop')+' width');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
