// The state of who is in a chat (people-state.js) and what the Request help panel says for it (help-panel.js).
const {test,before,mock}=require('node:test'),assert=require('node:assert/strict');
let state,panel;
before(async()=>{globalThis.document=Object.assign(new EventTarget(),{visibilityState:'visible'});globalThis.location={origin:'https://dev.webagent.live'};
 state=await import('./people-state.js');globalThis.window=globalThis;globalThis.addEventListener||=()=>{};panel=await import('./help-panel.js');});
const answer=(over={})=>({policy:{shareable:true,help:true},access:{can_send:true,can_control:true,can_invite:true},help:{status:'none'},invitations:[],
 people:{revision:1,last_seq:4,unread:0,joined_can_invite:false,shown:false},...over});
const flush=()=>new Promise(setImmediate);

test('the buttons show only for what the server allows, and nothing it did not say',()=>{
 const view=over=>state.headerView(answer(over)),owner=answer().access,people=answer().people;
 assert.deepEqual(view({}),{share:true,people:false,help:'',unread:0},'an unshared chat of its owner');
 assert.deepEqual(view({people:{...people,shown:true,unread:3}}),{share:true,people:true,help:'',unread:3});
 assert.deepEqual(view({access:{...owner,can_control:false,can_invite:false}}),{share:false,people:true,help:'',unread:0},'somebody who joined');
 for(const bad of [null,undefined,{},{access:{can_invite:'yes'}},{people:'x',access:{}},{people:{shown:'true',unread:9}},{access:{can_control:false}},{staff:{can_ask:'yes'},help:{status:7}}])
  assert.deepEqual(state.headerView(bad),{share:false,people:false,help:'',unread:0},JSON.stringify(bad));
 for(const unread of [-1,1.5,'4',null])assert.equal(view({people:{...people,shown:true,unread}}).unread,0);
});

test('Request help shows while it can be asked for or a request is open, and says how that stands',()=>{
 const help=(status,can_ask)=>state.headerView(answer({staff:{can_ask},help:{status}})).help;
 for(const status of ['none','closed','cancelled','expired'])assert.deepEqual([help(status,true),help(status,false)],['ask',''],status);
 for(const [status,shown] of [['asking','ask'],['pending','asked'],['taken','joined']])assert.deepEqual([help(status,true),help(status,false)],[shown,shown],status);
});

test('an answer overtaken by another chat or a newer read is dropped',async()=>{
 const waiting=[],client={sharing:id=>new Promise((resolve,reject)=>waiting.push({id,resolve,reject}))},seen=[];
 const people=state.createPeopleState({client});people.subscribe(data=>seen.push(data?.mark));
 const first=people.open('a'),second=people.open('b');
 waiting[1].resolve({mark:'b1'});await second;
 waiting[0].resolve({mark:'a'});await first;
 assert.equal(people.data.mark,'b1');
 const older=people.refresh(),newer=people.refresh();
 waiting[3].resolve({mark:'b3'});await newer;waiting[2].reject(Error('late'));await older;
 assert.equal(people.data.mark,'b3');
 const last=people.refresh();people.disconnect();waiting[4].resolve({mark:'b4'});await last;
 assert.equal(people.data,null);assert.ok(!seen.includes('a')&&!seen.includes('b4'));people.destroy();
});

test('a refused read empties the state, another failure keeps it',async()=>{
 let fail=null;const people=state.createPeopleState({client:{sharing:async()=>{if(fail)throw fail;return answer();}}});
 await people.open('a');fail=Object.assign(Error('offline'),{status:502});await assert.rejects(people.refresh(),/offline/);assert.ok(people.data);
 fail=Object.assign(Error('Session not found'),{status:404});await assert.rejects(people.refresh());assert.equal(people.data,null);people.destroy();
});

test('the stream and the timer read again only when there is a reason',async()=>{
 mock.timers.enable({apis:['setInterval']});
 try{
  let reads=0;const people=state.createPeopleState({client:{sharing:async()=>{reads++;return answer();}}});
  await people.open('a');people.noticed(undefined);people.noticed({revision:1,last_seq:4});assert.equal(reads,1);
  people.noticed({revision:1,last_seq:5});await flush();assert.equal(reads,2);
  mock.timers.tick(15000);await flush();assert.equal(reads,3);
  document.visibilityState='hidden';mock.timers.tick(15000);await flush();assert.equal(reads,3);document.visibilityState='visible';
  people.destroy();mock.timers.tick(30000);await flush();assert.equal(reads,3);
 }finally{mock.timers.reset();}
});

test('behind a closed window nothing is read; opening it reads once',async()=>{
 mock.timers.enable({apis:['setInterval']});
 try{
  let reads=0;const surface={dataset:{embedVisible:'false'}},show=visible=>{surface.dataset.embedVisible=String(visible);document.dispatchEvent(new Event('v3:chat-visibility'));};
  const people=state.createPeopleState({surface,client:{sharing:async()=>{reads++;return answer();}}});
  await people.open('a');people.noticed({revision:2,last_seq:4});mock.timers.tick(15000);await flush();
  assert.deepEqual([reads,people.session,people.data,state.chatShown(surface)],[0,'a',null,false]);
  show(true);await flush();show(true);await flush();assert.equal(reads,1);assert.ok(people.data);assert.equal(state.chatShown(surface),true);
  show(false);mock.timers.tick(15000);await flush();assert.equal(reads,1);
  people.noticed({revision:2,last_seq:4});await flush();assert.equal(reads,2,'a change it is told of is read at once');
  people.destroy();show(true);await flush();assert.equal(reads,2);
 }finally{mock.timers.reset();}
});

test('the messages learn who is who only in a chat with others',()=>{
 assert.equal(state.readersView(null),null);assert.equal(state.readersView(answer()),null,'an unshared chat stays as it is');
 const people=answer().people,participants=[{user_id:'o',display_name:'Ann',role:'owner',you:true},{user_id:'g',display_name:'Bo',role:'joined',guest:true},{user_id:'s',display_name:'Cy',role:'staff'}];
 assert.deepEqual(state.readersView(answer({people:{...people,shown:true},participants})),{reader:'o',people:{o:{name:'Ann',guest:false,staff:false},g:{name:'Bo',guest:true,staff:false},s:{name:'Cy',guest:false,staff:true}}});
 assert.equal(state.readersView(answer({people:{...people,shown:true}})).reader,null,'not known yet');
});

test('the stream names the help request: a change is read once, also when this reader is not told about it',async()=>{
 let reads=0,help={status:'none'};const people=state.createPeopleState({client:{sharing:async()=>{reads++;return answer({help});}}});
 await people.open('a');people.noticed(null,{status:'none'});people.noticed(null,null);people.noticed(null,undefined);assert.equal(reads,1);
 help={id:'h',status:'pending'};people.noticed(null,help);await flush();assert.deepEqual([reads,people.data.help.status],[2,'pending']);
 people.noticed(null,{id:'h',status:'pending'});assert.equal(reads,2);
 people.noticed(null,{id:'h',status:'taken'});await flush();people.noticed(null,{id:'h',status:'taken'});await flush();assert.equal(reads,3,'the answer still says pending');
 people.destroy();
});

test('Request help says how the chat and its request stand',()=>{
 const owner={user_id:'o',display_name:'Ann',role:'owner',you:true},joined=[{...owner,you:false},{user_id:'g',display_name:'Bo',role:'joined',you:true}];
 const staff=over=>({available:true,closed:false,private:false,can_ask:true,may_open:true,can_close:true,open_days:7,...over});
 const view=(over={},more={})=>panel.helpView(answer({participants:[owner],staff:staff(over),...more}),'Shop');
 const any="The team behind Shop can join this chat at any time. You'll see it when someone does.",none="The team can't open this chat unless you ask for help.";
 const [open,priv,closed]=["Ask a person from the team behind Shop to join this chat. They can read all of it and write here.",
  "This chat is private. If you ask for help, the team behind Shop can open this one chat and read all of it. It becomes private again when the request is closed.",
  "You removed the team from this chat. If you ask for help, they can join and read all of it again."];
 assert.deepEqual(view(),{text:[open],press:{does:'ask',label:'Request help'},foot:any});
 assert.deepEqual(view({private:true}),{text:[priv],press:{does:'open',label:'Open this chat and request help'},foot:none});
 assert.deepEqual(view({closed:true}),{text:[closed],press:{does:'open',label:'Let them in and request help'},foot:''});
 assert.deepEqual(view({private:true,may_open:false},{participants:joined}),{text:['Only Ann can let the team into this chat.'],press:null,foot:''});
 const gone="Nobody joined within 7 days. You can ask again.";
 assert.deepEqual(view({},{help:{status:'expired'}}),{text:[gone],press:{does:'ask',label:'Request help'},foot:any});
 assert.deepEqual(view({private:true},{help:{status:'expired'}}),{text:[gone,priv],press:{does:'open',label:'Open this chat and request help'},foot:none},'a private chat is never opened without saying so');
 const pending=view({},{help:{status:'pending',requested_at:5}});
 assert.match(pending.text[0],/^Help asked .+\. The team was alerted\. You'll see it here when someone joins\.$/);assert.deepEqual(pending.press,{does:'end',label:'Cancel request'});
 assert.equal(view({can_close:false},{help:{status:'pending',requested_at:5}}).press,null);
 const taken=view({private:true},{help:{status:'taken',taken_at:5,taken_by:{user_id:'s',display_name:'Eve'}}});
 assert.match(taken.text[0],/^Eve from the team joined .+\.$/);assert.equal(taken.text[1],'This chat becomes private again when you close the request.');assert.equal(taken.press.label,'Close request');
 assert.match(view({},{help:{status:'taken',taken_at:5,taken_by:null}}).text[0],/^Someone from the team joined/);
 assert.equal(view({can_ask:false}),null);
 assert.equal(view({},{participants:[{...owner,you:false},{user_id:'s',role:'staff',you:true}]}),null,'staff do not ask staff');
});
