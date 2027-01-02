// Messages between a user and the team, both pages against one small pretend server: the user's side on
// the Notifications page (messages.js), the administrators' Messages page and the pop-up. Text is shown as
// text, a draft survives a refresh, and a message sent again after a lost answer keeps its reference.
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
import http from 'node:http';import fs from 'node:fs/promises';import path from 'node:path';import assert from 'node:assert/strict';
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const CSS=['shell/tokens.css','shell/shell.css','components/config-controls/config-controls.css','components/button/button.css','components/badge/badge.css','components/list/list.css','components/config-rows/config-rows.css','components/card/card.css','components/confirm-dialog/confirm-dialog.css','components/notice-stack/notice-stack.css','shell/pops/pops.css','pages/notifications/notifications.css','pages/notifications/conversation.css','admin/pages/messages/messages.css'];
const page_=id=>'<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+`</head><body style="overflow:auto"><main id="${id}"></main></body></html>`;
let db,fail,sent,news_,wishes={};
const reset=()=>{fail=null;sent=[];news_=[{number:7,subject:'<i>New</i> prices',text:'From May.\nThanks',tier:null,created_at:1766450000,unread:true,conversation:null,people:40,read:12,answers:2,author:PERSON}];db=[
 {id:'c1',subject:'<b>Plan</b>',state:'waiting_for_user',replies:true,unread:true,updated_at:1766400000,messages:[{number:1,from:'administrators',text:'Which plan?\n<i>Pro</i> or Plus',answer_needed:true,created_at:1766400000}]},
 {id:'c2',subject:'Old question',state:'closed',replies:false,unread:false,updated_at:1766300000,messages:[{number:0,from:'user',text:'Hi',created_at:1766300000}]}];};
const PERSON={id:'u1',username:'maria',display_name:'Maria Holm'};
const row=({messages,...c},admin)=>admin?{...c,user:PERSON}:c;
const side=(m,admin)=>admin?{...m,author:m.from==='user'?PERSON:{username:'admin'}}:{...m,from:m.from==='user'?'you':'team'};
function answer(method,url,body){
 const p=url.pathname.slice(7),admin=p.startsWith('/admin/');let m;
 if(p==='/auth/me')return[200,{user_id:'u1',csrf_token:'c',is_admin:false}];
 if(p==='/notices')return[200,{notices:[{id:1,kind:'billing_credit_low',severity:'info',message:'Your credit is low.',created_at:1766300000,read_at:null},{id:2,kind:'device',severity:'info',message:'A device',created_at:1766300000,read_at:null}],unread:2}];
 if(p==='/notifications/choices')return[200,{revision:0,types:wishes,agents:{},stay:{},sound:null,defaults:{stay:{answer:0,rest:60},sound:'none'},known:['message','announce'].map(id=>({id,agent:false,page:'always',popup:true,phone:true}))}];
 if(p==='/staff-requests')return[200,{requests:[],count:0}];
 if(p==='/admin/access/accounts')return[200,{accounts:[{user_id:'u1',username:'maria',profile:{display_name:'Maria Holm'}}]}];
 if(method==='GET'&&p==='/team-messages')return[200,{conversations:db.map(c=>row(c)),may_start:true,announcements:news_}];
 if(p==='/admin/access/tiers')return[200,{tiers:[{id:'free',name:'Free'},{id:'pro',name:'Pro'}]}];
 if(p==='/admin/announcements/audience')return[200,{everyone:3,tiers:{free:2,pro:1}}];
 if(method==='GET'&&p==='/admin/announcements')return[200,{announcements:news_}];
 if(method==='GET'&&p==='/team-announcements/7')return[200,news_[0]];
 if(method==='GET'&&p==='/admin/messages'){const counts={waiting_for_us:0,waiting_for_user:0,open:0,closed:0};for(const c of db)counts[c.state]+=1;return[200,{counts,conversations:db.filter(c=>c.state===url.searchParams.get('state')).map(c=>row(c,true))}];}
 if(method==='POST'){sent.push([p,body]);if(fail){const f=fail;fail=null;return[f,{error:'Try again later'}];}}
 if(p==='/team-announcements/7/read'){news_[0].unread=false;return[200,{read:true}];}
 if(p==='/team-announcements/7'){news_[0].conversation='c1';return[200,{conversation:'c1',number:9}];}
 if(p==='/admin/announcements'){news_.unshift({...news_[0],number:8,subject:body.subject,text:body.text,tier:body.tier,people:1,read:0,answers:0});return[200,{number:8,people:1}];}
 if(p==='/team-messages'||p==='/admin/messages'){db.push({id:'c'+(db.length+1),subject:body.subject,state:admin?'open':'waiting_for_us',replies:true,unread:false,updated_at:1766500000,messages:[{number:9,from:admin?'administrators':'user',text:body.text,created_at:1766500000}]});return[200,{conversation:db.at(-1).id,number:9}];}
 if((m=/^(?:\/admin)?\/(?:team-)?messages\/(c\d)(\/\w+)?$/.exec(p))){const c=db.find(c=>c.id===m[1]);
  if(!c)return[404,{error:'Conversation not found'}];
  if(m[2]==='/read'){c.unread=false;return[200,{read:true}];}
  if(m[2]==='/close'){c.state='closed';c.replies=body.replies;return[200,{closed:true}];}
  if(method==='POST'){c.messages.push({number:c.messages.at(-1).number+1,from:admin?'administrators':'user',text:body.text,answer_needed:Boolean(body.answer_needed),created_at:1766600000});c.state=admin?(body.answer_needed?'waiting_for_user':'open'):'waiting_for_us';return[200,{conversation:c.id}];}
  return[200,{conversation:row(c,admin),messages:c.messages.map(m=>side(m,admin))}];}
 return[404,{error:'Unexpected '+p}];
}
const server=http.createServer(async(req,res)=>{try{const url=new URL(req.url,'http://localhost');
 if(url.pathname==='/user'||url.pathname==='/admin'){res.setHeader('content-type','text/html');res.end(page_(url.pathname==='/user'?'tab-notifications':'admin-messages'));return;}
 if(url.pathname.startsWith('/api/v3/')){let text='';for await(const part of req)text+=part;const [status,value]=answer(req.method,url,text?JSON.parse(text):null);res.statusCode=status;res.setHeader('content-type','application/json');res.end(JSON.stringify(value));return;}
 const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('bad');const data=await fs.readFile(file);res.setHeader('content-type',file.endsWith('.js')?'text/javascript':'text/css');res.end(data);}catch{res.statusCode=404;res.end('Not found');}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));const base='http://127.0.0.1:'+server.address().port;
let browser;const errors=[];
const fits=page=>page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth);
const shot=(page,name)=>process.env.SHOTS&&page.screenshot({path:process.env.SHOTS+'/'+name+'.png',fullPage:true});
async function open(at,start,mobile){
 const page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1200,height:800},isMobile:mobile,hasTouch:mobile});
 page.setDefaultTimeout(6000);page.on('pageerror',e=>errors.push(e.message));
 await page.goto(base+at);await page.evaluate(start);return page;
}
try{
 browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
 for(const mobile of [false,true]){
  const size=mobile?'phone':'desktop';reset();
  // The user: what needs an answer first, then the rest, then the notifications.
  let page=await open('/user#/notifications',async()=>{const {start}=await import('/web/pages/notifications/notifications-page.js');start(document.querySelector('main'));},mobile);
  await page.locator('.msg-row').first().waitFor();
  assert.deepEqual(await page.locator('h2').allTextContents(),['Needs your answer','Messages','Announcements','Your notifications (2 unread)']);
  assert.equal(await page.locator('main b, main i').count(),0,'subjects are text');assert.equal(await fits(page),true);await shot(page,'user-list-'+size);
  await page.locator('.msg-row').first().click();
  await page.locator('.msg-item').waitFor();
  assert.equal(await page.locator('.msg-text').textContent(),'Which plan?\n<i>Pro</i> or Plus');
  assert.match(await page.locator('.msg-item .msg-about').textContent(),/^The team · .* · asks for an answer$/);
  assert.equal(await page.locator('.alerts-lists').isVisible(),false);
  assert.deepEqual(sent.shift(),['/team-messages/c1/read',{number:1}]);
  // A refused send keeps the text; the same text again is the same message, changed text another.
  const text=page.getByLabel('Your answer'),send=page.getByRole('button',{name:'Send'});
  await text.fill('Pro');fail=500;await send.click();await page.getByText('Try again later').waitFor();
  assert.equal(await text.inputValue(),'Pro');
  await page.evaluate(()=>window.dispatchEvent(new CustomEvent('v3-messages-changed')));await page.waitForTimeout(100);
  assert.equal(await text.inputValue(),'Pro','a refresh keeps the draft');
  await send.click();await page.locator('.msg-item').nth(1).waitFor();
  assert.equal(sent[0][1].reference,sent[1][1].reference);assert.equal(sent.length,2);
  assert.equal(await text.inputValue(),'');assert.equal(await page.getByText('Waiting for the team').isVisible(),true);
  await text.fill('And one more');await send.click();await page.locator('.msg-item').nth(2).waitFor();
  assert.notEqual(sent[2][1].reference,sent[1][1].reference);
  assert.equal(await fits(page),true);await shot(page,'user-talk-'+size);
  // One that takes no more answers has no form.
  await page.evaluate(()=>{location.hash='#/notifications/c2';});await page.getByText('takes no more answers').waitFor();
  assert.equal(await text.isVisible(),false);
  // Contact us, then straight into the new conversation; back to the list.
  // Going back reads the lists at once: what was answered no longer waits for an answer and is not new.
  await page.getByRole('link',{name:'Notifications'}).click();
  await page.locator('.msg-row',{hasText:'Plan'}).filter({hasText:'Waiting for the team'}).waitFor();
  assert.equal(await page.getByRole('heading',{name:'Needs your answer'}).count(),0);
  assert.equal(await page.locator('.msg-row',{hasText:'Plan'}).locator('.badge').count(),0);
  await page.getByRole('button',{name:'Contact us'}).click();
  await page.getByLabel('Subject').fill('Invoice');await page.getByLabel('Your message').fill('Where is it?');await send.click();
  await page.waitForFunction(()=>location.hash==='#/notifications/c3');await page.locator('.msg-item').waitFor();
  await page.getByRole('link',{name:'Notifications'}).click();await page.locator('.msg-row',{hasText:'Invoice'}).waitFor();
  // An answer that arrives while another page is open stays unread until its conversation is on screen again.
  await page.evaluate(()=>{location.hash='#/notifications/c1';});await page.locator('.msg-item').nth(2).waitFor();
  await page.evaluate(()=>{location.hash='#/sessions';});
  Object.assign(db[0],{unread:true,state:'open'});db[0].messages.push({number:20,from:'administrators',text:'Done',created_at:1766700000});sent=[];
  await page.evaluate(()=>window.dispatchEvent(new CustomEvent('v3-messages-changed')));await page.waitForTimeout(400);
  assert.deepEqual(sent,[]);assert.equal(db[0].unread,true);
  await page.evaluate(()=>{location.hash='#/notifications/c1';});await page.getByText('Done',{exact:true}).waitFor();await page.waitForTimeout(200);
  assert.deepEqual(sent,[['/team-messages/c1/read',{number:20}]]);
  // As the administrators' part below expects them.
  db[0].messages.pop();db[0].state='waiting_for_us';
  await page.close();

  // Reply on an entry about the plan: Contact us, with the entry quoted. Other entries have none.
  page=await open('/user#/notifications',async()=>{const {start}=await import('/web/pages/notifications/notifications-page.js');start(document.querySelector('main'));},mobile);
  await page.getByRole('button',{name:'Reply'}).waitFor();assert.equal(await page.getByRole('button',{name:'Reply'}).count(),1);
  assert.equal(await fits(page),true);await shot(page,'user-reply-'+size);await page.getByRole('button',{name:'Reply'}).click();
  assert.equal(await page.getByLabel('Subject').inputValue(),'Plan and billing');assert.equal(await page.getByLabel('Your message').inputValue(),'\u201cYour credit is low.\u201d\n\n');
  // The next Contact us is empty again.
  await page.getByRole('link',{name:'Notifications'}).click();await page.getByRole('button',{name:'Contact us'}).click();assert.equal(await page.getByLabel('Subject').inputValue(),'');
  await page.close();

  // An announcement: read once, answered privately, then a link to that conversation.
  sent=[];page=await open('/user#/notifications/announcement-7',async()=>{const {start}=await import('/web/pages/notifications/notifications-page.js');start(document.querySelector('main'));},mobile);
  await page.locator('.msg-announcement .msg-text').waitFor();assert.equal(await page.locator('h2').filter({hasText:'prices'}).textContent(),'<i>New</i> prices');
  await page.waitForFunction(()=>document.querySelector('.msg-form'));assert.equal(await fits(page),true);await shot(page,'user-announcement-'+size);
  await page.getByLabel('Answer the team privately').fill('Which prices?');await page.getByRole('button',{name:'Send'}).click();
  await page.waitForFunction(()=>location.hash==='#/notifications/c1');
  assert.deepEqual(sent.slice(0,2).map(([p])=>p),['/team-announcements/7/read','/team-announcements/7']);
  await page.evaluate(()=>{location.hash='#/notifications/announcement-7';});await page.getByRole('link',{name:'Open your conversation about this'}).waitFor();
  await page.close();

  // The administrators: by whose turn it is, names, an answer that asks back, closing for good.
  sent=[];page=await open('/admin#/admin/messages',async()=>{const {mountMessages}=await import('/web/admin/pages/messages/messages-page.js');mountMessages(document.querySelector('main'));},mobile);
  await page.getByRole('button',{name:'Waiting for us (2)',pressed:true}).waitFor();assert.equal(await page.locator('.msg-row').count(),2);
  assert.equal(await fits(page),true);await shot(page,'team-list-'+size);
  await page.getByRole('button',{name:'Closed (1)'}).click();await page.getByText('Old question').waitFor();assert.equal(await page.locator('.msg-row').count(),1);
  await page.evaluate(()=>{location.hash='#/admin/messages/c1';});await page.locator('.msg-item').nth(2).waitFor();
  assert.match(await page.locator('.msg-item').nth(1).locator('.msg-about').textContent(),/^Maria Holm · /);
  await page.getByLabel('Answer',{exact:true}).fill('Sure?');await page.getByLabel('Ask for an answer').evaluate(box=>box.click());await page.getByRole('button',{name:'Send'}).click();await page.locator('.msg-item').nth(3).waitFor();
  assert.equal(sent.at(-1)[1].answer_needed,true);assert.equal(await fits(page),true);await shot(page,'team-talk-'+size);
  await page.getByRole('button',{name:'Close conversation'}).click();await page.getByRole('button',{name:'Close, no more answers'}).click();
  await page.getByText('takes no more answers').waitFor();assert.deepEqual(sent.at(-1),['/admin/messages/c1/close',{replies:false}]);
  await page.evaluate(()=>{location.hash='#/admin/messages/to/u1';});await page.getByText('New Message To Maria Holm').waitFor();
  await page.getByLabel('Subject').fill('Hello');await page.getByLabel('Your message').fill('Welcome');await page.getByRole('button',{name:'Send'}).click();
  await page.waitForFunction(()=>location.hash==='#/admin/messages/c4');assert.equal(sent.find(([p])=>p==='/admin/messages')[1].user_id,'u1');

  // Announcements: how many opened it, and a new one to one plan that asks before it goes out.
  await page.evaluate(()=>{location.hash='#/admin/messages';});await page.getByRole('button',{name:'Announcements'}).click();
  await page.getByText('Read by 12 of 40 · 2 answers').waitFor();assert.equal(await page.locator('.announcement i').count(),0);
  assert.equal(await fits(page),true);await shot(page,'team-announcements-'+size);
  await page.getByRole('button',{name:'New announcement'}).click();await page.getByLabel('To').selectOption('pro');
  await page.getByLabel('Subject').fill('Pro news');await page.getByLabel('Text').fill('Hello Pro');await shot(page,'team-announce-'+size);
  sent=[];const dialog=page.getByRole('dialog',{name:'Send to Pro (1 person)?'});
  await page.getByRole('button',{name:'Send'}).click();await dialog.getByRole('button',{name:'Cancel'}).click();await page.getByText('Not sent.').waitFor();
  assert.deepEqual(sent,[]);assert.equal(await page.getByLabel('Text').inputValue(),'Hello Pro');
  await page.getByRole('button',{name:'Send'}).click();await dialog.getByRole('button',{name:'Send'}).click();
  await page.getByText('Read by 0 of 1').waitFor();assert.equal(sent[0][1].tier,'pro');
  await page.close();

  // The pop-up: once per message, not over its own conversation, and a tap opens it.
  page=await open('/user#/sessions',async()=>{window.popup=await import('/web/shell/message-popup.js');},mobile);
  const news=(number,list='messages')=>page.evaluate(([number,list])=>window.popup.newMessage({user_id:'u1'},{messages:{count:0,newest:null},team:null,announcements:{count:0,newest:null},[list]:{count:1,newest:{conversation:'c1',number,subject:'<b>Plan</b>'}}}),[number,list]);
  const popup=page.locator('.notice-pop'),open_=text=>popup.filter({hasText:text}).locator('.notice-pop-open');
  const count=number=>page.waitForFunction(number=>document.querySelectorAll('.notice-pop').length===number,number);
  await news(5);assert.equal(await open_('New message').locator('span').textContent(),'<b>Plan</b>');assert.equal(await fits(page),true);await shot(page,'popup-'+size);
  // A card takes no press until it has settled.
  const settled=()=>page.waitForTimeout(450);await settled();
  await popup.getByRole('button',{name:'Dismiss'}).click();await count(0);await news(5);await page.waitForTimeout(100);assert.equal(await popup.count(),0);
  await news(6);await open_('New message').waitFor();await settled();await open_('New message').click();assert.equal(await page.evaluate(()=>location.hash),'#/notifications/c1');await count(0);
  await news(7);await page.waitForTimeout(100);assert.equal(await popup.count(),0,'its conversation is on screen');
  await news(8,'announcements');await open_('Announcement').waitFor();
  await news(7,'team');await open_('Message for the team').waitFor();await count(2);
  // Two new things in one read: one now, the other with the next read, then nothing more.
  const both=()=>page.evaluate(()=>window.popup.newMessage({user_id:'u1'},{team:null,announcements:{count:1,newest:{number:20,subject:'Prices'}},messages:{count:1,newest:{conversation:'c2',number:21,subject:'Help'}}}));
  await both();await open_('Prices').waitFor();await count(3);assert.equal(await open_('Help').count(),0);
  await both();await open_('Help').waitFor();await both();await page.waitForTimeout(100);await count(4);
  // Switched off on the Notifications page: nothing pops up.
  wishes={message:{popup:false}};await news(30);await page.waitForTimeout(100);await count(4);wishes={};
  await page.close();
 }
 assert.deepEqual(errors,[]);
 console.log('conversations fixture: all scenarios passed');
}finally{await browser?.close();server.close();}
