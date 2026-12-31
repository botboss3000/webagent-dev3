// Browser fixture: the cards that moved to Modes and Models from Identity, through the page's save pill.
// Chat modes with "Confirm before Auto" (a chat setting), Final response, Voice and Review incoming
// messages each list their change, Save sends only their own fields, and Reset brings them back.
// Phone and desktop.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/pages/agent/agent-models/model.css"><main id="host"></main>');return;}
  if(u.startsWith('/config/')){res.setHeader('content-type','application/json');res.end('{"enabled":false}');return;}
  const file=path.resolve(root,'.'+u);if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':file.endsWith('.json')?'application/json':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const width of [390,1280]){
  const page=await (await browser.newContext({viewport:{width,height:900}})).newPage();page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async()=>{
   const [{createModes},{createFinalResponse},{createVoice},{createReview},{createChatSettings}]=await Promise.all(
    ['modes','final-response','voice','review','chat-settings'].map(name=>import('/web/pages/agent/agent-models/'+name+'.js')));
   window.calls=[];
   // The server sends every limit's default and most.
   const keys=['at_once','message_chars','pictures','picture_mb','texts_per_day','failed_per_day','tests_per_day','tidies_per_day','seconds','accept_percent','refuse_percent','earlier','keep_days'];
   const limits={defaults:Object.fromEntries(keys.map(key=>[key,60])),most:Object.fromEntries(keys.map(key=>[key,200]))};
   let identity={revision:1,can_manage:true,default_execution_mode:'ask',default_execution_mode_saved:false,
    execution_modes:[{id:'ask',label:'Ask',description:'',prompt:'',turn_label:'',turn_guidance:'',builtin:true},{id:'auto',label:'Auto',description:'',prompt:'',turn_label:'',turn_guidance:'',builtin:true}],
    message_visibility:{mode:'manual'},closing_message:{enabled:true,require_flag:true,require_notification:true,notification_guidance:''},closing_protocol:{flags:['done'],notification_target_words:5},
    voice_output:{enabled:true,voice:'af'},voice_catalog:[{id:'af',name:'Alpha',group:'US'},{id:'bf',name:'Beta',group:'UK'}],dictation_cleanup_default:false,
    manager_incoming_message:{enabled:false,criteria:''},manager_limits:limits};
   let chatDoc={revision:3,overlay:{},effective:{chat_common:{execution_mode:{confirm_auto_mode:true}}}};
   const request=async(url,method='GET',body)=>{
    if(method!=='GET')calls.push({url,method,body:structuredClone(body)});
    if(url.endsWith('/identity')){if(method==='PUT'){const {revision,...rest}=body;identity={...identity,...rest,revision:revision+1};}return structuredClone(identity);}
    if(url.endsWith('/chat-config/chat')){if(method==='PATCH'){chatDoc={...chatDoc,overlay:body.patch,revision:chatDoc.revision+1};}return structuredClone(chatDoc);}
    return {};
   };
   const roster={entry_ids:[],roles:{},mode_models:{}};
   const draft={roster:()=>roster,view:()=>({draft:{roster},published:{roster}}),capabilities:()=>[],modelName:id=>id,save:async()=>{}};
   const host=document.getElementById('host');
   const part=()=>{const el=document.createElement('section');el.className='card model-section model-section-flush';host.append(el);return el;};
   const chat=createChatSettings(request,'one',chatDoc);
   const common={request,agentId:'one',identity,draft,canEditModels:false,changed:()=>{}};
   window.cards={modes:createModes(part(),{...common,chat,canManage:true}),final:createFinalResponse(part(),common),voice:createVoice(part(),common),review:createReview(part(),common)};
   window.labels=()=>Object.values(cards).flatMap(card=>card.changes().map(change=>change.label));
  });
  // Every card is drawn; review shows only its switch while it is off.
  assert.equal(await page.locator('[data-field="confirm_auto_mode"]').count(),1);
  assert.equal(await page.locator('[data-final-key="promote"]').count(),1);
  assert.equal(await page.locator('[data-field="dictation_cleanup"]').count(),1);
  assert.equal(await page.locator('#review-prompt').evaluate(body=>body.closest('.mode-row').hidden),true);
  // "Confirm before Auto" follows the Auto mode's row.
  assert.equal(await page.locator('[data-mode-id="auto"]').evaluate(row=>row.nextElementSibling.querySelector('[data-field="confirm_auto_mode"]')!==null),true);
  // One edit in each card.
  await page.locator('[data-field="confirm_auto_mode"]').evaluate(box=>box.click());
  await page.locator('[data-final-key="promote"]').evaluate(box=>box.click());
  await page.locator('[data-field="dictation_cleanup"]').evaluate(box=>box.click());
  await page.evaluate(()=>{const s=document.querySelector('[data-field="voice"]');s.value='bf';s.dispatchEvent(new Event('change',{bubbles:true}));});
  await page.locator('[data-field="enabled"]').evaluate(box=>box.click());
  await page.waitForTimeout(50);
  assert.deepEqual((await page.evaluate(()=>labels())).sort(),['Clean up dictation → on','Confirm before Auto → off','Promote all messages → on','Review incoming messages → on','Voice: Alpha → Beta'].sort());
  // Review can't be switched on without its prompt, which opened to be written.
  assert.deepEqual(await page.evaluate(()=>cards.review.problems()),['Enter an acceptance prompt before you switch on the review of incoming messages.']);
  assert.equal(await page.locator('#review-prompt').evaluate(body=>body.closest('.mode-row').classList.contains('expanded')),true);
  // Reset brings every card back; Save of the rest sends only their own fields.
  await page.evaluate(()=>cards.review.reset());
  await page.evaluate(async()=>{for(const card of Object.values(cards))if(card!==cards.review)await card.save();});
  const sent=await page.evaluate(()=>calls);
  assert.deepEqual(sent.map(call=>call.method+' '+call.url.replace(/.*\/one/,'')),['PATCH /chat-config/chat','PUT /identity','PUT /identity']);
  assert.deepEqual(sent[0].body.patch,{chat_common:{execution_mode:{confirm_auto_mode:false}}});
  assert.deepEqual(Object.keys(sent[1].body).filter(key=>key!=='revision'),['message_visibility']);
  assert.deepEqual(sent[2].body.voice_output,{enabled:true,voice:'bf',dictation_cleanup:true});
  assert.deepEqual(await page.evaluate(()=>labels()),[]);
  // Nothing runs off the side at this width.
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,'no sideways scroll at '+width);
  assert.deepEqual(errors,[]);
 }
 console.log('modes and models cards: changes, save and reset, phone and desktop pass');
}finally{await browser?.close();server.close();}
