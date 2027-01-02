// Browser fixture: the Embedding Options page (page.js, widget-layout.js) on stubbed answers. The website
// card's switch shows or hides the rest; only the chosen layout's settings show; their values and units; edits wait for the one save pill,
// which refuses an impossible size, writes only what changed on the look's latest revision and saves the
// websites and page triggers in the same press. Phone (light) and desktop (dark), no sideways scroll.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/card/card.css','components/grid/grid.css','components/list/list.css','components/button/button.css',
 'components/config-controls/config-controls.css','components/config-rows/config-rows.css','components/models/save-indicator.css','components/save-pill/save-pill.css',
 'pages/shared/agents.css','pages/shared/settings-look/settings-look.css','pages/shared/settings-look/records.css','pages/agent/embedding/embedding.css'];
const WIDGET={layout:'floating',panel:{side:'right',width:400,width_unit:'px',make_room:'push',start_open:false},window:{width:440,width_unit:'px',height:620,height_unit:'px',resizable:true}};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const where=touch?'phone':'desktop';
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async({widget,light})=>{
   document.body.classList.toggle('light-mode',light);
   const {renderEmbedding}=await import('/web/pages/agent/embedding/page.js');
   const {layOver,mergePatch}=await import('/web/components/appearance/appearance-model.js');
   const base={'widget.layout':{layout:widget.layout,panel:widget.panel},'widget.window':{window:widget.window}};
   const stub=window.stub={overlay:{},revision:7,patches:[],embed:{revision:1,config:{enabled:false,allowed_origins:['https://example.com']},widget_plan:{plan:'trial',state:'not_started',days:14}},
    triggers:{revision:1,rules:[]},puts:[]};
   const view=()=>structuredClone({overlay:stub.overlay,revision:stub.revision,
    effective:{components:Object.fromEntries(Object.entries(base).map(([name,tree])=>[name,{widget:layOver(tree,stub.overlay[name]?.widget)}]))}});
   const request=async(url,method='GET',body)=>{
    if(url==='/agents/one/embed'){if(method==='PUT'){if(body.expected_revision!==stub.embed.revision)throw Object.assign(Error('changed'),{status:409});stub.puts.push({url,body:structuredClone(body)});stub.embed={...stub.embed,revision:stub.embed.revision+1,config:structuredClone(body.config)};}return structuredClone(stub.embed);}
    if(url==='/agents/one/embed/triggers'){if(method==='PUT'){stub.puts.push({url,body:structuredClone(body)});stub.triggers={revision:stub.triggers.revision+1,rules:body.rules};}return structuredClone(stub.triggers);}
    if(url==='/agents/one/client-pass')return {accounts:'app',own_possible:false};
    if(url!=='/agents/one/chat-config/web')throw Error('Unscoped route '+url);
    if(method==='GET')return view();
    if(body.expected_revision!==stub.revision)throw Object.assign(Error('changed'),{status:409});
    stub.patches.push(structuredClone(body.patch));stub.overlay=mergePatch(stub.overlay,body.patch);stub.revision++;return view();
   };
   await renderEmbedding(document.querySelector('#host'),request,{agentId:'one'});
  },{widget:WIDGET,light:touch});
  const card=title=>page.locator('section.card').filter({has:page.locator(`.card-title:text-is("${title}")`)});
  const fits=async()=>assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,where+': no sideways scroll');
  const layout=card('Layout & Size');
  const field=name=>layout.getByRole('spinbutton',{name,exact:true});
  const save=()=>page.locator('.save-pill-save').click();
  await layout.getByText('Floating window',{exact:true}).waitFor({state:'attached'});
  assert.equal(await page.locator('.look-title').textContent(),'Embedding Options');
  await card('Your Website').getByText('Trial: 14 days for all of the owner’s agents, starting when this is first turned on.').waitFor();
  // Off: only the switch shows.
  for(const title of ['Code For Your Website','Layout & Size','Page Triggers'])assert.equal(await card(title).isVisible(),false,title+' hidden while off');
  await card('Your Website').getByRole('switch',{name:'Show the chat on websites'}).or(card('Your Website').getByRole('checkbox',{name:'Show the chat on websites'})).first().press('Space');
  await card('Code For Your Website').waitFor();
  assert.match(await card('Code For Your Website').locator('.embed-tag').textContent(),/data-agent="one"/);
  assert.equal(await page.evaluate(()=>stub.puts.length),0,'nothing sent before Save');
  // Layout values as the look has them; a unit choice starts from a sensible share.
  assert.deepEqual([await field('Window width').inputValue(),await field('Window height').inputValue()],['440','620']);
  // Only the chosen layout's settings show; a refused size goes back to its last good one when its layout is left.
  const shown=async(panel)=>{for(const title of ['Panel width','Panel side','When the panel opens','Panel starts open'])assert.equal(await layout.getByText(title,{exact:true}).isVisible(),panel,title);
   for(const title of ['Window width','Window height'])assert.equal(await layout.getByText(title,{exact:true}).isVisible(),!panel,title);
   assert.equal(await layout.getByText('Visitors can resize',{exact:true}).isVisible(),true);};
  await shown(false);
  await field('Window height').fill('700');await field('Window height').blur();
  await field('Window width').fill('100');await field('Window width').blur();
  await layout.getByRole('radio',{name:/Side panel/}).check();
  await shown(true);
  await layout.getByRole('radio',{name:/Floating window/}).check();
  assert.deepEqual([await field('Window width').inputValue(),await field('Window height').inputValue()],['440','700']);
  await layout.getByRole('radio',{name:/Side panel/}).check();
  assert.equal(await field('Panel width').inputValue(),'400');
  // A number shows its commas while it is typed, with the caret kept at its digit, and its arrows still work.
  await field('Panel width').fill('');await field('Panel width').pressSequentially('1500');
  assert.equal(await field('Panel width').inputValue(),'1,500');
  await field('Panel width').press('ArrowUp');assert.equal(await field('Panel width').inputValue(),'1,501');
  await field('Panel width').press('End');await field('Panel width').press('Backspace');assert.equal(await field('Panel width').inputValue(),'150');
  await field('Panel width').fill('1200');await field('Panel width').blur();
  assert.equal(await field('Panel width').inputValue(),'1,200');assert.equal(await field('Panel width').getAttribute('aria-invalid'),null);
  await field('Panel width').fill('400');await field('Panel width').blur();
  await layout.getByRole('combobox',{name:'Panel width unit',exact:true}).selectOption('%');
  assert.equal(await field('Panel width').inputValue(),'30');
  await field('Panel width').fill('250');await field('Panel width').blur();
  assert.equal(await card('Sign-in From Your Website').isVisible(),false,'nothing to set up with the accounts of the app');
  await save();
  await page.getByText('Panel width must be 10 to 100%.').first().waitFor();
  assert.equal(await page.evaluate(()=>stub.patches.length+stub.puts.length),0,'an impossible size is not sent');
  await field('Panel width').fill('35');await field('Panel width').blur();
  await card('Page Triggers').getByRole('textbox',{name:'Rules'}).fill('[{"event":"cart"}]');
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'embedding-'+where+'.png'),fullPage:true});
  // Another part of the look was saved meanwhile: the layout still saves, on the latest revision.
  await page.evaluate(()=>{stub.overlay={'widget.window':{widget:{window:{radius:9}}}};stub.revision++;});
  await save();
  await page.waitForFunction(()=>stub.patches.length===1&&stub.puts.length===2);
  assert.deepEqual(await page.evaluate(()=>stub.patches[0]),{'widget.layout':{widget:{layout:'panel',panel:{width:35,width_unit:'%'}}},'widget.window':{widget:{window:{height:700,height_unit:'px'}}}},'only what changed');
  const puts=await page.evaluate(()=>stub.puts);
  assert.equal(puts[0].body.config.enabled,true);
  assert.deepEqual(puts[0].body.config.allowed_origins,['https://example.com']);
  assert.deepEqual(puts[1].body.rules,[{event:'cart'}]);
  await page.locator('.save-pill.has-changes').waitFor({state:'detached'});
  // A guest limit saved on Members meanwhile: the conflict, then a second Save keeps it beside the edited websites.
  await page.evaluate(()=>{stub.embed={...stub.embed,revision:stub.embed.revision+1,config:{...stub.embed.config,new_guests_per_day:5}};});
  // One field for each address; filling the last makes the next, and a typed address is completed when its field is left.
  const group=name=>card('Your Website').getByRole('group',{name});
  const fill=async(name,...texts)=>{for(const [i,text] of texts.entries())await group(name).getByRole('textbox').nth(i).fill(text);
   while(await group(name).getByRole('textbox').count()>texts.length+1)await group(name).getByRole('button',{name:'Remove this address'}).last().click();
   await page.evaluate(()=>document.activeElement.blur());};
  await fill('Allowed websites','https://example.com','google.com','dev.webagent.live','nonsense');
  assert.deepEqual(await group('Allowed websites').getByRole('textbox').evaluateAll(all=>all.map(one=>one.value)),['https://example.com','https://www.google.com','https://dev.webagent.live','nonsense','']);
  assert.equal(await group('Allowed websites').getByRole('textbox').last().getAttribute('placeholder'),'Enter url');
  assert.equal(await group('Allowed websites').getByRole('button',{name:'Remove this address'}).count(),4,'the empty field has no remove button');
  await page.getByText('“nonsense” is not a web address, so it isn’t saved.').waitFor();
  // Switched off, the hidden address holds nothing back; a reset clears it, though it was never part of the draft.
  const on=card('Your Website').getByRole('switch',{name:'Show the chat on websites'}).or(card('Your Website').getByRole('checkbox',{name:'Show the chat on websites'})).first();
  const blocked=want=>page.waitForFunction(want=>document.querySelector('.save-pill').classList.contains('is-blocked')===want,want);
  await blocked(true);await on.press('Space');await blocked(false);await on.press('Space');await blocked(true);
  assert.deepEqual(await page.evaluate(async()=>{
   const {createRowDraft}=await import('/web/pages/shared/settings-look/row-draft.js'),{createAddressRow}=await import('/web/components/config-rows/config-rows.js');
   const list=document.body.appendChild(document.createElement('div')),draft=createRowDraft({sites:'https://a.example'});
   draft.add(createAddressRow,list,'sites',{title:'Sites'});
   const last=[...list.querySelectorAll('input')].at(-1);last.focus();last.value='nonsense';last.dispatchEvent(new Event('input',{bubbles:true}));last.blur();
   const before=draft.refused().length;draft.reset();
   const out=[before,draft.refused().length,[...list.querySelectorAll('input')].map(one=>one.value).filter(Boolean)];list.remove();return out;
  }),[1,0,['https://a.example']]);
  await fill('Allowed websites','https://example.com','https://shop.example');
  let listOpen=false;
  for(const [text,why] of [['https://shop.example.evil.test/','The return page https://shop.example.evil.test is not on an allowed website.'],['https://shop.example/#a','The return page https://shop.example/#a can’t contain #.'],['https://shop.example/a https://shop.example/b','https://shop.example has more than one return page.']]){
   await fill('Return pages',...text.split(' '));
   // The reason stands in the pill's list, which the first refusal opens; the list of the last Save may still be closing.
   if(!listOpen){await page.locator('.save-pill-popover').waitFor({state:'detached'});await page.locator('.save-pill-more').click();listOpen=true;}
   await page.getByText(why).first().waitFor();
  }
  assert.equal(await page.evaluate(()=>stub.puts.length),2,'a refused return page is not sent');
  await fill('Return pages','https://shop.example/help');
  await fits();
  if(process.env.SHOTS)await page.screenshot({path:path.join(process.env.SHOTS,'embedding-return-'+where+'.png')});
  await save();
  await page.getByText(/changed elsewhere meanwhile/).first().waitFor();
  await save();
  await page.waitForFunction(()=>stub.puts.length===3);
  const kept=(await page.evaluate(()=>stub.puts))[2].body.config;
  assert.equal(kept.new_guests_per_day,5,'the guest limit saved elsewhere is kept');
  assert.deepEqual(kept.allowed_origins,['https://example.com','https://shop.example']);
  assert.deepEqual(kept.return_pages,['https://shop.example/help']);
  assert.deepEqual(errors,[],where);
  await context.close();
 }
 console.log('Embedding Options: switch shows the rest, layout values and units, refused size, one Save for website, layout and triggers, a conflict keeps settings saved elsewhere, phone and desktop.');
}finally{await browser?.close();server.close();}
