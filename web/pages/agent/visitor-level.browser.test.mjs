// Browser fixture: the level picker of the three pages that set up a member level (Models, Abilities,
// the Chat designer's Content mode). While the agent takes no visitors, Visitor is greyed and pressing it
// (mouse, touch or keyboard) says why, with a link to the people page that asks about unsaved changes;
// while it takes visitors Visitor is picked as before; a private agent (the built-in Designer) gets its own reason. SHOTS=<folder> keeps pictures.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/config-controls/config-controls.css','components/config-rows/config-rows.css',
 'components/subpage-list/subpage-list.css','components/confirm-dialog/confirm-dialog.css','pages/agent/settings-look/settings-look.css','components/save-shelf/save-shelf.css','components/save-pill/save-pill.css'];
const types={'.css':'text/css','.json':'application/json','.js':'text/javascript'};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  if(u==='/config/web/chat-controls.json'){res.setHeader('content-type','application/json');res.end(JSON.stringify({default_setup:'standard',agent_setups:{},setups:{standard:{title:'Standard'}},
   controls:{chat:{input:{title:'Message field',fixed:true}},mine:{},replies:{},menu:{},swipe:{},launcher:{}}}));return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',types[path.extname(file)]||'application/octet-stream');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;

/** Mounts one of the real pages over stubbed answers; `visitors` is the agent's stored setting, `isPrivate`
 *  whether the app keeps it private and `unreadable` whether its identity cannot be read. */
async function mount({kind,visitors,isPrivate,unreadable}){
 const host=document.querySelector('#host'),clone=v=>structuredClone(v);
 const ladder={revision:1,order:['operator','member','visitor'],levels:{operator:{id:'operator',name:'Operator'},member:{id:'member',name:'Member'},visitor:{id:'visitor',name:'Visitor'}}};
 const identity={private:isPrivate,member_access:{visitor_access:visitors},capability_levels:ladder,execution_modes:[]};
 window.setVisitors=on=>{identity.member_access={...identity.member_access,visitor_access:on};};
 const roster={agent_id:'one',entry_ids:['m1'],roles:{standard:{entry_id:'m1'}},efforts:{},aliases:{},compaction:{}};
 const ability={id:'base',name:'Base',description:'Core tools',group:'core',group_name:'Core',visibility:'loaded',readiness:'ready',installed:true,declared:true,configured:true,default:'on',default_mode:'loaded',general_skills:[],selectable_skills:[],
  tools:[{name:'shell',description:'Run commands',policy:'allow',mode:'loaded',supported:true,default:'allow'}]};
 const abilities={authority:{can_manage:true},agent_id:'one',revision:1,permissions:{revision:1,ability_permissions:{},tool_permissions:{}},capability_levels:ladder,abilities:[ability],
  outside_agents:{enabled:true,addresses:{a2a:'https://x.test/a',mcp_agent:'https://x.test/m',mcp_tools:'https://x.test/t'},visitors:false,can_switch:true,administrator_tools:false}};
 const answers={
  '/models/agents/one/identity':()=>{if(unreadable)throw Error('refused');return identity;},'/agents/one/embed':()=>({config:{enabled:true}}),
  '/models/catalog':()=>({can_manage:true,caller_id:'u1',agent_owner_id:'u1',adoptions:{},catalog:{entries:{m1:{id:'m1',owner_id:'u1',connection_id:'c1',upstream_model:'m',display_name:'Fixture model',capabilities:['text'],allowed_agents:['one'],revision:1}},
   connections:{c1:{id:'c1',owner_id:'u1',transport:'deepseek',allowed_agents:['one'],revision:1,revoked:false}},agent_models:{one:roster},platform_sources:{}}}),
  '/models/agents/one/model-draft':()=>({revision:1,draft:null,published:{roster,compaction:{}},stale:false,problems:[],models:{m1:{name:'Fixture model',context_tokens:128000,limits:{}}},pending_keys:[],fixed_tokens:0,
   defaults:{trigger_percent:60,ceiling_tokens:128000,output_tokens:4096,tail_percent:15,tail_floor_tokens:8000,summary_tokens:4000,max_summary_tokens:16000,summary_reserve_tokens:16000,merge_percent:15,merge_floor_tokens:8000,min_fold_tokens:1000}}),
  '/models/providers':()=>({providers:[{provider:'deepseek',name:'DeepSeek',validated:true,efforts:[],models:[]}]}),'/models/connections/c1':()=>({connected:true}),
  '/models/me/catalog':()=>({entries:[],available_platform_models:[],selected_platform_ids:[],aliases:{},revision:1}),'/models/agents/one/credentials':()=>({credentials:[]}),'/models/bridge/clients':()=>({clients:[]}),
  '/agents/one/chat-config/model_levels':()=>({overlay:{},revision:0}),
  '/agents/one/abilities':()=>abilities,'/agents/one/abilities/effective':()=>abilities,'/agents/one/slots':()=>({slots:[]}),'/agents/one/tool-use':()=>({tools:[]}),
  '/agents/one/chat-config/web':()=>({overlay:{},revision:1,warnings:[],inherited:{components:{},styles:{}},effective:{components:{},styles:{}}}),
  '/agents/one/chat-config/controls':()=>({overlay:{},revision:0,effective:{setup:'standard',who:{}}}),
 };
 const request=async(url,method='GET')=>{const answer=answers[url.split('?')[0]];if(method!=='GET'||!answer)throw Object.assign(Error('Unstubbed '+method+' '+url),{status:404});return clone(answer());};
 if(kind==='Models'){const {mountSelectionTable}=await import('/web/pages/agent/model/page.js');await mountSelectionTable(host,{request,agentId:'one',onAssignment(){}});}
 if(kind==='Abilities'){const {renderAbilities}=await import('/web/pages/agent/abilities/page.js');await renderAbilities(host,request,{agentId:'one'});}
 if(kind==='Chat designer'){
  const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js'),{renderChatDesigner}=await import('/web/pages/agent/identity/chat-designer/designer.js');
  const register=createSubpageList(host,{label:'Identity settings',categories:[{id:'chat-designer',hint:'Chat designer',icon:''}]});
  renderChatDesigner(register.stage,request,{agentId:'one',canManage:true,levels:ladder,identity:()=>unreadable?null:identity});register.present();register.open('chat-designer');
 }
}

const TEXT='Visitors can’t use this agent. To set up the Visitor level, change who can use this agent to Visitors.';
const PRIVATE='This agent is private: only people added to it can use it, so its Visitor level is not used.';
try{
 const title=JSON.parse(await fs.readFile(root+'/web/pages/agent/catalog.json','utf8')).pages.find(p=>p.id==='members').title;
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 // The pages do not depend on each other, so they are checked side by side.
 await Promise.all(['Models','Abilities','Chat designer'].map(async kind=>{
 for(const touch of [true,false])for(const access of ['Registered','Private','Visitors','Unreadable']){
  const visitors=access==='Visitors'||access==='Unreadable',text=access==='Private'?PRIVATE:TEXT;
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,reducedMotion:'reduce',viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const where=[kind,touch?'phone':'desktop',access].join(', ');
  try{
   await page.goto('http://127.0.0.1:'+server.address().port+'/');
   if(touch)await page.evaluate(()=>document.body.classList.add('light-mode'));
   await page.evaluate(mount,{kind,visitors:access==='Visitors',isPrivate:access==='Private',unreadable:access==='Unreadable'});
   if(kind==='Chat designer'){await page.locator('.cd-whole-modes [data-mode="content"]').click();await page.locator('.cd-spot').first().waitFor();await page.waitForTimeout(300);}
   // Models and Abilities pick the level in the save pill's menu, the Chat designer in the save shelf's dropdown.
   const pill=kind!=='Chat designer',picker=page.locator(pill?'.save-pill-level':'.save-shelf-level select'),list=page.locator(pill?'.popover.is-open .save-pill-levels':'.ctl-select-panel');
   const levels=()=>list.getByRole(pill?'menuitemradio':'option'),option=name=>list.getByRole(pill?'menuitemradio':'option',{name}),visitor=option('Visitor');
   const isAt=level=>page.waitForFunction(([pill,level])=>(pill?document.querySelector('.save-pill-level')?.textContent.trim().toLowerCase():document.querySelector('.save-shelf-level select')?.value)===level,[pill,level]);
   const why=page.getByRole('dialog',{name:'Visitor level'});
   const link=why.getByRole('link',{name:'Open '+title});
   // At its place on the screen: Playwright itself refuses to press a greyed option.
   const press=async target=>{await target.scrollIntoViewIfNeeded();const b=await target.boundingBox(),x=b.x+b.width/2,y=b.y+b.height/2;await (touch?page.touchscreen.tap(x,y):page.mouse.click(x,y));};
   const focused=()=>picker.evaluate(n=>n===document.activeElement);
   const closed=()=>why.waitFor({state:'detached'});
   const shot=name=>process.env.SHOTS?page.screenshot({path:path.join(process.env.SHOTS,where.replace(/\W+/g,'-').toLowerCase()+'-'+name+'.png')}):null;
   await picker.waitFor();
   await isAt('operator');

   // Pointer or touch.
   await press(picker);await list.waitFor();
   assert.deepEqual(await levels().allTextContents(),['Operator','Member','Visitor'],'Visitor stays listed');
   assert.equal(await visitor.getAttribute('aria-disabled'),visitors?null:'true');
   await shot('list');
   await press(visitor);
   if(visitors){
    await isAt('visitor');
    assert.equal(await why.count(),0,'nothing to explain');
    if(kind==='Abilities')await page.getByText('Editing level: Visitor').waitFor();
    if(kind==='Models')await page.locator('.model-level-host').waitFor();
   }else{
    await link.waitFor();
    assert.equal(await why.locator('p').textContent(),text);
    assert.equal(await link.getAttribute('href'),'#/agents/one/members');
    await isAt('operator');
    assert.equal(await list.count(),0);
    await page.waitForFunction(()=>document.activeElement?.matches('.save-shelf-refusal a'));
    const box=await why.boundingBox(),width=page.viewportSize().width;
    assert.ok(box.x>=0&&box.x+box.width<=width&&box.y>=0,'inside the window: '+JSON.stringify(box));
    assert.ok((await link.boundingBox()).height>=36,'tall enough to tap');
    await page.waitForTimeout(350);await shot('why');
    // Pressing the picker again, Escape, Tab and a press outside all close it; the picker has the focus.
    await press(picker);await closed();await list.waitFor();await page.keyboard.press('Escape');await list.waitFor({state:'detached'});
    assert.equal(await picker.isVisible(),true,'Escape closes the list, not the page it is on');

    // Keyboard: the arrows reach the greyed level and tell a screen reader; Enter says why.
    await picker.focus();await page.keyboard.press('Enter');await list.waitFor();
    await page.keyboard.press('ArrowDown');await page.keyboard.press('ArrowDown');
    assert.equal(await page.evaluate(()=>(document.getElementById(document.activeElement.getAttribute('aria-activedescendant'))||document.activeElement).textContent),'Visitor');
    await page.keyboard.press('Enter');await link.waitFor();
    assert.equal(await page.evaluate(()=>document.getElementById(document.querySelector('.popover').getAttribute('aria-describedby')).textContent),text);
    await page.waitForFunction(()=>document.activeElement?.matches('.save-shelf-refusal a'));
    await page.keyboard.press('Escape');await closed();assert.equal(await focused(),true,'Escape goes back to the picker');
    if(pill){for(const key of ['Enter','ArrowDown','ArrowDown','Enter'])await page.keyboard.press(key);}else await page.keyboard.press('v');
    await link.waitFor();await page.waitForFunction(()=>document.activeElement?.matches('.save-shelf-refusal a'));
    await page.keyboard.press('Tab');await closed();assert.equal(await focused(),true,'so does Tab');
    await isAt('operator');

    // The other levels work as before.
    await press(picker);await list.waitFor();await press(option('Member'));
    await isAt('member');
    if(kind==='Abilities'){
     await page.getByText('Editing level: Member').waitFor();
     // Unsaved changes: the link asks first.
     await page.locator('.oa-card input.conn-toggle').first().evaluate(n=>n.click());
     await page.locator('.save-pill.has-changes').waitFor();
     const ask=page.getByRole('dialog',{name:'Leave with unsaved changes?'});
     await press(picker);await list.waitFor();await press(visitor);await link.waitFor();await page.waitForTimeout(350);await press(link);await ask.waitFor();await shot('unsaved');
     await press(ask.getByRole('button',{name:'Stay'}));await ask.waitFor({state:'detached'});
     assert.equal(await page.evaluate(()=>location.hash),'','Stay keeps the page');
     await press(link);await press(ask.getByRole('button',{name:'Leave'}));
    }else{await press(picker);await list.waitFor();await press(visitor);await link.waitFor();await page.waitForTimeout(350);await press(link);}
    await page.waitForFunction(()=>location.hash==='#/agents/one/members');await closed();
    if(kind==='Chat designer'){
     // The setting can change on the same page (Identity); the picker asks again when it is used.
     await page.evaluate(()=>{document.activeElement.blur();setVisitors(true);});
     await press(picker);assert.equal(await visitor.getAttribute('aria-disabled'),null);await press(visitor);
     await isAt('visitor');
    }
   }
   assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
   assert.deepEqual(errors,[]);
  }catch(error){error.message=where+': '+error.message+' '+errors.join('; ');throw error;}
  await context.close();
 }
 }));
 console.log('Level picker: Visitor greyed with its reason, or picked; Models, Abilities and Chat designer; pointer, touch and keyboard; phone and desktop.');
}finally{await browser?.close();server.close();}
