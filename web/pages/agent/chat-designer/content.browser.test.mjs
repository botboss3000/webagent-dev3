// Browser fixture: the Chat Designer's Content, with the app's own chat files and catalogue of controls
// (arrangement.fixture.json) behind a stubbed API. At desktop and phone width: a control added to the message box
// or the header leaves Chat options and the other way round, never twice; a lower level hides a button; a launcher
// corner chosen while the corners were off brings back no other; a controls preset asks first; Save sends the
// look and the levels in their own requests.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const {files,catalogue}=JSON.parse(await fs.readFile(new URL('./arrangement.fixture.json',import.meta.url),'utf8'));
const CSS=['shell/tokens.css','shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','components/config-rows/config-rows.css','chat/chat.css','chat/header/header.css','chat/composer/composer.css'];
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  const json=value=>{res.setHeader('content-type','application/json');res.end(JSON.stringify(value));};
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/config/ui/vibrate.json')return json({enabled:false});
  if(u==='/config/web/looks.json')return json({looks:[]});
  if(u==='/config/web/chat-controls.json')return json(catalogue);
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,reducedMotion:'reduce',viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async({files,catalogue})=>{
   const {renderChatDesigner}=await import('/web/pages/agent/chat-designer/designer.js');
   const {draftEffective,layOver}=await import('/web/components/appearance/appearance-model.js');
   const inherited={components:{},styles:{}};
   for(const file of files)for(const [name,keys] of Object.entries(file.components)){
    const pick=layer=>Object.fromEntries(keys.filter(key=>layer[key]!==undefined).map(key=>[key,layer[key]]));
    inherited.components[name]=Object.fromEntries(['common','desktop','mobile','widget'].map(layer=>[layer,layer==='common'?pick(file.common):layOver(pick(file.common),pick(file[layer]||{}))]));
   }
   // The corners start off as a whole, as an agent may have them.
   const merge=(t,p)=>{if(p===null||typeof p!=='object'||Array.isArray(p))return p;const out={...(t&&typeof t==='object'&&!Array.isArray(t)?t:{})};for(const [k,v] of Object.entries(p)){if(v===null)delete out[k];else out[k]=merge(out[k],v);}return out;};
   const web={revision:1,overlay:{'widget.launcher':{common:{launcher:{corner_buttons:{enabled:false}}}}}},levels={revision:1,overlay:{}};
   const stub=window.stub={web,levels,calls:[]};
   const webView=()=>structuredClone({overlay:web.overlay,revision:web.revision,warnings:[],inherited,effective:draftEffective(inherited,web.overlay)});
   const levelView=()=>({overlay:structuredClone(levels.overlay),revision:levels.revision,
    effective:{setup:levels.overlay.setup||catalogue.default_setup,who:levels.overlay.who||{}}});
   const request=async(url,method='GET',body)=>{
    await new Promise(r=>setTimeout(r,10));
    const [held,view]=url.endsWith('/chat-config/web')?[web,webView]:url.endsWith('/chat-config/controls')?[levels,levelView]:[];
    if(!held)throw Object.assign(Error('Unscoped route '+url),{status:404});
    if(method==='GET')return view();
    stub.calls.push({url,method,body:structuredClone(body)});
    if(body.expected_revision!==held.revision)throw Object.assign(Error('changed'),{status:409});
    held.overlay=merge(held.overlay,body.patch||body.overlay||{});held.revision++;
    return view();
   };
   const register={stage:document.querySelector('#host')};
   renderChatDesigner(register.stage,request,{agentId:'one',canManage:true});
  },{files,catalogue});
  const until=async(check,message)=>{const end=Date.now()+8000;let last;
   for(;;){try{last=await check();if(last)return last;}catch(error){last=error;}
    if(Date.now()>end)assert.fail(message+' never held: '+(last instanceof Error?last.message:JSON.stringify(last)));await new Promise(r=>setTimeout(r,25));}};
  const pop=page.locator('.cd-pop'),parts=page.locator('.cd-part-select');
  await page.waitForSelector('.cd-host .bubble-user',{timeout:15000});
  // A phone's closed sheet is one line: the save pill, here with its level, stands beside the heading.
  if(touch)await until(()=>page.evaluate(()=>{const at=selector=>document.querySelector(selector).getBoundingClientRect(),title=at('.cd-heading'),pill=at('.save-pill'),sheet=at('.cd-pop');
   return pill.width>40&&pill.top>=sheet.top&&pill.left>=title.left+1&&Math.abs(pill.top+pill.height/2-title.top-title.height/2)<2&&title.right<=pill.left+1;}),'the pill stands on the heading\u2019s line');
  const content=async title=>{
   if(await parts.inputValue()){await page.keyboard.press('Escape');await until(async()=>await parts.inputValue()==='','nothing is picked');}
   const value=title.includes('|')?title:await parts.locator('option',{hasText:title}).first().getAttribute('value');
   await parts.selectOption(value);await until(async()=>await pop.getAttribute('data-part')===value.split('|')[0],title+' is picked');
   if(touch&&await pop.getAttribute('data-snap')==='folded'){await pop.locator('.cd-grip').click();await until(async()=>await pop.getAttribute('data-snap')==='low','the options open');}
   const mode=pop.locator('.cd-mode[data-mode="content"]');if(await mode.getAttribute('aria-checked')!=='true')await mode.click();
   await pop.locator('.cd-layout-body').waitFor();};
  const add=id=>pop.locator(`.cd-addlist [data-control="${id}"]`);
  const placed=id=>pop.locator(`.cd-placed-row[data-control="${id}"]`);
  const press=locator=>locator.evaluate(b=>b.click());

  // The open session shelf: a plain row, one swiped aside, then plain rows, which carry on behind the third one's menu.
  const shelfTick=page.locator('.cd-screen-tick input[data-screen="sessions"]');
  await until(async()=>await shelfTick.isEnabled(),'the boxes can be ticked');await press(shelfTick);
  await page.locator('.cd-screen-menu').waitFor();
  // It slides in as the app's shelf does, and glows only once it is fully open.
  await press(shelfTick);await page.locator('.cd-screen').waitFor({state:'detached'});
  await page.emulateMedia({reducedMotion:'no-preference'});
  const motion=await page.evaluate(async()=>{
   const tick=document.querySelector('.cd-screen-tick input[data-screen="sessions"]'),seen=[],look=()=>{const panel=document.querySelector('.cd-screen [data-screen-body]'),clip=document.querySelector('.cd-clip');
    if(!panel)return seen.push({gone:true});const box=panel.getBoundingClientRect(),room=panel.parentElement.getBoundingClientRect();seen.push({off:box.right-room.right,glow:!clip.hidden&&!clip.querySelector('.is-out')});};
   const run=async ms=>{const end=performance.now()+ms;while(performance.now()<end){await new Promise(r=>requestAnimationFrame(r));look();}return seen.splice(0);};
   tick.click();const opened=await run(900);tick.click();const closed=await run(1100);return {opened,closed};});
  // The glow is timed, and a busy machine starts the slide late: it may come on over the slide's last, slow pixels.
  assert.ok(motion.opened.some(one=>one.off>20),'it slides in');assert.ok(motion.opened.every(one=>!one.glow||one.off<24),'no glow on the way');assert.ok(motion.opened.at(-1).glow&&motion.opened.at(-1).off<1);
  assert.ok(motion.closed.some(one=>one.off>20),'it slides out');assert.ok(motion.closed.every(one=>one.gone||!one.glow||one.off<24),'the glow went first');assert.ok(motion.closed.at(-1).gone);
  await page.emulateMedia({reducedMotion:'reduce'});
  await press(shelfTick);await page.locator('.cd-screen-menu').waitFor();await page.waitForTimeout(400);
  // The section view first, as the app opens it; its button and headings work and pick nothing.
  const shelfMode=page.locator('.cd-screen .chat-shelf-mode'),shelfHeads=page.locator('.cd-screen .chat-shelf-section-head'),pickedBefore=await page.locator('.cd-part-select').inputValue();
  assert.equal(await shelfHeads.count(),6);assert.deepEqual(await page.locator('.cd-screen .chat-shelf-swipe .btn-label').allTextContents(),['Settle','Archive','Rename']);
  const putAway=page.locator('.cd-screen .chat-shelf-section-rows[data-section="settled"]');
  await press(shelfHeads.nth(4));await putAway.waitFor();await press(shelfHeads.nth(4));await putAway.waitFor({state:'detached'});
  await press(shelfMode);assert.equal(await shelfHeads.count(),0);assert.equal(await page.locator('.cd-part-select').inputValue(),pickedBefore);
  const shelfRows=await page.locator('.cd-screen .chat-shelf-sections').evaluate(box0=>{const list=box0.parentElement,all=[...box0.children],menu=list.querySelector('.cd-screen-menu').getBoundingClientRect(),box=one=>one.getBoundingClientRect();
   return {kinds:all.slice(0,4).map(one=>one.classList[0]),even:all.slice(1).every((one,i)=>Math.abs(box(one).top-box(all[i]).bottom)<2),behind:all.slice(3).filter(one=>box(one).top<menu.bottom).length,past:box(all.at(-1)).bottom>menu.bottom,wide:list.scrollWidth<=list.clientWidth};});
  assert.deepEqual(shelfRows.kinds,['chat-shelf-row','chat-shelf-swipe','cd-screen-held','chat-shelf-row']);
  assert.ok(shelfRows.even&&shelfRows.past&&shelfRows.wide&&shelfRows.behind>=2,'rows stand behind the menu: '+JSON.stringify(shelfRows));
  // The view it opens in, and a view taken out: the button goes, and the last view stays.
  // A phone's sheet may be closed here, which hides them.
  const viewRow=name=>pop.locator('.cfr-row').filter({hasText:name}).first();
  await press(viewRow('Opens in').getByRole('radio',{name:'List',includeHidden:true}));await until(async()=>await shelfHeads.count()===0&&await shelfMode.count()===1,'the sample opens in the list');
  await press(viewRow('List view').locator('input'));await until(async()=>await shelfMode.count()===0&&await shelfHeads.count()===6,'only the sections');
  assert.ok(await viewRow('Section view').locator('input').isDisabled());
  await press(viewRow('List view').locator('input'));await until(async()=>await shelfMode.count()===1,'the button is back');
  await press(viewRow('Opens in').getByRole('radio',{name:'Sections',includeHidden:true}));await until(async()=>await shelfHeads.count()===6,'as the app has it');
  await press(page.locator('.cd-screen [data-screen-act="close"]'));await page.locator('.cd-screen').waitFor({state:'detached'});assert.equal(await shelfTick.isChecked(),false);

  // Chat options holds Tasks; the message box takes it over, and Chat options has it no more.
  await content('Chat Options');
  assert.equal(await placed('tasks').count(),1,'Tasks starts in Chat options');
  await content('Message Box');
  await page.locator('.cd-board .cd-cell[data-cell="bar:1:right"]').evaluate(cell=>cell.click());
  assert.equal(await add('tasks').getAttribute('title'),'Moves here from Chat Options');
  await press(add('tasks'));await until(()=>placed('tasks').count(),'Tasks sits in the message box');
  await content('Chat Options');
  assert.equal(await placed('tasks').count(),0,'a control sits in one place');
  // The header can hold Mode, and Chat options takes it back from there.
  await content('Header');
  await page.locator('.cd-board .cd-cell[data-cell="bar:1:left"]').evaluate(cell=>cell.click());
  await press(add('mode'));await until(()=>placed('mode').count(),'Mode sits in the header');
  await content('Chat Options');
  assert.equal(await add('mode').getAttribute('title'),'Moves here from the header');
  await press(add('mode'));await until(()=>placed('mode').count(),'Mode is back in Chat options');
  await content('Header');
  assert.equal(await page.locator('.cd-board .cd-chip[data-control="mode"]').count(),0,'and left the header');

  // The keyboard stays on the pressed button though the list is drawn anew.
  await content('Chat Options');
  const later=placed('mode').getByRole('button',{name:/earlier$/});
  await later.focus();await page.keyboard.press('Enter');
  await until(()=>page.evaluate(()=>/^Move Mode earlier$/.test(document.activeElement?.getAttribute('aria-label')||'')),'the focus stays on the button');

  // The corners were off as a whole: choosing one brings on that one alone.
  await page.locator('.cd-view',{hasText:'Widget'}).click();
  await content('launcher|');
  const corner=key=>pop.locator(`[data-place="launcher/${key}"] select`);
  assert.deepEqual(await Promise.all(['top_left','top_right','bottom_left','bottom_right'].map(key=>corner(key).inputValue())),['','','',''],'no corner button');
  await corner('top_left').selectOption('sessions');
  await until(async()=>await corner('top_left').inputValue()==='sessions','the corner holds Sessions');
  assert.deepEqual(await Promise.all(['top_right','bottom_left','bottom_right'].map(key=>corner(key).inputValue())),['','',''],'the other corners stay empty');

  // A lower level only shows or hides; Save sends the look and the levels apart.
  await page.locator('.save-pill-level').click();
  await page.locator('.save-pill-levels [role="menuitemradio"]').nth(1).click();
  await content('Chat Options');
  const line=pop.locator('.cd-layout-body [data-control="models"]');
  const toggle=line.locator('input[type="checkbox"],[role="switch"]').first();
  assert.equal(await pop.locator('.cd-addlist').count(),0,'nothing is placed at a lower level');
  const before=await page.evaluate(()=>stub.calls.length);
  await toggle.evaluate(b=>b.click());
  await page.locator('.save-pill-save').click();
  await until(()=>page.evaluate(n=>stub.calls.length>=n+2,before),'Save sends two requests');
  const sent=await page.evaluate(()=>stub.calls.map(call=>call.url.split('/').pop()).sort());
  assert.deepEqual(sent,['controls','web']);
  assert.ok(await page.evaluate(()=>'chat.models' in (stub.levels.overlay.who||{})),'the level choice is saved');

  // A preset replaces what was placed, so it asks first; refused, everything stays.
  const preset=page.locator('.cd-toolbar select').nth(1);
  assert.deepEqual(await preset.locator('option').allTextContents().then(all=>['Everything','Standard','Minimal'].every(title=>all.includes(title))),true,'the three presets');
  const chosen=await preset.inputValue();
  await preset.selectOption({label:'Minimal'});
  await page.getByRole('button',{name:'Cancel',exact:true}).click();
  await until(async()=>await preset.inputValue()===chosen,'refused, the preset stays');
  await preset.selectOption({label:'Minimal'});
  await page.getByRole('button',{name:'Use preset',exact:true}).click();
  await until(()=>preset.locator('option:checked').textContent().then(text=>text==='Minimal'),'the preset is used');

  assert.deepEqual(errors,[]);
  await context.close();
 }
 console.log('content browser test passed');
}finally{await browser?.close();server.close();}
