// Browser fixture: the website widget's button (window.js, launcher-look.js) in Chromium at phone and desktop width.
// Every chat style template draws its own button from pictures that load; a message shows its bubble and count and
// plays the pictures' reaction; the pointer coming near changes them; settings a website cannot trust paint nothing;
// and with no settings the button is the app's own.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const TYPES={'.js':'text/javascript','.css':'text/css','.svg':'image/svg+xml','.json':'application/json','.woff2':'font/woff2'};
const folder=root+'/web/pages/new-agent/templates/';
const templates=await Promise.all(JSON.parse(await fs.readFile(folder+'index.json','utf8')).templates.map(async({id})=>({id,...JSON.parse(await fs.readFile(folder+id+'.json','utf8'))})));
const server=http.createServer(async(req,res)=>{
 try{const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><body></body>');return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  const body=await fs.readFile(file);res.setHeader('content-type',TYPES[path.extname(file)]||'application/octet-stream');res.end(body);
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(10000);const errors=[];page.on('pageerror',e=>errors.push(e.message));page.on('response',r=>{if(r.status()>=400&&!r.url().endsWith('favicon.ico'))errors.push(r.status()+' '+r.url())});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  const show=async(launcher,light=true,agent=null)=>{await page.mouse.move(2,2);await page.evaluate(async([launcher,light,agent])=>{
   const {createChatLauncher,createLauncherBubbles,themedProfile}=await import('/web/chat/widget/window.js');
   document.querySelector('#host')?.remove();const host=Object.assign(document.createElement('div'),{id:'host'});host.dataset.theme=light?'light':'dark';document.body.append(host);
   const shadow=host.attachShadow({mode:'open'}),css=Object.assign(document.createElement('link'),{rel:'stylesheet',href:'/web/chat/widget/window.css'});await new Promise(done=>{css.onload=done;shadow.append(css)});
   window.it=createChatLauncher({profile:themedProfile({launcher},light),agent});shadow.append(it.element);it.show();window.bubbles=createLauncherBubbles(it);window.button=it.element.querySelector('.wa-launcher-main');
  },[launcher,light,agent]);await page.evaluate(()=>Promise.all([...it.element.querySelectorAll('.wa-art img')].map(image=>image.decode().catch(()=>{}))));};
  assert.ok(templates.length>=13);
  for(const template of templates)for(const light of [true,false]){
   const launcher=template.overlay['widget.launcher'].common.launcher,at=template.id+(light?' light':' dark');await show(launcher,light);
   const drawn=await page.evaluate(()=>({pictures:[...it.element.querySelectorAll('.wa-art img')].map(image=>image.naturalWidth>0),box:button.getBoundingClientRect().toJSON(),icon:!!button.querySelector(':scope>svg'),wide:document.documentElement.scrollWidth<=innerWidth}));
   assert.equal(drawn.pictures.length,launcher.art.length,at+' draws every picture');assert.ok(drawn.pictures.every(Boolean),at+' loads every picture');
   assert.equal(drawn.icon,false,at);assert.ok(drawn.wide,at+' adds no sideways scroll');assert.ok(Math.abs(drawn.box.height-launcher.size_px)<1||launcher.entrance!=='none',at);
   await page.evaluate(()=>bubbles.setItems([{id:'a',text:'A table for 2 just opened at 7:30 tonight. Would you like it?'}]));
   const told=await page.evaluate(()=>({badge:it.element.querySelector('.wa-launcher-badge').textContent,news:button.hasAttribute('data-news'),name:button.getAttribute('aria-label'),
    bubble:it.element.querySelector('.wa-suggest-bubble').getBoundingClientRect().toJSON()}));
   assert.deepEqual([told.badge,told.news,/, 1 new$/.test(told.name)],['1',true,true],at);
   assert.ok(told.bubble.left>=0&&told.bubble.right<=(touch?390:1280)&&told.bubble.top>=0,at+' keeps its message on the screen');
  }
  if(!touch){
   // The needle turns toward the pointer and the ring shows only near the button.
   await show(templates.find(item=>item.id==='ridgeline-outfitters').overlay['widget.launcher'].common.launcher);
   const ring=()=>page.evaluate(()=>getComputedStyle([...button.querySelectorAll('.wa-layer-near')].at(-1)).opacity);assert.equal(await ring(),'0');
   await page.evaluate(()=>Promise.all(it.element.getAnimations({subtree:true}).filter(a=>a.effect.getComputedTiming().endTime<1e5).map(a=>a.finished)));
   const box=await page.evaluate(()=>button.getBoundingClientRect().toJSON());await page.mouse.move(box.left-60,box.top+box.height/2);
   await page.waitForFunction(()=>button.hasAttribute('data-near')&&Math.abs(Math.abs(parseFloat(button.style.getPropertyValue('--ang')))-180)<4);
   await page.waitForFunction(()=>getComputedStyle([...button.querySelectorAll('.wa-layer-near')].at(-1)).opacity==='1');
   await page.mouse.move(20,20);await page.waitForFunction(()=>!button.hasAttribute('data-near'));
  }
  // An icon by name, a size and a place; then what a website must not be made to load.
  await show({icon:'scissors',size_px:80,offset_x_px:40,offset_y_px:50,surface:{fill:'#0e7c66',ink:'#ffffff',radius_px:12},glow:false});
  await page.waitForFunction(()=>button.querySelector('svg').innerHTML.includes('circle'));
  assert.deepEqual(await page.evaluate(()=>{const c=getComputedStyle(button),r=button.getBoundingClientRect();return [r.width,r.height,Math.round(document.documentElement.clientWidth-r.right),Math.round(innerHeight-r.bottom),c.backgroundColor,c.color,c.borderRadius];}),[80,80,40,50,'rgb(14, 124, 102)','rgb(255, 255, 255)','12px']);
  await show({art:[{src:'https://example.test/a.svg'},{src:'/chat-images/one/x.svg'}],surface:{fill:'url(https://example.test/b.png)'},icon:'nothing-known'});
  assert.deepEqual(await page.evaluate(()=>[button.querySelectorAll('img').length,button.querySelector(':scope>svg').classList.contains('wla-bot-svg'),getComputedStyle(button).backgroundImage]),[0,true,'none'],'the app\'s own robot stands in');
  // The agent's own avatar as the icon: its picture, or its initial on its colour.
  const picture='/web/chat-images/'+(await fs.readdir(root+'/web/chat-images')).find(name=>name.endsWith('.svg'));
  for(const [agent,letter] of [[{name:'fern',avatar_color:'#0F766E',avatar_image:''},'F'],[{name:'fern',avatar_color:'#0F766E',avatar_image:picture},'']]){
   await show({icon:'avatar'},true,agent);
   assert.deepEqual(await page.evaluate(()=>{const mark=button.querySelector('.wa-avatar'),r=mark.getBoundingClientRect();return [mark.textContent,mark.querySelectorAll('img').length,getComputedStyle(mark).backgroundColor,r.width>=56,!!button.querySelector(':scope>svg')];}),[letter,letter?0:1,'rgb(15, 118, 110)',true,false]);
  }
  await show({});
  assert.deepEqual(await page.evaluate(()=>{const r=button.getBoundingClientRect();return [r.width,r.height,getComputedStyle(button).borderRadius,!!button.querySelector('.wla-bot-svg')];}),[58,58,'50%',true]);
  assert.deepEqual(errors,[]);await context.close();
 }
}finally{await browser?.close();server.close();}
