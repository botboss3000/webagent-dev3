// The state of who is in a chat (people-state.js) and Request help drawn from it (sharing.js).
const {test,before,mock}=require('node:test'),assert=require('node:assert/strict');
class Node{constructor(tag){this.tag=tag;this.children=[];this.dataset={};this.attributes={};this.hidden=false;this.disabled=false;this.value='';}append(...nodes){this.children.push(...nodes);}prepend(...nodes){this.children.unshift(...nodes);}replaceChildren(...nodes){this.children=nodes;}setAttribute(k,v){this.attributes[k]=v;}remove(){this.removed=true;}focus(){this.focused=true;}}
let state,sharing;
before(async()=>{globalThis.document={visibilityState:'visible',createElement:tag=>new Node(tag)};globalThis.location={origin:'https://dev.webagent.live'};
 state=await import('./people-state.js');sharing=await import('./sharing.js');});
const answer=(over={})=>({policy:{shareable:true,help:true},access:{can_send:true,can_control:true,can_invite:true,observer:false},help:{status:'none'},invitations:[],
 people:{revision:1,last_seq:4,unread:0,joined_can_invite:false,shown:false},...over});
const flush=()=>new Promise(setImmediate);

test('the buttons show only for what the server allows, and nothing it did not say',()=>{
 const view=over=>state.headerView(answer(over)),owner=answer().access,people=answer().people;
 assert.deepEqual(view({}),{share:true,people:false,unread:0},'an unshared chat of its owner');
 assert.deepEqual(view({people:{...people,shown:true,unread:3}}),{share:true,people:true,unread:3});
 assert.deepEqual(view({access:{...owner,can_control:false,can_invite:false}}),{share:false,people:true,unread:0},'somebody who joined');
 assert.equal(view({access:{can_send:false,can_control:false,can_invite:false,observer:true}}).people,false,'an administrator who looks is not in the chat');
 for(const bad of [null,undefined,{},{access:{can_invite:'yes'}},{people:'x',access:{}},{people:{shown:'true',unread:9}},{access:{can_control:false}}])
  assert.deepEqual(state.headerView(bad),{share:false,people:false,unread:0},JSON.stringify(bad));
 for(const unread of [-1,1.5,'4',null])assert.equal(view({people:{...people,shown:true,unread}}).unread,0);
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

async function setup(client){const area=new Node('area'),people=state.createPeopleState({client});
 const shared=sharing.mountSharedChat({statusHost:area,client,people,guard:fn=>fn});
 return {area,people,help:shared.controls.request_help,shared,status:area.children[0],end(){people.destroy();shared.destroy();}};}

test('only Request help is left for the session shelf, and an observer has no actions',async()=>{
 const current=answer({access:{observer:true,can_send:false,can_control:false,can_invite:false}}),f=await setup({sharing:async()=>current});
 await f.people.open('observed');assert.deepEqual(Object.keys(f.shared.controls),['request_help']);assert.equal(f.help.disabled,true);
 assert.match(f.status.textContent,/read only/);assert.equal(f.shared.toggle,undefined,'no panel and no agent switch of its own');f.end();assert.equal(f.status.removed,true);
});

test('help request becomes waiting state, second action cancels',async()=>{
 let current=answer(),requested=0,cancelled=0;const f=await setup({sharing:async()=>current,help:async()=>{requested++;current=answer({help:{status:'pending'}});},cancelHelp:async()=>{cancelled++;current=answer({help:{status:'cancelled'}});}});
 await f.people.open('a');await f.help.onclick();assert.match(f.status.textContent,/Waiting for user to join/);assert.equal(f.help.textContent,'Cancel help request');
 await f.help.onclick();assert.deepEqual([requested,cancelled],[1,1]);assert.equal(f.help.textContent,'Request help');f.end();
});

test('the messages learn who is who only in a chat with others',()=>{
 assert.equal(state.readersView(null),null);assert.equal(state.readersView(answer()),null,'an unshared chat stays as it is');
 const people=answer().people,participants=[{user_id:'o',display_name:'Ann',role:'owner',you:true},{user_id:'g',display_name:'Bo',role:'joined',guest:true},{user_id:'s',display_name:'Cy',role:'staff'}];
 assert.deepEqual(state.readersView(answer({people:{...people,shown:true},participants})),{reader:'o',people:{o:{name:'Ann',guest:false,staff:false},g:{name:'Bo',guest:true,staff:false},s:{name:'Cy',guest:false,staff:true}}});
 assert.equal(state.readersView(answer({people:{...people,shown:true}})).reader,null,'not known yet');
});
