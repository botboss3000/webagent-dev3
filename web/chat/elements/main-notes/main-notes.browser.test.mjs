// Main Notes in a real browser (web/chat/elements/main-notes), at phone and desktop width: private element, proposals,
// stale-edit protection, exact retries, outcomes, idle pause and teardown. Retargeted from the old main-notes test: the card
// opens in the chat's details shelf (host mode), so the old header-row positioning and chip tap-highlight checks are not carried.
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const html='<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/controls/broker-chip.css"><link rel="stylesheet" href="/web/components/confirm-dialog/confirm-dialog.css"><body></body>';
const server=http.createServer(async(req,res)=>{try{if(req.url==='/'){res.setHeader('content-type','text/html');res.end(html);return;}
 const rel=new URL(req.url,'http://localhost').pathname,file=path.resolve(root,'.'+rel);if(!file.startsWith(path.join(root,'web')+path.sep))throw Error('outside');
 res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'text/plain');res.end(await fs.readFile(file));}catch{res.statusCode=404;res.end('missing');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',args:['--no-sandbox']});
 for(const mobile of [false,true]){const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1200,height:850}});page.setDefaultTimeout(8000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});await page.goto('http://127.0.0.1:'+server.address().port+'/');
 await page.evaluate(async mobile=>{
  document.body.className=mobile?'dark':'light-mode';const panel=document.createElement('main');panel.id='chat-panel';panel.innerHTML='<header id="chat-header"><div id="chat-sub-header"><div id="chat-sub-scroll-wrap"></div></div></header><div id="chat-messages-inner"></div>';document.body.append(panel);const {createMainNotes}=await import('/web/chat/elements/main-notes/index.js');
  const entry={id:'a',text:'A durable <script> action',state:'waiting',sources:['session:source','https://example.com/reference'],subtopic:'Release',condition:' After user review  ',timing:null,progress:null,outcome:null};
  const contribution={topic_id:'t',title:'Release',scope:'Track release results',groups:['Engineering, Release'],entry:{...entry,text:'Proposed action'}};
  const state={agent_id:"one",can_manage:true,ability_enabled:true,revision:6,settings:{enabled:true,chat_name:'Coordinator',notes_name:'My Notes'},session_id:'main',topics:{t:{id:'t',title:'Release',scope:'Track release results',approved_scope:'Track release results',groups:['Engineering, Release'],entries:{a:entry}}},proposals:{p:{id:'p',status:'pending',origin_session_id:'source',contribution}}};
  class Stream{constructor(url){this.url=url;this.events={};fixture.streams.push(this);}addEventListener(type,fn){this.events[type]=fn;}emit(type,data){this.events[type]?.({data:JSON.stringify(data)});}close(){this.closed=true;}}
  window.fixture={state,writes:[],streams:[]};const request=async(url,method='GET',body)=>{if(fixture.denied){const error=Error(fixture.denied===true?'Notes access revoked':fixture.denied);error.status=403;throw error;}if(method==='GET'){if(fixture.deferNext){fixture.deferNext=false;const snapshot=structuredClone(state);return new Promise(resolve=>fixture.resolveOld=()=>resolve(snapshot));}return structuredClone(state);}fixture.writes.push({url,body:structuredClone(body)});if(body.expected_revision!==state.revision){const error=Error('Revision changed');error.status=409;throw error;}if(url.endsWith('/topics/t/delete')){fixture.deleted=(fixture.deleted||0)+1;}else if(url.includes('/proposals/'))state.proposals.p.status=body.approve?'approved':'rejected';else state.topics.t.entries[body.contribution.entry.id]=structuredClone(body.contribution.entry);state.revision++;return {status:'committed'};};fixture.enabled=true;const host=document.createElement('div');host.className='chat-details-body';panel.append(host);fixture.controller=createMainNotes({request,agentId:"one",EventSourceClass:Stream,host,enabled:()=>fixture.enabled!==false});panel.querySelector('#chat-sub-header').append(fixture.controller.element);
  const tabs=panel.querySelector('#chat-sub-header'),header=panel.querySelector('#chat-header');
  // Mirrors applyChatConfig's header rebuild plus its live configuration notification.
  fixture.rebuild=()=>{};
  const inner=panel.querySelector('#chat-messages-inner');const message=document.createElement('p');message.id='fixture-message';message.textContent='A conversation message';inner.append(message);fixture.observer=new ResizeObserver(()=>panel.style.setProperty('--v3-chat-header-clearance',Math.ceil(header.getBoundingClientRect().height)+12+'px'));fixture.observer.observe(header);

 },mobile);
 await page.locator('#chat-main-notes-chip').waitFor();
 await page.locator('#chat-main-notes-chip').click();await page.locator('[data-id="proposal:p"]').waitFor();
 assert.match(await page.locator('#chat-main-notes-chip').getAttribute('aria-label'),/My Notes.*awaiting approval/);
 // The new chat opens the card inside its details shelf rather than as a floating menu.
 assert.equal(await page.locator('#main-notes-card').evaluate(n=>n.parentElement.classList.contains('chat-details-body')),true);
 await page.evaluate(()=>fixture.rebuild());assert.equal(await page.locator('#chat-main-notes-chip').count(),1);
 await page.evaluate(()=>{fixture.enabled=false;document.dispatchEvent(new Event('v3:chat-config-applied'));fixture.rebuild({main_notes:{enabled:false}});});await page.waitForTimeout(50);assert.equal(await page.locator('#chat-main-notes-chip').isVisible(),false);
 await page.evaluate(()=>{fixture.enabled=true;document.dispatchEvent(new Event('v3:chat-config-applied'));fixture.rebuild();});await page.waitForTimeout(50);assert.equal(await page.locator('#chat-main-notes-chip').isVisible(),true);
 await page.locator('#chat-main-notes-chip').click();await page.locator('[data-id="proposal:p"]').waitFor();
 await page.waitForTimeout(100);assert.equal(await page.evaluate(()=>document.getElementById('fixture-message').getBoundingClientRect().top>=document.getElementById('chat-header').getBoundingClientRect().bottom),true);assert.equal(await page.locator('script').count(),0);
 await page.evaluate(()=>{const h=document.querySelector('[data-id="topic:t"]>.xl-head');if(h.getAttribute('aria-expanded')!=='true')h.click();const s=document.querySelector('[data-id="topic:t"] .xl-sub-title');if(s.getAttribute('aria-expanded')!=='true')s.click();});await page.evaluate(()=>fixture.controller.refresh());assert.equal(await page.locator('[data-id="topic:t"]>.xl-head').getAttribute('aria-expanded'),'true');await page.getByRole('button',{name:'Edit entry',exact:true}).click();
 await page.getByLabel('Progress',{exact:true}).fill('My unsaved progress');
 await page.evaluate(()=>{fixture.state.revision=7;fixture.streams[0].emit('session_updated',{main_notes_revision:7});});await page.getByText(/Notes changed/).waitFor();assert.equal(await page.getByLabel('Progress',{exact:true}).inputValue(),'My unsaved progress');
 await page.getByRole('button',{name:'Save note',exact:true}).click();await page.getByText(/Save not confirmed/).waitFor();await page.getByRole('button',{name:'Save note',exact:true}).click();
 const retry=await page.evaluate(()=>fixture.writes);assert.deepEqual(retry[0],retry[1]);assert.equal(retry[0].body.expected_revision,6);assert.equal(retry[0].body.contribution.entry.sources.length,2);assert.equal(retry[0].body.contribution.entry.timing,null);assert.equal(retry[0].body.contribution.entry.condition,' After user review  ');assert.deepEqual(retry[0].body.contribution.groups,['Engineering, Release']);
 await page.evaluate(()=>fixture.state.topics.t.entries.a.timing={kind:'once',at_ms:2000000000123,delay_ms:null,expression:null,timezone:null});
 await page.getByRole('button',{name:'Cancel / reload',exact:true}).click();await page.evaluate(()=>{const h=document.querySelector('[data-id="topic:t"]>.xl-head');if(h.getAttribute('aria-expanded')!=='true')h.click();const s=document.querySelector('[data-id="topic:t"] .xl-sub-title');if(s.getAttribute('aria-expanded')!=='true')s.click();});await page.getByRole('button',{name:'Edit entry',exact:true}).click();await page.getByLabel('State',{exact:true}).selectOption('done');await page.getByLabel('Outcome',{exact:true}).fill('Verified');await page.getByRole('button',{name:'Save note',exact:true}).click();await page.locator('[data-id="topic:t"]>.xl-head').waitFor();
 // #556: a row that is still opening never scrolls inside itself, and a refresh with the same notes keeps the buttons,
 // so a press on Approve note is not lost to either.
 const kept=await page.evaluate(async()=>{const head=()=>document.querySelector('[data-id="proposal:p"]>.xl-head');head().click();const approve=[...document.querySelectorAll('button')].find(b=>b.textContent==='Approve note'),inner=approve.closest('.xl-body');approve.focus();approve.scrollIntoView();const scrolled=inner.scrollTop;await fixture.controller.refresh();const same=approve.isConnected;head().click();return {scrolled,same};});
 assert.deepEqual(kept,{scrolled:0,same:true});
 await page.locator('[data-id="proposal:p"]>.xl-head').click();await page.getByRole('button',{name:'Approve note',exact:true}).click();await page.waitForFunction(()=>fixture.state.proposals.p.status==='approved');await page.waitForTimeout(100);
 assert.equal(await page.locator('[data-id^="proposal:"]').count(),0);assert.equal(await page.evaluate(()=>fixture.state.topics.t.entries.a.outcome),'Verified');assert.deepEqual(await page.evaluate(()=>fixture.state.topics.t.entries.a.timing),{kind:'once',at_ms:2000000000123,delay_ms:null,expression:null,timezone:null});
 assert.equal(await page.evaluate(()=>fixture.writes.every(w=>w.url.startsWith('/models/agents/one/main-notes'))),true);assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
 await page.evaluate(()=>{fixture.denied=true;fixture.streams.at(-1).emit('error');});await page.getByText(/Main Notes unavailable: Notes access revoked/).waitFor();assert.equal(await page.locator('[data-id^="topic:"]').count(),0);await page.evaluate(()=>fixture.denied=false);await page.getByRole('button',{name:'Retry loading',exact:true}).click();await page.locator('[data-id^="topic:"]').waitFor();
 // Switched off for the reader's access level: a plain line, no Retry.
 await page.evaluate(()=>{fixture.denied='Main Notes is switched off for your access level on this agent';return fixture.controller.refresh();});await page.getByText('Off for your access level.',{exact:true}).waitFor();assert.equal(await page.getByRole('button',{name:'Retry loading',exact:true}).count(),0);await page.evaluate(()=>{fixture.denied=false;return fixture.controller.refresh();});await page.locator('[data-id^="topic:"]').waitFor();
 // name() gives the notes' own name, for the Artifacts page's card heading.
 assert.equal(await page.evaluate(()=>fixture.controller.name()),await page.evaluate(()=>fixture.state.settings.notes_name));
 // Deleting a topic asks first; Cancel and Escape send nothing.
 const topic=page.locator('[data-id="topic:t"]>.xl-head');if(await topic.getAttribute('aria-expanded')!=='true')await topic.click();
 const question=page.getByRole('dialog',{name:'Delete the topic “Release” and all its entries?'}),answered=()=>page.locator('.confirm-dialog').waitFor({state:'detached'}),askDelete=async()=>{await page.getByRole('button',{name:'Delete topic',exact:true}).click();await question.waitFor();};
 await askDelete();await question.getByRole('button',{name:'Cancel'}).click();await answered();await askDelete();await page.keyboard.press('Escape');await answered();assert.equal(await page.evaluate(()=>fixture.deleted),undefined);
 await askDelete();await question.getByRole('button',{name:'Delete'}).click();await page.waitForFunction(()=>fixture.deleted===1);
 // An idle-paused chat closes the Main Notes stream; refreshes keep it closed until resume reopens it.
 await page.evaluate(()=>fixture.controller.pause());assert.equal(await page.evaluate(()=>fixture.streams.at(-1).closed),true);const opened=await page.evaluate(()=>fixture.streams.length);await page.evaluate(()=>fixture.controller.refresh());assert.equal(await page.evaluate(()=>fixture.streams.length),opened);await page.evaluate(()=>fixture.controller.resume());await page.waitForFunction(n=>fixture.streams.length===n+1&&!fixture.streams.at(-1).closed,opened);
 await page.evaluate(()=>{fixture.state.settings.enabled=false;return fixture.controller.refresh();});await page.getByRole('button',{name:'Add topic',exact:true}).waitFor();
 // Ability off: the element clears its content, hides and reports shown() false, with no error row.
 await page.evaluate(()=>{fixture.state.ability_enabled=false;return fixture.controller.refresh();});
 await page.waitForFunction(()=>fixture.controller.shown()===false&&document.querySelector('#chat-main-notes-chip').hidden===true);
 assert.equal(await page.locator('.main-notes-body').count(),0);
 assert.equal(await page.locator('[data-id^="proposal:"]').count(),0);
 assert.equal(await page.getByText(/Main Notes unavailable/).count(),0);
 await page.evaluate(()=>{fixture.state.ability_enabled=true;return fixture.controller.refresh();});await page.locator('#chat-main-notes-chip').click();await page.getByRole('button',{name:'Add topic',exact:true}).waitFor();
 await page.evaluate(()=>{fixture.deferNext=true;void fixture.controller.refresh();});
 await page.evaluate(()=>{fixture.state.agent_id='two';fixture.state.settings.notes_name='Second agent notes';fixture.state.topics={};fixture.state.proposals={};fixture.controller.setAgent('two');});await page.waitForFunction(()=>document.querySelector('#chat-main-notes-chip').getAttribute('aria-label').includes('Second agent notes'));assert.equal(await page.locator('[data-id^="topic:"]').count(),0);await page.evaluate(()=>fixture.resolveOld());await page.waitForTimeout(50);assert.match(await page.locator('#chat-main-notes-chip').getAttribute('aria-label'),/Second agent notes/);assert.equal(await page.locator('[data-id^="topic:"]').count(),0);
 await page.evaluate(()=>fixture.controller.setAgent(null));assert.equal(await page.locator('#chat-main-notes-chip').isHidden(),true);assert.equal(await page.locator('.main-notes-body').count(),0);
 await page.evaluate(()=>{fixture.controller.destroy();fixture.observer.disconnect();});assert.equal(await page.locator('#chat-main-notes-chip').count(),0);assert.equal(await page.locator('#main-notes-card').count(),0);assert.equal(await page.evaluate(()=>fixture.streams.every(s=>s.closed)),true);assert.deepEqual(errors,[]);
 await page.close();
 }
 console.log('Main Notes: private element, proposals, stale edits, exact retries, retained sources/timing, outcomes, themes/mobile, idle pause and stream teardown passed');
}finally{await browser?.close();await new Promise(r=>server.close(r));}
