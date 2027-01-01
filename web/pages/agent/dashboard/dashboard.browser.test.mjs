// Browser fixture: the Dashboard (page.js, profile.js, lifecycle.js) on stubbed answers. For the owner:
// the profile card with its editor (edits wait for the save pill, a bad email blocks Save, Save sends
// only the changed fields), Archive and Delete, and the figures: notices, the plan's shared limits,
// usage and people. For a member: the reader card only, without figures or errors. Phone (light) and desktop (dark).
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/card/card.css','components/grid/grid.css','components/list/list.css','components/button/button.css',
 'components/config-controls/config-controls.css','components/config-rows/config-rows.css','components/save-pill/save-pill.css','components/plan-panel/plan-panel.css','components/popover/popover.css',
 'components/confirm-dialog/confirm-dialog.css','pages/shared/agents.css','pages/shared/settings-look/settings-look.css','pages/agent/dashboard/dashboard.css','pages/agent/dashboard/profile.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':file.endsWith('.svg')?'image/svg+xml':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;

async function mount({manage,archived=false,id='a1'}){
 const {renderDashboard}=await import('/web/pages/agent/dashboard/page.js');
 const NOW=Math.floor(Date.now()/1000),DAY=86400;
 const identity={revision:4,can_manage:manage,name:'Basil',description:'Helps with orders.',short_name:'basil-bcdfgh',admin_contact_email:'',avatar_color:'#3B82F6',avatar_image:''};
 window.fixture={identity,puts:[]};
 const owner={viewer_is_owner:true,plan:{name:'Plus'},notices:[{message:'New guests per day reached its limit.',severity:'warning'}],resets:{day:NOW+DAY,month:NOW+9*DAY},
  usage:{today:[{model:'Fixture one',calls:3,input_tokens:1200,output_tokens:300,cost_micros:12000}],month:[]},
  shared:{runs_at_once:{used:1,limit:4},compute_seconds_today:{used:600,limit:3600},storage_bytes:null,agents_owned:{used:2,limit:10},automations_per_person:null},
  users:{last_30_days:{used:12,limit:50},at_once:{used:0,limit:5},levels:[{name:'Operator',operator:true,users:1},{name:'Member',users:11,daily_turns:20}]}};
 // As the server answers a member: 403 on the managers' identity route and on the figures.
 const refused=()=>Object.assign(Error('Forbidden'),{status:403});
 const request=async(url,method='GET',body)=>{
  if(url==='/models/agents/'+id+'/identity'){if(!manage)throw refused();if(method==='PUT'){fixture.puts.push(structuredClone(body));if(body.name&&body.name!==identity.name)identity.short_name='ember-jkmnpq';Object.assign(identity,body,{revision:identity.revision+1});}return structuredClone(identity);}
  if(url==='/agents/'+id+'/dashboard'){if(!manage)throw refused();return structuredClone(owner);}
  if(url==='/billing')return {configured:false};
  const entry={id,name:'Basil',description:'Helps with orders.',avatar_color:'#3B82F6',avatar_image:'',is_owner:manage,can_manage:manage,status:archived?'archived':'active',revision:2};
  // An archived agent is only in the archived list.
  if(url==='/models/agents')return {agents:archived?[]:[entry]};
  if(url==='/models/agents?archived=true')return {agents:archived?[entry]:[]};
  if(url.startsWith('/models/agents?'))return {agents:[]};
  if(url.includes('/images'))return {images:[]};
  throw Error('Unscoped route '+method+' '+url);
 };
 await renderDashboard(document.querySelector('#host'),request,{agentId:id});
}

try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const where=touch?'phone':'desktop';
  const fits=async()=>assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,where+': no sideways scroll');
  const card=title=>page.locator('section.card').filter({has:page.locator(`.card-title:text-is("${title}")`)});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(light=>document.body.classList.toggle('light-mode',light),touch);

  // The owner.
  await page.evaluate(mount,{manage:true});
  await page.locator('.dash-status').getByText(/^Updated /).waitFor();
  assert.equal(await page.locator('.look-title').textContent(),'Dashboard');
  assert.deepEqual(await page.locator('.dash-page > .grid > .card > .card-title').allTextContents(),
   ['Limit notices today','Your plan, across all your agents','This agent today','This agent this month','People using this agent','Plan']);
  await card('This agent today').getByText('3 turns · $0.0120').waitFor();
  await card('People using this agent').getByText('12 of 50').waitFor();
  assert.equal(await card('People using this agent').getByRole('link',{name:'Members and access'}).getAttribute('href'),'#/agents/a1/members');
  const profile=page.locator('.profile-card');
  assert.equal(await profile.locator('[data-field="name"]').inputValue(),'Basil');
  await profile.locator('[data-lifecycle="archive"]').waitFor();
  await profile.locator('[data-lifecycle="delete"]').waitFor();
  // Edits wait; a bad email blocks Save; Save sends only what changed.
  await profile.locator('[data-field="description"]').fill('Helps with orders and returns.');
  await profile.locator('[data-field="admin_contact_email"]').fill('nobody');
  await page.locator('.save-pill.has-changes').waitFor();
  await page.waitForFunction(()=>document.querySelector('.save-pill-save')?.getAttribute('aria-disabled')==='true');
  assert.equal(await page.evaluate(()=>fixture.puts.length),0,'nothing sent with a problem');
  await profile.locator('[data-field="admin_contact_email"]').fill('');
  await page.waitForFunction(()=>document.querySelector('.save-pill-save')?.getAttribute('aria-disabled')==='false');
  await page.locator('.save-pill-save').click();
  await page.waitForFunction(()=>fixture.puts.length===1);
  const [sent]=await page.evaluate(()=>fixture.puts);
  assert.equal(sent.description,'Helps with orders and returns.');
  assert.equal('name' in sent,false,'only the changed field');
  await page.locator('.save-pill.has-changes').waitFor({state:'detached'});
  // The short name is made by the app: shown with Copy, not typed. Another name asks first, then shows the new one.
  const short=profile.locator('.profile-short-name');
  assert.equal(await short.textContent(),'basil-bcdfgh');
  assert.equal(await profile.locator('[data-field="short_name"]').count(),0);
  await profile.getByRole('button',{name:'Copy the short name'}).waitFor();
  await page.evaluate(()=>{fixture.told=[];window.addEventListener('v3:agent-identity-changed',event=>fixture.told.push(event.detail.agent.short_name));});
  await profile.locator('[data-field="name"]').fill('Ember');
  await page.locator('.save-pill-save').click();
  const ask=page.locator('.confirm-dialog');
  await ask.getByText(/every link with “basil-bcdfgh” stops working/).waitFor();
  await ask.getByRole('button',{name:'Cancel'}).click();
  await ask.waitFor({state:'detached'});
  assert.equal(await page.evaluate(()=>fixture.puts.length),1,'nothing renamed without a yes');
  await page.waitForFunction(()=>document.querySelector('.save-pill-save')?.getAttribute('aria-disabled')==='false');
  await page.locator('.save-pill-save').click();
  await ask.getByRole('button',{name:'Rename'}).click();
  await page.waitForFunction(()=>document.querySelector('.profile-short-name')?.textContent==='ember-jkmnpq');
  assert.deepEqual(await page.evaluate(()=>[fixture.puts[1].name,fixture.told]),['Ember',['ember-jkmnpq']]);
  await page.locator('.save-pill.has-changes').waitFor({state:'detached'});
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'dashboard-owner-'+where+'.png'),fullPage:true});
  // A refresh keeps the profile card and draws the figures again.
  await page.locator('.dash-status').getByRole('button',{name:'Refresh'}).click();
  await page.locator('.dash-status').getByText(/^Updated /).waitFor();
  assert.equal(await page.locator('.profile-card').count(),1);

  // The owner of an archived agent: the profile card still opens, from the archived list.
  await page.evaluate(()=>{document.querySelector('#host').replaceChildren();document.querySelectorAll('.save-pill').forEach(n=>n.remove());});
  await page.evaluate(mount,{manage:true,archived:true});
  await page.locator('.dash-status').getByText(/^Updated /).waitFor();
  assert.equal(await page.locator('.profile-card [data-field="name"]').inputValue(),'Basil');
  assert.equal(await page.getByText(/unavailable/).count(),0,'no error for an archived agent');

  // A build agent keeps its name and cannot be archived or deleted; the rest of its profile is still edited.
  await page.evaluate(()=>{document.querySelector('#host').replaceChildren();document.querySelectorAll('.save-pill').forEach(n=>n.remove());});
  await page.evaluate(mount,{manage:true,id:'build_auditor'});
  await page.locator('.dash-status').getByText(/^Updated /).waitFor();
  await page.locator('.profile-card').getByText('This agent keeps its name: builds refer to it.').waitFor();
  assert.equal(await page.locator('.profile-card [data-field="name"]').isDisabled(),true,'its name is locked');
  assert.equal(await page.locator('.profile-card [data-field="description"]').isDisabled(),false);
  assert.equal(await page.locator('.profile-card [data-lifecycle]').count(),0,'no archive or delete');
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'dashboard-build-agent-'+where+'.png')});

  // A member.
  await page.evaluate(()=>{document.querySelector('#host').replaceChildren();document.querySelectorAll('.save-pill').forEach(n=>n.remove());});
  await page.evaluate(mount,{manage:false});
  await page.locator('.profile-card .profile-name').waitFor();
  await page.waitForFunction(()=>document.querySelector('.dash-status')?.textContent==='');
  assert.equal(await page.locator('.dash-page > .grid > .card > .card-title').count(),0,'no figures for a member');
  assert.equal(await page.locator('.profile-card .profile-name').textContent(),'Basil');
  assert.equal(await page.locator('.profile-card .profile-description').textContent(),'Helps with orders.');
  assert.equal(await page.getByText(/unavailable/).count(),0,'no error for a member');
  assert.equal(await page.locator('.profile-card input').count(),0,'a member reads the profile');
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'dashboard-member-'+where+'.png'),fullPage:true});
  assert.deepEqual(errors,[],where);
  await context.close();
 }
 console.log('Dashboard: owner figures and profile editor with Save and problems, lifecycle buttons, refresh, member reader without figures or errors, phone and desktop.');
}finally{await browser?.close();server.close();}
