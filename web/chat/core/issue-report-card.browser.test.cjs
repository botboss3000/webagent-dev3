// "Send this issue report?" card in a real browser (docs/issue-reporting.md): shown with its buttons off for a
// second, Send report and Don't send post the right answer and close it, it waits behind an approval, and a 404
// closes it with a notice while any other error keeps it with the message and the buttons back on.
const {test}=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),http=require('node:http');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const ROOT=process.env.SOURCE_ROOT||path.resolve(__dirname,'../../..'),WEB=path.join(ROOT,'web');
const html='<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/panels/panels.css"><main id="chat-panel"><div id="chat-action-panel"></div></main>';
const REPORT={items:[{id:'r1',fields:{kind:'bug',feature:'Chat',title:'Reply cut off',symptom:'The reply stopped halfway.',evidence:'Seen twice today.'}}],count:1};

// A page with the panel mounted; `reply(path, method, body)` in the page decides each answer route reply.
async function page(t,mobile=false){
 const server=http.createServer((req,res)=>{const rel=new URL(req.url,'http://localhost').pathname;if(rel==='/'){res.setHeader('content-type','text/html');return res.end(html);}const p=path.resolve(WEB,rel.replace(/^\/web\//,''));if(!p.startsWith(WEB+path.sep)){res.writeHead(403);return res.end();}fs.readFile(p,(e,b)=>{res.writeHead(e?404:200,{'content-type':p.endsWith('.js')?'text/javascript':p.endsWith('.css')?'text/css':'text/plain'});res.end(b);});});
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 const browser=await chromium.launch({headless:true,...(process.env.BROWSER_EXECUTABLE?{executablePath:process.env.BROWSER_EXECUTABLE}:{}),...(process.env.CHROMIUM_PATH?{executablePath:process.env.CHROMIUM_PATH}:{}),args:['--no-sandbox']});
 t.after(async()=>{await browser.close();await new Promise(r=>server.close(r));});
 const context=await browser.newContext({viewport:mobile?{width:390,height:844}:{width:1200,height:900},isMobile:mobile,hasTouch:mobile,reducedMotion:'reduce'});
 const p=await context.newPage();p.setDefaultTimeout(8000);await p.goto('http://127.0.0.1:'+server.address().port);
 await p.evaluate(async()=>{
  const {mountChatActionPanel}=await import('/web/chat/core/chat-action-panel.js');
  window.calls=[];window.refreshed=0;window.reply=async()=>({sent:true});
  const request=async(url,method,body)=>{if(url.includes('/issue-reports/')){calls.push([url,method,body]);return reply(url,method,body);}return {routes:[]};};
  window.ui=mountChatActionPanel({root:document,guard:fn=>fn,request,note:()=>{}});
 });
 return p;
}
const card=p=>p.locator('.chat-action-report-card');
const button=(p,name)=>p.getByRole('button',{name,exact:true});
const show=p=>p.evaluate(report=>ui.showReports(report,'sid-1',()=>{refreshed++;}),REPORT);

for(const mobile of [false,true])test(`the card shows the report with its buttons off for a second (${mobile?'phone':'desktop'})`,async t=>{
 const p=await page(t,mobile);await show(p);
 await card(p).waitFor();
 const text=await card(p).innerText();
 for(const words of ['Send this issue report?','Written by the agent, not checked','Reply cut off','The reply stopped halfway.','Nothing is sent unless you press Send report'])assert.ok(text.includes(words),words);
 const names=['Send report','Don\u2019t send','Don\u2019t ask again in this chat'];
 for(const name of names)assert.equal(await button(p,name).isDisabled(),true,name+' starts off');
 await p.waitForTimeout(1200);
 for(const name of names)assert.equal(await button(p,name).isDisabled(),false,name+' turns on after a second');
 assert.equal(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
});

for(const [name,answer] of [['Send report','send'],['Don\u2019t send','dont_send']])test(`${name} posts {answer:'${answer}'} and closes the card`,async t=>{
 const p=await page(t);await show(p);await p.waitForTimeout(1200);
 await button(p,name).click();
 await card(p).waitFor({state:'detached'});
 assert.deepEqual(await p.evaluate(()=>calls),[['/sessions/sid-1/issue-reports/r1','POST',{answer}]]);
 assert.equal(await p.evaluate(()=>refreshed),1);
});

test('the card waits behind an approval and shows with its buttons off once the approval is gone',async t=>{
 const p=await page(t);
 await p.evaluate(()=>ui.showTool({approval:{id:'a',name:'file_write',arguments:{path:'x'}},run:{id:'r'},expanded:new Set(),decide:()=>{}}));
 await show(p);await p.waitForTimeout(1200);
 assert.equal(await card(p).isVisible(),false,'hidden while the approval shows');
 await p.evaluate(()=>ui.clearTools());
 await card(p).waitFor();
 assert.equal(await button(p,'Send report').isDisabled(),true,'off again when it appears');
 await p.waitForTimeout(1200);
 assert.equal(await button(p,'Send report').isDisabled(),false);
});

test('a 404 closes the card with a notice; another error keeps it with the message and the buttons on',async t=>{
 const p=await page(t);await show(p);await p.waitForTimeout(1200);
 await p.evaluate(()=>{reply=async()=>{throw Object.assign(Error('Network down'),{status:500});};});
 await button(p,'Send report').click();
 await p.getByText('Network down').waitFor();
 assert.equal(await card(p).isVisible(),true,'kept after a 500');
 assert.equal(await button(p,'Send report').isDisabled(),false,'buttons back on');
 await p.evaluate(()=>{reply=async()=>{throw Object.assign(Error('Not found'),{status:404});};});
 await button(p,'Don\u2019t send').click();
 await card(p).waitFor({state:'detached'});
 await p.getByText('This report was already answered.').waitFor();
 assert.equal(await p.evaluate(()=>calls.length),2);
});
