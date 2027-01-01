// Browser fixture: the shared confirm dialog and callers whose old browser popup blocked the page:
// the save pill's "leave?" question, a member level select and a member's Block button.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/button/button.css','components/confirm-dialog/confirm-dialog.css','pages/shared/agents.css','pages/shared/settings-look/settings-look.css','components/config-rows/config-rows.css','shared-assets/shell/app.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<body><main id="host" style="padding:12px"></main></body>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true])for(const light of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:360,height:740}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  // A browser popup would be a caller that was missed.
  page.on('dialog',d=>{errors.push('browser popup: '+d.message());void d.dismiss();});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(on=>document.body.classList.toggle('light-mode',on),light);
  const dialog=page.getByRole('dialog'),press=name=>dialog.getByRole('button',{name,exact:true}).click();
  const gone=()=>page.locator('.confirm-dialog').waitFor({state:'detached'});

  // The component: paragraphs, a red approving button, focus on Cancel, inside the screen.
  await page.evaluate(async()=>{
   const {confirmDialog}=await import('/web/components/confirm-dialog/confirm-dialog.js');
   window.outside=0;
   document.addEventListener('pointerdown',()=>{window.outside++;},true);
   document.addEventListener('keydown',event=>{if(event.key==='Escape')window.outside++;},true);
   window.ask=()=>{window.answer=undefined;void confirmDialog({title:'Delete '+'long-name-'.repeat(12)+'?',text:'First.\n\nSecond.',approveLabel:'Delete',danger:true}).then(value=>{window.answer=value;});};
   window.ask();
  });
  assert.deepEqual(await dialog.locator('p').allTextContents(),['First.','Second.']);
  assert.equal(await page.evaluate(()=>document.activeElement.textContent),'Cancel');
  assert.equal(await dialog.getByRole('button',{name:'Delete'}).evaluate(b=>b.classList.contains('btn-danger')),true);
  const box=await dialog.evaluate(d=>{const r=d.getBoundingClientRect();return {fits:r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight,spill:d.scrollWidth>d.clientWidth};});
  assert.deepEqual(box,{fits:true,spill:false});
  await press('Cancel');await gone();assert.equal(await page.evaluate(()=>answer),false);
  await page.evaluate(()=>ask());await page.keyboard.press('Escape');await gone();assert.equal(await page.evaluate(()=>answer),false);
  await page.evaluate(()=>{history.pushState({},'');history.back();ask();});await page.waitForTimeout(150);
  assert.equal(await dialog.isVisible(),true,'a menu dropping its history entry leaves the question open');
  await page.evaluate(()=>{location.hash='#/moved';});await gone();assert.equal(await page.evaluate(()=>answer),false,'a page change answers no');
  await page.evaluate(()=>{location.hash='';});
  await page.evaluate(()=>ask());await press('Delete');await gone();assert.equal(await page.evaluate(()=>answer),true);
  await page.evaluate(async()=>{const {confirmDialog}=await import('/web/components/confirm-dialog/confirm-dialog.js');void confirmDialog({title:'Read this',approveLabel:'OK',cancelLabel:null});});
  assert.deepEqual(await dialog.getByRole('button').allTextContents(),['OK'],'a message has one button');await press('OK');await gone();
  await page.evaluate(async()=>{const {confirmDialog}=await import('/web/components/confirm-dialog/confirm-dialog.js');window.answer=undefined;window.late=new AbortController();void confirmDialog({title:'Quick?',signal:late.signal}).then(value=>{window.answer=value;});late.abort();});
  await gone();assert.equal(await page.evaluate(()=>answer),false,'an aborted question is refused');
  assert.equal(await page.evaluate(()=>outside),0,'menus behind the dialog see no outside press or Escape');
  await page.keyboard.press('Escape');assert.equal(await page.evaluate(()=>outside),1,'and hear them again afterwards');

  // The text question: nothing to approve while empty, Enter approves, Escape refuses.
  await page.evaluate(async()=>{const {promptDialog}=await import('/web/components/confirm-dialog/confirm-dialog.js');
   window.askText=value=>{window.answer=undefined;void promptDialog({title:'Rename it',label:'New name',value,approveLabel:'Rename'}).then(text=>{window.answer=text;});};askText('old');});
  const field=page.getByLabel('New name');
  assert.deepEqual(await field.evaluate(n=>[document.activeElement===n,n.value.slice(n.selectionStart,n.selectionEnd)]),[true,'old']);
  await field.fill('  ');assert.equal(await dialog.getByRole('button',{name:'Rename'}).isDisabled(),true);
  await page.keyboard.press('Enter');assert.equal(await dialog.isVisible(),true);
  await field.fill(' new ');await page.keyboard.press('Enter');await gone();assert.equal(await page.evaluate(()=>answer),'new');
  await page.evaluate(()=>askText('old'));await page.keyboard.press('Escape');await gone();assert.equal(await page.evaluate(()=>answer),null);
  // A secret is hidden while it is typed.
  await page.evaluate(async()=>{const {promptDialog}=await import('/web/components/confirm-dialog/confirm-dialog.js');window.answer=undefined;void promptDialog({title:'Rotate it',label:'Secret',type:'password',approveLabel:'Rotate'}).then(text=>{window.answer=text;});});
  assert.equal(await page.getByLabel('Secret').getAttribute('type'),'password');
  await page.getByLabel('Secret').fill('typed');await dialog.getByRole('button',{name:'Rotate'}).click();await gone();assert.equal(await page.evaluate(()=>answer),'typed');

  // The save pill: a link waits for the answer, then opens once.
  await page.evaluate(async()=>{
   const {mountSavePill}=await import('/web/components/save-pill/save-pill.js');
   const host=document.querySelector('#host');host.innerHTML='<a href="#/other"><span>Other page</span></a><div></div>';
   window.clicks=0;host.querySelector('a').addEventListener('click',()=>{window.clicks++;});
   mountSavePill(host.lastElementChild,{onSave:async()=>{},onReset:async()=>{}}).set({changes:[{label:'Name',undo:async()=>{}}]});
  });
  for(const stay of [()=>press('Stay'),()=>page.keyboard.press('Escape')]){
   await page.getByText('Other page').click();await dialog.waitFor();await stay();await gone();
   assert.deepEqual(await page.evaluate(()=>[location.hash,clicks]),['',0],'staying keeps the page');
  }
  await page.getByText('Other page').click();await press('Leave');await page.waitForFunction(()=>location.hash==='#/other');
  assert.equal(await page.evaluate(()=>clicks),1);

  // Members: a refused Operator appointment puts the level back; an approved one is sent, and so is Block.
  await page.evaluate(async()=>{
   const {renderMembers}=await import('/web/pages/agent/members/page.js');
   const levels={order:['operator','member'],levels:{operator:{name:'Operator'},member:{name:'Member'}}};
   window.sent=[];
   const request=async(url,method='GET',body)=>{
    if(method==='PUT'){sent.push(body);return {};}
    if(url.endsWith('/identity'))return {revision:1,private:false,can_manage:true,member_access:{visitor_access:false,conversation_privacy:'private'},capability_levels:{order:['operator','member'],levels:{operator:{name:'Operator'},member:{name:'Member'}}}};
    if(url.endsWith('/members'))return {capability_levels:levels,owner_id:'owner',members:[{user_id:'ann',username:'ann',capability_level_id:'member',relationship:'caller',access_origin:'assigned',revision:4}]};
    if(url.endsWith('/embed'))return {revision:1,config:{enabled:false,allowed_origins:[]}};
    return {requests:[],chats:[],next:null,actions:[]};
   };
   await renderMembers(document.querySelector('#host'),request,{agentId:'one'});
  });
  // The People card: ann's row opens to her Level select and her Block button.
  const people=page.locator('section.card').filter({has:page.getByRole('heading',{name:'People',exact:true})});
  await people.getByRole('button',{name:/^ann/}).click();
  const level=people.getByRole('table').getByLabel('Level'),block=people.getByRole('button',{name:'Block',exact:true});
  await level.selectOption('operator');await press('Cancel');await gone();
  assert.equal(await level.inputValue(),'member','Cancel puts the level back');
  await level.selectOption('operator');await press('Appoint');await page.waitForFunction(()=>sent.length===1);
  await block.click();await page.keyboard.press('Escape');await gone();
  await block.click();await dialog.getByRole('button',{name:'Block'}).click();await page.waitForFunction(()=>sent.length===2);
  assert.deepEqual(await page.evaluate(()=>sent),[{user_id:'ann',level_id:'operator',blocked:false,expected_revision:4},{user_id:'ann',level_id:null,blocked:true,expected_revision:4}]);
  assert.deepEqual(errors,[]);await context.close();
 }
 console.log('Confirm dialog: Cancel, Escape, page change and approve; save pill links; member levels and Block; phone and desktop, dark and light.');
}finally{await browser?.close();server.close();}
