// Real-browser rendering of the chat action panel (approvals, recovery, mode confirmation) at phone and desktop width in both themes.
// Retargeted from the old chat-action-panel browser test: same assertions, built on the web/ panel markup and styles.
const {test}=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),http=require('node:http');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const ROOT=process.env.SOURCE_ROOT||path.resolve(__dirname,'../../..'),WEB=path.join(ROOT,'web');
for(const mobile of [false,true])for(const light of [false,true])test(`shared notifications ${mobile?'mobile':'desktop'} ${light?'light':'dark'}`,async t=>{
 const html='<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/composer-above.css"><link rel="stylesheet" href="/web/chat/core/recovery-details.css"><link rel="stylesheet" href="/web/chat/panels/panels.css"><style>:root{--fg-1:#eee;--fg-2:#ddd;--fg-3:#aaa;--bg-1:#222;--bg-elev:#181818;--brand:#48f;--danger:#e44;--border:#666;--border-width:1px}body{margin:0;background:#111;font-family:system-ui}body.light-mode{background:white;--fg-1:#222;--fg-2:#333;--bg-1:#eee;--bg-elev:#fafafa}#chat-panel{max-width:650px;margin:auto}#chat-action-panel{position:static!important;transform:none!important;width:100%!important}#chat-input-area,#chat-above-pill{position:static!important;transform:none!important;height:auto!important;inset:auto!important}#chat-above-pill{max-height:none!important;overflow:visible!important}</style><main id="chat-panel"><div id="chat-input-area" class="chat-progress-root"><div id="chat-above-pill" class="chat-above-pill"><div id="chat-action-panel" aria-live="polite"></div></div></div></main>';
 const server=http.createServer((req,res)=>{const rel=new URL(req.url,'http://localhost').pathname;if(rel==='/'){res.setHeader('content-type','text/html');return res.end(html);}const top=WEB;const p=path.resolve(top,rel.replace(/^\/web\//,'').replace(/^\//,''));if(!p.startsWith(top+path.sep)){res.writeHead(403);return res.end();}fs.readFile(p,(e,b)=>{res.writeHead(e?404:200,{'content-type':p.endsWith('.js')?'text/javascript':p.endsWith('.css')?'text/css':'text/plain'});res.end(e?'missing':b);});});
 await new Promise(r=>server.listen(0,'127.0.0.1',r));const browser=await chromium.launch({headless:true,...(process.env.BROWSER_EXECUTABLE?{executablePath:process.env.BROWSER_EXECUTABLE}:{}),args:['--no-sandbox']});
 t.after(async()=>{await browser.close();await new Promise(r=>server.close(r));});
 const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1200,height:1000},isMobile:mobile,hasTouch:mobile});const p=await context.newPage();p.setDefaultTimeout(8000);await p.goto('http://127.0.0.1:'+server.address().port);
 await p.evaluate(async light=>{
 document.body.classList.toggle('light-mode',light);window.calls=[];window.errors=[];
 const {mountChatActionPanel}=await import('/web/chat/core/chat-action-panel.js');const {createRecoveryDetails}=await import('/web/chat/core/recovery-details.js');const {repositoryNoticeRenderer}=await import('/web/chat/core/administrator-notices.js');
 const guard=fn=>async(...args)=>{try{return await fn(...args);}catch(e){errors.push(e.message);}};
 window.notifications=mountChatActionPanel({root:document,guard,request:async()=>({routes:[]}),note:e=>errors.push(e)});
 if(document.querySelector('#chat-action-panel .chat-action:not([hidden])'))throw Error('Idle notification placeholder');
 window.paused=notifications.showRun({run:{id:'paused',status:'paused',error:'Cancelled by user'},canControl:true});
 if(paused||document.querySelector('#chat-action-panel .chat-action:not([hidden])'))throw Error('Redundant paused notification');
 for(const canControl of [true,false])if(notifications.showRun({run:{id:'stopped',status:'stopped'},canControl}))throw Error('Redundant stopped notification');
 notifications.showRun({run:{id:'observer',status:'waiting_approval',pending:{arguments:{['secret']:'PRIVATE_ARGUMENT'}}},canControl:false});
 window.recovery=notifications.showRun({run:{id:'recovery',status:'recovery',uncertain:true,pending:{name:'shell',arguments:{command:'echo safe'},interruption:{reason:'uncertain'}}},canControl:true,expanded:new Set(['recovery']),renderRecovery:createRecoveryDetails,recover:(...args)=>calls.push(['recover',...args])});
 notifications.showTool({approval:{id:'approve',name:'file_write',arguments:{path:'example'}},run:{id:'approval-run'},expanded:new Set(),decide:decision=>calls.push(['approval',decision])});
 window.mode=notifications.confirmMode('Auto');
 window.repository=repositoryNoticeRenderer(document);repository('Repository changed.');
 },light);
 assert.equal(await p.evaluate(()=>innerWidth),mobile?390:1200);
 assert.equal(await p.locator('#runs,.run-card').count(),0);assert.equal(await p.locator('#chat-action-panel img').count(),0);
 assert.equal(await p.locator('body').innerText().then(x=>x.includes('PRIVATE_ARGUMENT')),false);
 assert.equal(await p.getByRole('button',{name:'Resume run',exact:true}).count(),0);
 const styles=await p.locator('.chat-action:not([hidden])').evaluateAll(nodes=>nodes.map(n=>{const s=getComputedStyle(n);return [s.border,s.borderRadius,s.backgroundColor,s.padding,s.fontSize];}));assert.ok(styles.length>=5);for(const style of styles)assert.deepEqual(style,styles[0]);
 assert.equal(await p.locator('#chat-action-panel button:not(.chat-action-action):not(.chat-action-detail-toggle):not(.chat-action-copy):not(.carousel-chevron)').count(),0);
 assert.ok(await p.locator('#chat-action-panel .carousel-host > .carousel-chevron').count()>0,'action rows use the shared carousel');
 // The expanded recovery arguments carry a Copy control pinned inside the top-right of their code block.
 await p.locator('.recovery-call-details > summary').first().click();const code=p.locator('.recovery-details .chat-action-code').first();assert.equal(await code.locator('.chat-action-copy').count(),1);
 const [box,btn]=await Promise.all([code.boundingBox(),code.locator('.chat-action-copy').boundingBox()]);
 assert.ok(btn.x+btn.width<=box.x+box.width+1&&btn.y>=box.y-1&&btn.y<box.y+box.height/2,'Copy sits in the top-right corner');
 assert.equal(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
 if(process.env.EVIDENCE_DIR)await p.screenshot({path:path.join(process.env.EVIDENCE_DIR,`shared-${mobile?'mobile':'desktop'}-${light?'light':'dark'}.png`),fullPage:true});
 assert.equal(await p.getByRole('button',{name:'Use my result'}).isDisabled(),true);
 await p.getByRole('textbox',{name:'Known action result'}).fill('Confirmed result');await p.getByRole('button',{name:'Use my result'}).click();assert.deepEqual(await p.evaluate(()=>calls.find(x=>x[0]==='recover')),['recover','accept','Confirmed result',undefined]);
 const approve=p.getByRole('button',{name:'Approve',exact:true});await approve.click();assert.deepEqual(await p.evaluate(()=>calls.find(x=>x[0]==='approval')),['approval','approve']);
 await p.getByRole('group',{name:'This will allow all write permitted tools',exact:true}).getByRole('button',{name:'Deny',exact:true}).click();assert.equal(await p.evaluate(()=>mode),false);
 await p.evaluate(()=>{notifications.clearRuns();repository('');});assert.equal(await p.locator('.chat-action:not([hidden])').count(),0);
 await p.evaluate(()=>{notifications.destroy();});assert.equal(await p.locator('#chat-action-panel > *').count(),0);assert.deepEqual(await p.evaluate(()=>errors),[]);
});
// An approval card sends one decision per tap while busy, shows a failure on the card and offers a retry, at phone and desktop width.
for(const mobile of [false,true])test(`approval card pending and error ${mobile?'mobile':'desktop'}`,async t=>{
 const html='<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/panels/panels.css"><main id="chat-panel"><div id="chat-action-panel"></div></main>';
 const server=http.createServer((req,res)=>{const rel=new URL(req.url,'http://localhost').pathname;if(rel==='/'){res.setHeader('content-type','text/html');return res.end(html);}const p=path.resolve(WEB,rel.replace(/^\/web\//,''));if(!p.startsWith(WEB+path.sep)){res.writeHead(403);return res.end();}fs.readFile(p,(e,b)=>{res.writeHead(e?404:200,{'content-type':p.endsWith('.js')?'text/javascript':p.endsWith('.css')?'text/css':'text/plain'});res.end(e?'missing':b);});});
 await new Promise(r=>server.listen(0,'127.0.0.1',r));const browser=await chromium.launch({headless:true,...(process.env.BROWSER_EXECUTABLE?{executablePath:process.env.BROWSER_EXECUTABLE}:{}),args:['--no-sandbox']});
 t.after(async()=>{await browser.close();await new Promise(r=>server.close(r));});
 const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1200,height:900},isMobile:mobile,hasTouch:mobile});const p=await context.newPage();p.setDefaultTimeout(8000);await p.goto('http://127.0.0.1:'+server.address().port);
 await p.evaluate(async()=>{
  const {mountChatActionPanel}=await import('/web/chat/core/chat-action-panel.js');
  window.calls=0;window.release=null;window.fail=true;
  const ui=mountChatActionPanel({root:document,guard:fn=>fn,request:async()=>({routes:[]}),note:()=>{}});
  ui.showTool({approval:{id:'a',name:'file_write',arguments:{path:'x'}},run:{id:'r'},expanded:new Set(),decide:()=>{calls++;return new Promise((ok,no)=>{window.release=()=>fail?no(Error('Network down')):ok();});}});
 });
 const approve=p.getByRole('button',{name:'Approve',exact:true});
 await approve.click();
 assert.equal(await approve.isDisabled(),true);
 assert.equal(await p.locator('.chat-action[aria-busy="true"]').count(),1);
 await p.evaluate(()=>release());
 const alert=p.getByRole('alert');await alert.waitFor();
 assert.match(await alert.innerText(),/Network down\. Try again\./);
 assert.equal(await approve.isDisabled(),false);
 assert.equal(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
 if(process.env.EVIDENCE_DIR)await p.screenshot({path:path.join(process.env.EVIDENCE_DIR,`approval-error-${mobile?'mobile':'desktop'}.png`),fullPage:true});
 await p.evaluate(()=>{fail=false;});await approve.click();await p.evaluate(()=>release());
 assert.equal(await p.evaluate(()=>calls),2);
});
