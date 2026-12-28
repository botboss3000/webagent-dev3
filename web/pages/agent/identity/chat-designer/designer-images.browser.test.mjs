// Browser fixture: Identity → Chat designer's background images, against a stubbed API, in Chromium at
// phone and desktop width. An image is uploaded or picked for one part, shows in the sample at once and
// saves as a link; the dark theme can have its own; a photo is shrunk before it is sent; an image
// nothing shows can be deleted; the website launcher takes one too, and pictures of its own to be drawn from.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','shell/tokens.css','components/subpage-list/subpage-list.css','components/config-rows/config-rows.css','chat/chat.css','chat/header/header.css','chat/composer/composer.css'];
const PICTURE=n=>'/chat-images/one/'+String(n).repeat(32)+'.svg';
const plain=v=>v!==null&&typeof v==='object'&&!Array.isArray(v);
const over=(base,next)=>{if(!plain(base)||!plain(next))return next===undefined?base:next;const out={...base};for(const [k,v] of Object.entries(next))out[k]=over(base[k],v);return out;};
const LAYERS=['common','desktop','mobile','widget'];
// Small copies of the chat files the images are set in: this check runs with web/ alone.
const files={
 'chat-messages.json':{components:{'bubble.user':['user'],'bubble.agent':['agent']},common:{user:{max_width_pct:80,surface:{fill:'tint',radius_px:18}},agent:{surface:{fill:null}}}},
 'chat-widget.json':{components:{'widget.window':['window'],'widget.launcher':['launcher']},common:{window:{width:440,height:620},launcher:{mode:'button',shape:'circle',position:'right',icon:'bot',image:null,art:[]}}},
 // What the message box by the click is built from.
 'chat-footer.json':{common:{idle:{rows:{1:{left:[],center:['input'],right:['send']}}},primary:{rows:{1:{left:[],center:['input'],right:[]},2:{left:[],center:[],right:['stop','send']}}},
  controls:{input:{label:'Message',rows:1,enter_behavior:'auto',padding_top_px:8,padding_right_px:12,padding_bottom_px:4,padding_left_px:12,primary:{min_lines:1,max_lines:6}},send:{},stop:{}}}},
};
const resolved=(name,layer)=>over(files[name].common||{},layer==='common'?undefined:files[name][layer]);
const inherited={};
for(const [name,doc] of Object.entries(files))for(const [component,keys] of Object.entries(doc.components||{}))
 inherited[component]=Object.fromEntries(LAYERS.map(layer=>[layer,Object.fromEntries(keys.map(key=>[key,resolved(name,layer)[key]]).filter(([,v])=>v!==undefined))]));
const json=(res,body)=>{res.setHeader('content-type','application/json');res.end(JSON.stringify(body));};
const server=http.createServer(async(req,res)=>{
 try{
  const url=new URL(req.url,'http://localhost'),u=url.pathname,name=u.split('/').pop();
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px"></main>');return;}
  if(u==='/inherited')return json(res,inherited);
  if(u==='/config/ui/vibrate.json')return json(res,{enabled:false});
  if(u==='/config/web/looks.json')return json(res,{looks:[]});
  if(u==='/config/web/chat-images.json')return json(res,{max_edge_px:64,webp_quality:0.8});
  if(u.startsWith('/config/web/chat/')&&files[name])return json(res,resolved(name,url.searchParams.get('profile')||'common'));
  if(u.startsWith('/chat-images/')){res.setHeader('content-type','image/svg+xml');res.end('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="teal"/></svg>');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  const body=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(body);
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 // The third pass is a member while the Designer is off: GET /designer says matcher but not available.
 for(const [touch,matcherOnly] of [[true,false],[false,false],[true,true]]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(30000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  if(matcherOnly)await page.addInitScript(()=>{window.MATCHER_ONLY=true;});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js');
   const {renderChatDesigner}=await import('/web/pages/agent/identity/chat-designer/designer.js');
   const {mergePatch,draftEffective}=await import('/web/components/appearance/appearance-model.js');
   const inherited={components:await (await fetch('/inherited')).json(),styles:{}};
   const kept=n=>({id:String(n).repeat(32),src:'/chat-images/one/'+String(n).repeat(32)+'.svg',in_use:false});
   const state={overlay:{},revision:2,calls:[],images:[kept(1)],uploads:[],asked:[],told:[]};
   window.stub=state;
   const view=()=>structuredClone({overlay:state.overlay,revision:state.revision,warnings:[],inherited,effective:draftEffective(inherited,state.overlay,inherited)});
   const request=async(url,method='GET',body)=>{
    await new Promise(r=>setTimeout(r,10));
    if(url==='/agents/one/chat-images'&&method==='GET')return {images:structuredClone(state.images)};
    if(url==='/agents/one/chat-images'){state.uploads.push(body);const saved=kept(state.uploads.length+1);state.images.unshift(saved);return structuredClone(saved);}
    if(url.startsWith('/agents/one/chat-images/')&&method==='DELETE'){state.images=state.images.filter(image=>!url.endsWith('/'+image.id));return {removed:true};}
    // The Designer: one hidden session per task; each message's run answers with the picture it kept.
    if(url==='/designer/sessions'){state.asked.push(body);return {id:'d'+state.asked.length};}
    let m=url.match(/^\/sessions\/(d\d+)\/messages$/);
    if(m){state.told.push(body.text);state.images.unshift(kept(9));return {run_id:'r'+state.told.length,message:{role:'user'}};}
    m=url.match(/^\/sessions\/(d\d+)\?tail=1$/);
    if(m){const rid='r'+state.told.length;return {id:m[1],messages:[],runs:[{id:rid,status:'completed'}],designer_proposal:{proposal_id:'p-'+rid,request_id:rid,target_agent:'one',session_id:m[1],
     summary:'Added a cat.',chips:[],removes:[],patch:{'widget.launcher':{common:{launcher:{image:{src:kept(9).src}}}}}}};}
    if(!url.endsWith('/chat-config/web'))throw Object.assign(Error('Unscoped route '+url),{status:404});
    if(method==='GET')return view();
    state.calls.push(structuredClone(body));state.overlay=mergePatch(state.overlay,body.patch);state.revision++;
    return view();
   };
   const register=createSubpageList(document.querySelector('#host'),{label:'Identity settings',categories:[{id:'chat-designer',hint:'Chat designer',icon:''}]});
   renderChatDesigner(register.stage,request,{agentId:'one',canManage:true,designer:window.MATCHER_ONLY?Promise.resolve({available:false,matcher:true,unlock_seconds:5}):new Promise(done=>{window.giveDesigner=()=>done({available:true,unlock_seconds:5});})});
   register.present();register.open('chat-designer');
  });
  const until=async(check,message)=>{const end=Date.now()+30000;let last;
   for(;;){try{last=await check();if(last)return last;}catch(error){last=error;}
    if(Date.now()>end)assert.fail((message||'condition')+' never held: '+(last instanceof Error?last.message:JSON.stringify(last)));await new Promise(r=>setTimeout(r,25));}};
  const idle=()=>page.locator('.cd-device:not([aria-busy])').waitFor({state:'attached'});
  const pop=page.locator('.cd-pop');
  const ask=page.locator('.cd-composer:not([hidden])'); // the message box by the click
  const parts=page.locator('.cd-part-select');
  const shut=()=>until(async()=>await parts.inputValue()==='','nothing is picked');
  const save=async()=>{await idle();if(await parts.inputValue()){await page.keyboard.press('Escape');await shut();}
   const sent=await page.evaluate(()=>stub.calls.length);
   await page.locator('.save-pill.has-changes .save-pill-save').click();
   await until(()=>page.evaluate(n=>stub.calls.length>n,sent),'Save sends its patch');await idle();};
  const openPart=async title=>{await idle();const value=await page.locator('.cd-part-select option',{hasText:title}).first().getAttribute('value');
   await parts.selectOption(value);await until(async()=>await pop.getAttribute('data-part')===value.split('|')[0],title+' is picked');
   // A phone's options start closed; the handle opens them.
   if(touch&&await pop.getAttribute('data-snap')==='folded'){await pop.locator('.cd-grip').click();await until(async()=>await pop.getAttribute('data-snap')==='low','the options open');}};
  const lastCall=()=>page.evaluate(()=>stub.calls.at(-1));
  const block=id=>pop.locator(`[data-option="${id}"]`);
  await page.waitForSelector('.cd-host .bubble-agent',{timeout:20000});
  if(matcherOnly){
   // Upload but no "Make with AI" (it could only end in "not available yet"), while the message box shows.
   await openPart('Widget launcher');const pictures=block('widget.launcher:launcher.image.src');
   await ask.locator('.composer-input').waitFor();
   await pictures.locator('.cd-image-tile').click();await pictures.locator('.cd-image-upload').waitFor();
   assert.equal(await pictures.getByRole('button',{name:'Make with AI',exact:true}).count(),0,'no Make with AI without a Designer');
   assert.equal(await ask.isVisible(),true,'the message box still shows');
   assert.deepEqual(errors,[]);await context.close();continue;
  }

  // A background image: uploaded for the agent's messages alone, shown at once, saved as a link.
  await openPart('Agent messages');
  const image=()=>block('bubble.agent:agent.surface.image.src');
  const paint=selector=>page.locator(selector).last().evaluate(n=>{const c=getComputedStyle(n);return [c.backgroundImage,c.backgroundSize,c.backgroundRepeat].join(' | ');});
  await image().locator('.cd-image-tile').click();await image().locator('.cd-image-upload').waitFor();
  assert.equal(await image().locator('.cd-image-pick').count(),1,'the images the agent has are offered');
  await image().locator('input[type=file]').setInputFiles({name:'dots.svg',mimeType:'image/svg+xml',buffer:Buffer.from('<svg viewBox="0 0 8 8"/>')});
  await until(async()=>(await paint('.cd-host .bubble-agent')).includes(PICTURE(2)),'the upload shows in the sample');
  assert.equal(Buffer.from((await page.evaluate(()=>stub.uploads[0])).data,'base64').toString(),'<svg viewBox="0 0 8 8"/>','an SVG goes as it is');
  assert.ok(!(await paint('.cd-host .bubble-user')).includes('url('),'only the picked part changes');
  await block('bubble.agent:agent.surface.image.fit').locator('select').selectOption('tile');
  await block('bubble.agent:agent.surface.image.tile_px').locator('.cd-number').fill('24');
  await block('bubble.agent:agent.surface.image.opacity').locator('.cd-number').fill('0.3');
  await page.keyboard.press('Tab');
  await until(async()=>/linear-gradient.*url.* \| 24px.* \| repeat/.test(await paint('.cd-host .bubble-agent')),'it tiles under a veil of the fill');
  // The dark theme takes another one: the tile splits, and a pick sets that side alone.
  await image().locator('.cd-image-themes input').check();
  await image().getByRole('button',{name:/dark theme/}).click();
  await image().getByRole('button',{name:'Image 2',exact:true}).click();
  await until(async()=>(await paint('.cd-host .bubble-agent')).includes(PICTURE(1)),'this page is dark, so the dark image shows');
  await page.evaluate(()=>document.body.classList.add('light-mode'));
  await until(async()=>(await paint('.cd-host .bubble-agent')).includes(PICTURE(2)),'a theme change swaps the image');
  await page.evaluate(()=>document.body.classList.remove('light-mode'));
  // A photo is redrawn no larger than the limit before it is sent.
  await image().getByRole('button',{name:/light theme/}).click();
  const photo=await page.evaluate(async()=>{const c=document.createElement('canvas');c.width=400;c.height=200;c.getContext('2d').fillRect(0,0,400,200);return c.toDataURL('image/jpeg').split(',')[1];});
  await image().locator('input[type=file]').setInputFiles({name:'photo.jpg',mimeType:'image/jpeg',buffer:Buffer.from(photo,'base64')});
  await until(()=>page.evaluate(()=>stub.uploads.length===2));
  assert.deepEqual(await page.evaluate(async()=>{const b=await createImageBitmap(await (await fetch('data:image/webp;base64,'+stub.uploads[1].data)).blob());return [b.width,b.height];}),[64,32]);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll with the picker');
  await save();
  assert.deepEqual((await lastCall()).patch['bubble.agent'],{common:{agent:{surface:{image:{src:{light:PICTURE(3),dark:PICTURE(1)},fit:'tile',tile_px:24,opacity:0.3}}}}});
  // No image, then an image nothing shows is deleted on the second press.
  await openPart('Agent messages');
  await image().locator('.cd-image-themes input').uncheck();
  await image().locator('.cd-image-tile').click();
  await image().getByRole('button',{name:'No image',exact:true}).click();
  await until(async()=>!(await paint('.cd-host .bubble-agent')).includes('url('),'the image is gone from the sample');
  await image().locator('.cd-image-tile').click();
  const drops=await image().locator('.cd-image-drop').count();
  await image().locator('.cd-image-drop').first().click();
  assert.equal(await image().locator('.cd-image-drop').count(),drops,'the first press only asks');
  await image().locator('.cd-image-drop').first().click();
  await until(async()=>await image().locator('.cd-image-drop').count()===drops-1,'the second deletes it');
  // The website launcher takes the same option, with the app's full address.
  await page.keyboard.press('Escape');await shut();
  await openPart('Widget launcher');
  const launcher=block('widget.launcher:launcher.image.src');
  await launcher.locator('.cd-image-tile').click();await launcher.locator('.cd-image-pick').last().click();
  await until(async()=>/url\("http:.*\/chat-images\/one\/1+\.svg"\)/.test(await paint('.cd-launcher .wa-launcher-main')),'the launcher shows it');
  // Its button can be drawn from several pictures: added, edited, copied, reordered and removed one by one.
  const art=block('widget.launcher:launcher.art'),layers=art.locator('.cd-art-layer');
  const drawn=()=>page.locator('.cd-launcher .wa-layer').count();
  const addPicture=async()=>{const at=await layers.count();await art.locator('.cd-art-add .cd-image-tile').click();
   await art.locator('.cd-art-add .cd-image-pick').last().click();await until(async()=>await layers.count()===at+1,'the picture is added');};
  await addPicture();await until(async()=>await drawn()===1,'the button shows the picture');
  await layers.first().locator('[data-field="size_pct"] .cd-number').fill('60');
  await layers.first().locator('[data-field="near.turn_deg"] .cd-number').fill('20');
  await page.keyboard.press('Tab');
  await layers.first().locator('[data-field="news"] select').selectOption('shake');
  await layers.first().getByRole('button',{name:'Copy Picture 1'}).click();
  await until(async()=>await drawn()===2,'a copy is drawn too');
  await layers.nth(1).locator('[data-field="size_pct"] .cd-number').fill('30');await page.keyboard.press('Tab');
  await layers.nth(1).getByRole('button',{name:'Move Picture 2 further back'}).click();
  await until(async()=>await layers.first().locator('[data-field="size_pct"] .cd-number').inputValue()==='30','the copy moved to the back');
  assert.ok(await layers.first().getByRole('button',{name:'Move Picture 1 further back'}).isDisabled());
  await art.locator('[data-try-message]').click();
  await until(()=>page.locator('.cd-launcher').getByText('Need a hand? Ask me anything.').isVisible(),'the sample message shows by the button');
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll with the pictures');
  await save();
  const kept={src:PICTURE(1),near:{turn_deg:20},news:'shake'};
  assert.deepEqual((await lastCall()).patch['widget.launcher'].common.launcher.art,[{...kept,size_pct:30},{...kept,size_pct:60}]);
  await openPart('Widget launcher');
  await layers.nth(1).locator('summary').click();await layers.nth(1).getByRole('button',{name:'Remove Picture 2'}).click();
  await until(async()=>await drawn()===1,'a removed picture is gone');
  await page.keyboard.press('Escape');await shut();
  // "Make with AI" is offered only with a Designer: it readies the message box for a picture, in a session of that task.
  await openPart('Widget launcher');
  await launcher.locator('.cd-image-tile').click();await launcher.locator('.cd-image-upload').waitFor();
  const makeOne=launcher.getByRole('button',{name:'Make with AI',exact:true});
  assert.equal(await makeOne.count(),0,'no Designer, no button');
  await page.evaluate(()=>giveDesigner());
  await ask.locator('.composer-input').waitFor();
  await launcher.locator('.cd-image-tile').click();await makeOne.waitFor();
  const size=await makeOne.boundingBox();
  assert.ok(size.x>=0&&size.x+size.width<=page.viewportSize().width,'the button fits');
  if(process.env.SHOT_DIR)await page.screenshot({path:path.join(process.env.SHOT_DIR,'make-'+(touch?'phone':'desktop')+'.png')});
  await makeOne.click();
  const field=ask.locator('.composer-input'),look=ask.getByRole('button',{name:'Change the look instead',exact:true});
  await look.waitFor();
  await until(async()=>await field.getAttribute('placeholder')==='Describe the picture','the box asks for a picture');
  assert.match(await field.inputValue(),/^For “Background image”: $/,'it says what the picture is for');
  assert.equal(await page.evaluate(()=>stub.asked.length),0,'nothing is sent before Send');
  if(process.env.SHOT_DIR)await page.screenshot({path:path.join(process.env.SHOT_DIR,'ask-picture-'+(touch?'phone':'desktop')+'.png')});
  await field.fill(await field.inputValue()+'a smiling cat');
  await ask.locator('.composer-btn-send').click();
  await ask.getByText('Added a cat.',{exact:true}).waitFor();
  assert.equal((await page.evaluate(()=>stub.asked))[0].task,'picture');
  await until(async()=>(await paint('.cd-launcher .wa-launcher-main')).includes(PICTURE(9)),'the launcher shows the made picture');
  // Back to the look: another task, so another session, asked for without a task.
  await look.click();
  assert.equal(await look.count(),0);
  await field.fill('Bigger');await ask.locator('.composer-btn-send').click();
  await until(()=>page.evaluate(()=>stub.asked.length===2),'a second session');
  assert.equal('task' in (await page.evaluate(()=>stub.asked))[1],false);
  await until(()=>ask.locator('.cd-ask-composer:not(.session-live) .composer-btn-send').isEnabled(),'done');
  // The made picture is among the agent's images.
  await launcher.locator('.cd-image-tile').click();await launcher.locator(`.cd-image-pick img[src="${PICTURE(9)}"]`).first().waitFor({state:'attached'});
  // With nothing picked, "Make with AI" in the whole chat's options opens the message box for the chat card.
  await page.keyboard.press('Escape');await until(async()=>await parts.inputValue()==='','nothing is picked');
  await pop.evaluate(n=>{for(const group of n.querySelectorAll('details'))group.open=true;});
  const card=pop.locator('[data-option^="frame:"][data-option$="surface.image.src"]').first();
  await card.locator('.cd-image-tile').click();await card.locator('.cd-image-make').click();
  await until(async()=>/Background image/.test(await field.inputValue()),'the message box opens, ready for the picture');
  // Only this app's own pictures are ever painted.
  assert.deepEqual(await page.evaluate(async()=>{const {imageStyles}=await import('/web/components/appearance/appearance.js');
   return ['https://x.test/a.png','//x.test/a.png','/chat-images/one/short.svg','/chat-images/one/'+'1'.repeat(32)+'.svg");x:url("y'].map(src=>imageStyles({src},'red'));}),[null,null,null,null]);
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
