const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const msg=seq=>({id:'m'+seq,seq});
function fixture(profile={},saved=new Map()) {
  const rows=[],listeners={};
  const inner={get children(){return rows;},querySelectorAll:()=>rows};
  const scroller={scrollTop:0,clientHeight:400,get scrollHeight(){return rows.length*100;},getBoundingClientRect:()=>({top:0}),
    addEventListener(name,fn){listeners[name]=fn;}};
  const row=item=>{const node={dataset:{publicId:item.id,seq:String(item.seq)},remove(){rows.splice(rows.indexOf(node),1);},scrollIntoView(){scroller.scrollTop=rows.indexOf(node)*100;},get isConnected(){return rows.includes(node);},getBoundingClientRect:()=>({top:rows.indexOf(node)*100-scroller.scrollTop,bottom:rows.indexOf(node)*100+100-scroller.scrollTop})};return node;};
  const render=item=>{if(rows.some(node=>node.dataset.publicId===item.id))return;const at=rows.findIndex(node=>Number(node.dataset.seq)>item.seq);rows.splice(at<0?rows.length:at,0,row(item));};
  let paints=0;const storage={getItem:key=>saved.get(key)??null,setItem:(key,value)=>saved.set(key,value),removeItem:key=>saved.delete(key)};
  const context={AbortController,setTimeout:fn=>{listeners.timer=fn;return 1;},clearTimeout(){},Number,Math,String};
  vm.createContext(context);
  vm.runInContext(fs.readFileSync(__dirname+'/transcript-window.js','utf8').replace('export function','function'),context);
  const api=context.mountTranscriptWindow({scroller,inner,getProfile:()=>({transcript_window:{messages_above:3,messages_below:2,load_more_step:2,load_threshold_px:150,...profile}}),render,paint:()=>paints++,storage});
  return {api,rows,scroller,saved,scroll:top=>{scroller.scrollTop=top;listeners.scroll();},reader:()=>listeners.wheel(),flushSave:()=>listeners.timer?.(),paints:()=>paints,seqs:()=>rows.map(node=>Number(node.dataset.seq))};
}
const history=n=>Array.from({length:n},(_,i)=>msg(i+1));
test('opens on the newest messages and repaints activity once',()=>{
  const f=fixture();assert.equal(f.api.open('s',history(20)),null);assert.deepEqual(f.seqs(),[18,19,20]);assert.equal(f.paints(),1);
});
test('disabled window draws every message',()=>{
  const f=fixture({enabled:false});f.api.open('s',history(8));assert.equal(f.rows.length,8);
});
test('restores the saved position with rows above and below',()=>{
  const f=fixture({},new Map([['webagent.chat.position.s','10']]));const row=f.api.open('s',history(20));
  assert.deepEqual(f.seqs(),[7,8,9,10,11,12]);assert.equal(row.dataset.seq,'10');
});
test('a saved position near the end still lands instead of opening at the tail',()=>{
  const f=fixture({},new Map([['webagent.chat.position.s','18']]));const row=f.api.open('s',history(20));
  assert.deepEqual(f.seqs().slice(-1),[20]);assert.equal(row?.dataset.seq,'18');
});
test('remember_position false ignores a saved position',()=>{
  const f=fixture({remember_position:false},new Map([['webagent.chat.position.s','10']]));assert.equal(f.api.open('s',history(20)),null);assert.deepEqual(f.seqs(),[18,19,20]);
});
test('scrolling up loads older rows, keeps the offset, and trims the far side',()=>{
  const f=fixture();f.api.open('s',history(30));f.scroll(100);assert.deepEqual(f.seqs(),[26,27,28,29,30]);assert.equal(f.scroller.scrollTop,300);
  for(let i=0;i<4;i++)f.scroll(100);assert.equal(f.rows.length,9);assert.equal(f.seqs()[0],18);
});
test('scrolling down loads newer rows when opened mid-history',()=>{
  const f=fixture({},new Map([['webagent.chat.position.s','10']]));f.api.open('s',history(20));f.scroll(f.scroller.scrollHeight-400);assert.deepEqual(f.seqs().slice(-2),[13,14]);
});
test('live messages render at the tail but wait while the reader is in older history',()=>{
  const f=fixture();f.api.open('s',history(10));assert.equal(f.api.accept(msg(11)),true);assert.equal(f.api.accept(msg(2)),false);assert.equal(f.api.accept(msg(11)),true);
  const g=fixture({},new Map([['webagent.chat.position.s','3']]));g.api.open('s',history(20));assert.equal(g.api.accept(msg(21)),false);assert.equal(g.api.accept(msg(4)),true);
});
test('saves the first visible message and clears it at the latest message',()=>{
  const f=fixture({load_threshold_px:10},new Map([['webagent.chat.position.s','10']]));f.api.open('s',history(20));f.reader();f.scroll(150);f.flushSave();assert.equal(f.saved.get('webagent.chat.position.s'),'8:50','the message and how far into it');
  const g=fixture({load_threshold_px:10});g.api.open('s',history(10));g.reader();g.scroll(g.scroller.scrollHeight-400);g.flushSave();assert.equal(g.saved.has('webagent.chat.position.s'),false);
});
test('restores the spot inside a long message, not just its top',()=>{
  const f=fixture({},new Map([['webagent.chat.position.s','10:60']]));const row=f.api.open('s',history(20));
  f.api.land(row);assert.equal(f.scroller.scrollTop,360);
});
test('the chat\'s own scrolls do not move the saved place',()=>{
  const f=fixture({load_threshold_px:10},new Map([['webagent.chat.position.s','10']]));f.api.open('s',history(20));f.scroll(150);f.flushSave();
  assert.equal(f.saved.get('webagent.chat.position.s'),'10');
});
test('switching sessions writes a pending save at once',()=>{
  const f=fixture({load_threshold_px:10},new Map([['webagent.chat.position.s','10']]));f.api.open('s',history(20));f.reader();f.scroll(150);
  f.api.flush();assert.equal(f.saved.get('webagent.chat.position.s'),'8:50');
});
test('sending a message forgets the saved place',()=>{
  const f=fixture({},new Map([['webagent.chat.position.s','10']]));f.api.open('s',history(20));f.api.forget();assert.equal(f.saved.has('webagent.chat.position.s'),false);
});
test('rows that arrive before open wait for the window instead of drawing everything',()=>{
  const f=fixture();for(const item of history(12))assert.equal(f.api.accept(item),false);assert.equal(f.rows.length,0);
  f.api.open('s',history(10));assert.deepEqual(f.seqs(),[10,11,12]);
});
// A chat opened by its tail: the server holds messages 1..(first-1); each load() returns the next 10 below.
function server(first){
  const calls={n:0};let below=first;
  const source={has:()=>below>1,load:async()=>{calls.n++;const from=Math.max(1,below-10),rows=[];for(let s=from;s<below;s++)rows.push(msg(s));below=from;return rows;}};
  return {source,calls};
}
const tick=()=>new Promise(resolve=>setImmediate(resolve));
test('at the oldest loaded row, scrolling up asks the server once and keeps the reading place',async()=>{
  const f=fixture(),{source,calls}=server(31);f.api.setOlder(source);
  const tail=Array.from({length:3},(_,i)=>msg(31+i));f.api.open('s',tail);assert.deepEqual(f.seqs(),[31,32,33]);
  assert.equal(f.api.hasEarlier(),true,'older rows on the server count as earlier');
  f.scroll(100);f.scroll(100);await tick();
  assert.equal(calls.n,1,'one request at a time');
  assert.deepEqual(f.seqs(),[29,30,31,32,33]);assert.equal(f.scroller.scrollTop,300,'the first visible row stays in place');
  // The rest of the page is in memory: the next steps draw from it without asking again.
  f.scroll(100);await tick();assert.equal(calls.n,1);assert.equal(f.seqs()[0],27);
});
test('a saved place older than the loaded part opens at the end; one inside it is honoured',()=>{
  const tail=Array.from({length:10},(_,i)=>msg(31+i));
  const f=fixture({},new Map([['webagent.chat.position.s','5']]));f.api.setOlder(server(31).source);
  assert.equal(f.api.open('s',tail),null);assert.deepEqual(f.seqs(),[38,39,40]);
  assert.equal(f.saved.get('webagent.chat.position.s'),'5','the saved place is kept until the reader scrolls');
  const g=fixture({},new Map([['webagent.chat.position.s','35']]));g.api.setOlder(server(31).source);
  assert.equal(g.api.open('s',tail).dataset.seq,'35');
});
test('a saved place older than the loaded part loads older pages until it is reached and lands there',async()=>{
  const tail=Array.from({length:10},(_,i)=>msg(31+i)),{source,calls}=server(31);
  const f=fixture({},new Map([['webagent.chat.position.s','5']]));f.api.setOlder(source);
  f.api.open('s',tail);for(let i=0;i<6;i++)await tick();
  assert.equal(calls.n,3);assert.deepEqual(f.seqs(),[2,3,4,5,6,7]);assert.equal(f.scroller.scrollTop,300);
});
test('with the window off, the top of the history loads the next page and draws it all',async()=>{
  const f=fixture({enabled:false}),{source,calls}=server(21);f.api.setOlder(source);
  f.api.open('s',Array.from({length:5},(_,i)=>msg(21+i)));assert.equal(f.rows.length,5);
  f.scroll(0);await tick();assert.equal(calls.n,1);assert.deepEqual(f.seqs(),[11,12,13,14,15,16,17,18,19,20,21,22,23,24,25]);
});
test('a whole chat (nothing on the server) never asks',async()=>{
  const f=fixture(),calls={n:0};f.api.setOlder({has:()=>false,load:async()=>{calls.n++;return [];}});
  f.api.open('s',history(3));f.scroll(0);await tick();assert.equal(calls.n,0);assert.equal(f.api.hasEarlier(),false);
});
test('older pages from the server keep the drawn rows within the window size',async()=>{
  const f=fixture(),{source}=server(31);f.api.setOlder(source);
  f.api.open('s',Array.from({length:7},(_,i)=>msg(31+i)));
  let most=0;
  for(let i=0;i<40;i++){f.scroll(100);await tick();most=Math.max(most,f.rows.length);}
  assert.equal(f.seqs()[0],1);assert.equal(most,9,'above 3 + below 2 + two steps of 2');
});
test('remove drops a drawn row, keeps the first visible row in place and repaints',()=>{
  const f=fixture();f.api.open('s',history(20));const before=f.paints();
  assert.equal(f.api.remove(['m19']),true);assert.deepEqual(f.seqs(),[18,20]);assert.equal(f.paints(),before+1);
  // The window's memory lost it too: scrolling up and back draws it no more.
  for(let i=0;i<10;i++)f.scroll(0);for(let i=0;i<10;i++)f.scroll(f.scroller.scrollHeight);assert.ok(!f.seqs().includes(19));
});
test('remove of a row above the window shifts it; an unknown id does nothing',()=>{
  const f=fixture();f.api.open('s',history(20));
  assert.equal(f.api.remove(['m5','nope']),false);assert.deepEqual(f.seqs(),[18,19,20]);
  for(let i=0;i<20;i++)f.scroll(0);assert.ok(!f.seqs().includes(5));assert.ok(f.seqs().includes(4)&&f.seqs().includes(6));
});
