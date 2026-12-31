const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const tick=()=>new Promise(setImmediate);
async function moduleAt(file,globals={}){const context=vm.createContext({...globals});const read=name=>new vm.SourceTextModule(fs.readFileSync(path.join(__dirname,name),'utf8'),{context,initializeImportMeta:meta=>{meta.url='https://app.test/web/chat/widget/'+name}});const module=read(file);
 // A website loads the widget's files alone, so they may import only each other.
 const linked=new Map();await module.link(name=>{if(file!=='window.js'&&file!=='launcher-look.js'||!/^\.\/launcher-[a-z]+\.js$/.test(name))throw Error('Unexpected dependency '+name);if(!linked.has(name))linked.set(name,read(name.slice(2)));return linked.get(name)});await module.evaluate();return module.namespace;}
test('a side panel keeps the owner width, leaves the page its room or covers it, and holds a dragged width to both',async()=>{
 const {panelBox}=await moduleAt('window.js');const at=(panel,own,width)=>{const {side,width:w,pushes}=panelBox({panel},own,width);return [side,w,pushes]};
 const base={side:'right',width:400,width_unit:'px',min_width:300,make_room:'push',page_min_width:700};
 assert.deepEqual(at(base,null,1440),['right',400,true]);
 assert.deepEqual(at({...base,side:'left',width:30,width_unit:'%'},null,1500),['left',450,true]);
 assert.deepEqual(at(base,null,1099),['right',400,false],'one pixel short of the page minimum');
 assert.deepEqual(at({...base,make_room:'over'},null,1440),['right',400,false]);
 assert.deepEqual(at(base,5000,1440),['right',740,true],'a drag stops where the page keeps 700');
 assert.deepEqual(at(base,10,1440),['right',300,true]);
 assert.deepEqual(at(base,5000,1000),['right',952,false],'covering, a strip of the page stays in view');
 assert.deepEqual(at(undefined,null,1440),['right',400,true],'an older descriptor without panel settings');
});
test('a side panel always has a close button; a header with its own keeps it',async()=>{
 const {withPanelClose}=await moduleAt('window.js');const rows=files=>JSON.parse(JSON.stringify(withPanelClose(files)['chat-header.json'].rows));
 assert.deepEqual(rows({'chat-header.json':{rows:[{left:[],center:[],right:['session-title']},{left:['mode']}]}}),[{left:[],center:[],right:['session-title','window-close']},{left:['mode']}]);
 assert.deepEqual(rows({'chat-header.json':{rows:[]}}),[{right:['window-close']}]);
 const own={'chat-header.json':{rows:[{left:['window-close']}]}};assert.equal(withPanelClose(own),own);
 const none={};assert.equal(withPanelClose(none),none);
});
test('a window size may be a share of the viewport',async()=>{
 const {clampGeometry}=await moduleAt('window.js');const r=clampGeometry({},{window:{width:50,width_unit:'%',height:70,height_unit:'%'}},{width:1200,height:1000});assert.equal(r.width,600);assert.equal(r.height,700);
 assert.equal(clampGeometry({},{window:{width:10,width_unit:'%'}},{width:1200,height:1000}).width,300,'never under the minimum');
});
test('restored and resized widget stays within viewport',async()=>{const {clampGeometry}=await moduleAt('window.js');const r=clampGeometry({x:-900,y:9000,width:9999,height:9999},{},{width:1024,height:768});assert.equal(r.x,8);assert.equal(r.y,8);assert.equal(r.width,1008);assert.equal(r.height,752);});
test('narrow widget uses available width; profile enforces minimums',async()=>{const {clampGeometry}=await moduleAt('window.js');const narrow=clampGeometry({width:440},{},{width:360,height:640});assert.equal(narrow.width,328);assert.equal(narrow.x,16);assert.equal(clampGeometry({height:9999},{},{width:375,height:812}).height,650);const r=clampGeometry({width:10,height:10},{window:{min_width:350,min_height:400}},{width:1000,height:800});assert.equal(r.width,350);assert.equal(r.height,400);});
test('unset (null) window values keep the defaults: the server sends null for radius, background and sizes it does not set',async()=>{
 const {applyWindowStyle,clampGeometry}=await moduleAt('window.js',{CSS:{supports:()=>true}});
 const props=new Map(),shell={style:{borderRadius:'',setProperty:(k,v)=>props.set(k,v),removeProperty:k=>props.delete(k)}};
 applyWindowStyle(shell,{window:{radius:null,background:null,theme:null}});assert.equal(shell.style.borderRadius,'');assert.equal(props.size,0);
 applyWindowStyle(shell,{window:{radius:0}});assert.equal(shell.style.borderRadius,'0px','an explicit 0 is a square corner');
 const r=clampGeometry({},{window:{width:null,height:null,min_width:null,min_height:null}},{width:1024,height:768});assert.equal(r.width,440);assert.equal(r.height,620);
});
test('the host resolves a {light, dark} pair by the visitor theme without importing anything else',async()=>{const {themedProfile}=await moduleAt('window.js');const doc={window:{background:{light:'#fff',dark:'#123456'},radius:null,width:440},launcher:{accent:{light:'#d00',dark:'#0d0'},shape:{$none:true}},list:[{light:'a',dark:'b'}]};const dark=themedProfile(doc,false);assert.equal(dark.window.background,'#123456');assert.equal(dark.window.radius,null);assert.equal(dark.window.width,440);assert.equal(dark.launcher.accent,'#0d0');assert.equal(dark.launcher.shape,null);assert.equal(dark.list[0],'b');assert.equal(themedProfile(doc,true).window.background,'#fff');assert.deepEqual(doc.window.background,{light:'#fff',dark:'#123456'});});
test('window radius and background style the shell; invalid values keep stylesheet defaults',async()=>{
 const {applyWindowStyle}=await moduleAt('window.js',{CSS:{supports:(property,value)=>property==='color'&&/^#[0-9a-f]{6}$/i.test(value)}});
 const props=new Map(),shell={style:{borderRadius:'',setProperty:(k,v)=>props.set(k,v),removeProperty:k=>props.delete(k)}};
 applyWindowStyle(shell,{window:{radius:28,background:'#F4F3F0'}});assert.equal(shell.style.borderRadius,'28px');assert.equal(props.get('--bg-1'),'#F4F3F0');assert.equal(props.get('--bg-elev'),'#F4F3F0');
 applyWindowStyle(shell,{window:{radius:999,background:'url(x)'}});assert.equal(shell.style.borderRadius,'64px');assert.equal(props.size,0);
 applyWindowStyle(shell,{window:{}});assert.equal(shell.style.borderRadius,'');
});
test('authenticated SSE handles split Unicode, named events and closes',async()=>{
 let controller,options;const stream=new ReadableStream({start(c){controller=c}});const {createFetchStream}=await moduleAt('../core/fetch-stream.js',{TextDecoder,AbortController,queueMicrotask,setTimeout,clearTimeout,fetch:()=>{throw Error('Unexpected default fetch')}});
 const events=[];const source=createFetchStream('/events',{headers:()=>({Authorization:'Bearer test-only'}),fetchFn:async(url,o)=>{options=o;return {ok:true,body:stream}}});source.onmessage=e=>events.push(e.data);source.addEventListener('session_updated',e=>events.push('meta:'+e.data));await tick();
 const bytes=new TextEncoder().encode('id: 8\r\ndata: {"text":"🙂"}\r\n\r\nevent: session_updated\ndata: {}\n\n');for(const b of bytes)controller.enqueue(new Uint8Array([b]));await tick();
 assert.deepEqual(events,['{"text":"🙂"}','meta:{}']);assert.equal(options.credentials,'omit');assert.equal(options.headers.Authorization,'Bearer test-only');source.close();assert.equal(options.signal.aborted,true);
});
test('stream reconnect sends last-event ID without query credentials',async()=>{
 let attempt=0,timer;const options=[];const {createFetchStream}=await moduleAt('../core/fetch-stream.js',{TextDecoder,AbortController,queueMicrotask,fetch(){},setTimeout:fn=>{timer=fn;return 1},clearTimeout(){}});
 const source=createFetchStream('/events?after=0',{headers:()=>({Authorization:'Bearer test-only'}),fetchFn:async(url,o)=>{options.push({url,...o});if(++attempt===1)return {ok:true,body:new ReadableStream({start(c){c.enqueue(new TextEncoder().encode('id: 9\ndata: {}\n\n'));c.close()}})};return {ok:true,body:new ReadableStream({start(){}})}}});await tick();assert.equal(typeof timer,'function');timer();await tick();assert.equal(options[1].headers['Last-Event-ID'],'9');assert.equal(options[1].url,'/events?after=0');source.close();
});

test('head loader waits for the body and respects an already mounted widget',()=>{
 let ready;const document={body:null,currentScript:{dataset:{agent:'fixture'}},addEventListener(name,fn,options){assert.equal(name,'DOMContentLoaded');assert.equal(options.once,true);ready=fn;}};const window={};vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../../embed/loader.js'),'utf8'),{document,window});assert.equal(typeof ready,'function');assert.equal(window.WebAgentWidget,undefined);const existing={};window.WebAgentWidget=existing;ready();assert.equal(window.WebAgentWidget,existing);
});

test('embedded window keeps its iframe mounted once across open, minimize and close',async()=>{
 let attachments=0,panel;class Node{
 constructor(){this.children=[];this.parentNode=null;this.style={setProperty(){},removeProperty(){}};this.dataset={};}
 append(...nodes){for(const n of nodes){if(n===panel)attachments++;n.remove();this.children.push(n);n.parentNode=this;}}
 before(n){if(this.parentNode)this.parentNode.insertBefore(n,this);}
 insertBefore(n,next){n.remove();const i=this.children.indexOf(next);this.children.splice(i<0?this.children.length:i,0,n);n.parentNode=this;}
 remove(){if(this.parentNode){const a=this.parentNode.children;a.splice(a.indexOf(this),1);this.parentNode=null;}}
 setAttribute(){}addEventListener(){}focus(){} }
 const body=new Node();panel=new Node();const document={body,activeElement:body,createElement:()=>new Node(),createComment:()=>new Node()};const window={innerWidth:1000,innerHeight:800,addEventListener(){},removeEventListener(){}};
 const {createFloatingChat}=await moduleAt('window.js',{document,window,innerWidth:1000,innerHeight:800,localStorage:{getItem:()=>null,setItem(){}},setTimeout:()=>1,clearTimeout(){},requestAnimationFrame:(f)=>f()});const shell=createFloatingChat({panel,embedded:true});assert.equal(attachments,1);shell.open();shell.minimize();shell.open();shell.close();shell.open();assert.equal(attachments,1);assert.equal(panel.parentNode.className,'wa-chat-window-content');
 // The first open waits, invisible, for the chat's card look; the look reveals it.
 const card=panel.parentNode.parentNode;assert.equal(card.style.visibility,'hidden');shell.handle({action:'look',radius:'24px',shadow:''});assert.equal(card.style.visibility,'');assert.equal(card.style.borderRadius,'24px');
 // A card with four different corners clips the window to all four.
 shell.handle({action:'look',radius:'6px 6px 22px 22px',shadow:''});assert.equal(card.style.borderRadius,'6px 6px 22px 22px');
 // A framed chat's grip places a drag area on the window's own page; a new report replaces it.
 shell.handle({action:'zones',rects:[{x:10,y:12,w:34,h:34}]});const zone=()=>panel.parentNode.children.filter(n=>n.className==='wa-chat-drag-zone');assert.equal(zone().length,1);assert.equal(zone()[0].style.left,'10px');shell.handle({action:'zones',rects:[]});assert.equal(zone().length,0);
 // Move window runs on the window's own page: a sheet over everything takes the pointer.
 shell.handle({action:'move-mode'});assert.equal(body.children.filter(n=>n.className==='wa-chat-move-sheet').length,1);
 // No bar of its own: the chat header carries move, minimize and close.
 const win=panel.parentNode.parentNode;assert.ok(!win.children.some(n=>n.className==='wa-chat-window-bar'));assert.equal(win.children.filter(n=>n.className==='wa-chat-window-content').length,1);shell.destroy();
});

test('lost popup notification recovers with one in-flight redemption',async()=>{
 let tick,resolve,count=0,connected=0,cleared=0;const {watchAuthorization}=await moduleAt('../../embed/auth-handoff.js');const watcher=watchAuthorization({redeem:()=>{count++;return new Promise(r=>resolve=r)},connected:()=>connected++,ended:()=>assert.fail('Unexpected cancellation'),isClosed:()=>false,isExpired:()=>false,setIntervalFn:fn=>{tick=fn;return 1},clearIntervalFn:()=>cleared++});for(let i=0;i<10;i++)tick();const fast=watcher.complete();await tickAsync();assert.equal(count,1);resolve({});await fast;tick();assert.equal(connected,1);assert.equal(cleared,1);assert.equal(count,1);
 function tickAsync(){return new Promise(setImmediate)}
});
test('cancelled popup stops polling after final failed redemption',async()=>{
 let tick,ended=0,count=0;const {watchAuthorization}=await moduleAt('../../embed/auth-handoff.js');watchAuthorization({redeem:async()=>{count++;throw Error('Not authorized')},connected:()=>assert.fail('Unexpected connection'),ended:()=>ended++,isClosed:()=>true,isExpired:()=>false,setIntervalFn:fn=>{tick=fn;return 1},clearIntervalFn(){}});tick();await new Promise(setImmediate);tick();assert.equal(count,1);assert.equal(ended,1);
});
test('Connect messages count only from the expected window on this origin',async()=>{
 const {HANDOFF,handoffMessage}=await moduleAt('../../embed/auth-handoff.js');const popup={},other={},origin='https://dev.example';
 const message=(data,source=popup,from=origin)=>handoffMessage({data,source,origin:from},popup,origin);
 assert.deepEqual(message({namespace:HANDOFF,type:'ready'}),{namespace:HANDOFF,type:'ready'});
 assert.equal(message({namespace:HANDOFF,type:'ready'},other),null,'another window');
 assert.equal(message({namespace:HANDOFF,type:'ready'},popup,'https://evil.example'),null,'another origin');
 assert.equal(message({namespace:'other',type:'ready'}),null,'another namespace');
 assert.equal(message({namespace:HANDOFF}),null,'no type');
 assert.equal(message('webagent.widget.auth'),null,'not an object');
 assert.equal(handoffMessage({data:{namespace:HANDOFF,type:'challenge'},source:null,origin},null,origin),null,'no opener');
});
test('the widget frame answers only its own popup and takes only its own challenge\'s code',async()=>{
 const {HANDOFF,connectListener}=await moduleAt('../../embed/auth-handoff.js');const origin='https://dev.example',sent=[],codes=[];
 const popup={postMessage:(data,target)=>sent.push([data,target])},other={postMessage:()=>assert.fail('another window')};
 const listen=connectListener(popup,origin,'ch-1',(...given)=>codes.push(given.join(' ')));
 listen({data:{namespace:HANDOFF,type:'ready'},source:other,origin});
 listen({data:{namespace:HANDOFF,type:'ready'},source:popup,origin:'https://evil.example'});
 assert.deepEqual(sent,[],'only the popup on this origin is answered');
 listen({data:{namespace:HANDOFF,type:'ready'},source:popup,origin});
 assert.deepEqual(JSON.parse(JSON.stringify(sent)),[[{namespace:HANDOFF,type:'challenge',challenge_id:'ch-1'},origin]],'built in the module\'s own realm');
 listen({data:{namespace:HANDOFF,type:'authorized',challenge_id:'ch-2',redeem_code:'c'},source:popup,origin});
 listen({data:{namespace:HANDOFF,type:'authorized',challenge_id:'ch-1',redeem_code:'c'},source:other,origin});
 listen({data:{namespace:HANDOFF,type:'authorized',challenge_id:'ch-1'},source:popup,origin});
 assert.deepEqual(codes,[],'another challenge, another window or no code');
 listen({data:{namespace:HANDOFF,type:'authorized',challenge_id:'ch-1',redeem_code:'code-1'},source:popup,origin});
 assert.deepEqual(codes,['code-1 ']);
 listen({data:{namespace:HANDOFF,type:'authorized',challenge_id:'ch-1',redeem_code:'code-2',session_id:'s9'},source:popup,origin});
 assert.deepEqual(codes,['code-1 ','code-2 s9'],'the chat somebody joined goes along');
});

test('launcher corner configuration dispatches scoped actions and pickup without opening chat',async()=>{
 class Node{
  constructor(tag){this.tagName=tag;this.children=[];this.dataset={};this.style={setProperty(){},removeProperty(){}};this.events={};this.attributes={};this.hidden=false;this.parentNode=null;this.classList={add(){},toggle(){},remove(){}};}
  append(...nodes){for(const n of nodes){this.children.push(n);n.parentNode=this;}}
  replaceChildren(...nodes){this.children=[];this.append(...nodes)}
  setAttribute(k,v){this.attributes[k]=v}addEventListener(k,fn){this.events[k]=fn}removeEventListener(){}removeAttribute(){}toggleAttribute(){}
  getBoundingClientRect(){return {left:900,top:700,width:58,height:58}}
  querySelector(){return null}contains(n){return this===n||this.children.some(c=>c.contains(n))}
  focus(){}remove(){}setPointerCapture(){}releasePointerCapture(){}
 }
 const document={createElement:tag=>new Node(tag),createElementNS:(_,tag)=>new Node(tag),addEventListener(){},removeEventListener(){},elementFromPoint:()=>({tagName:'H2',id:'example',innerText:'Selected page heading',closest:()=>null})};
 const window={addEventListener(){},removeEventListener(){}};
 const calls=[],samples=[];let opened=0;
 const {createChatLauncher}=await moduleAt('window.js',{document,window,innerWidth:1200,innerHeight:900,matchMedia:()=>({matches:true}),localStorage:{getItem:()=>null},setTimeout:()=>1,clearTimeout(){},requestAnimationFrame:()=>1,cancelAnimationFrame(){}});
 const profile={launcher:{corner_buttons:{enabled:true,top_left:{type:'sessions',icon:'list',tooltip:'Show sessions'},top_right:{type:'new_session',icon:'plus'},bottom_left:{type:'element_pickup',icon:'crosshair'},bottom_right:{enabled:false,type:'open_all'}}}};
 const launcher=createChatLauncher({profile,onAction:type=>calls.push(type),onPickup:value=>samples.push(value),onOpen:()=>opened++});
 const main=launcher.element.children[0],menu=launcher.element.children.find(n=>n.className==='wa-launcher-corners');
 assert.equal(menu.children.length,3);
 await menu.children[0].onclick({stopPropagation(){}});await menu.children[1].onclick({stopPropagation(){}});
 assert.deepEqual(calls,['sessions','new_session']);assert.equal(opened,0);
 await menu.children[2].onclick({stopPropagation(){}});assert.equal(JSON.parse(samples[0]).text,'Selected page heading');
 main.events.pointerdown({button:0,clientX:900,clientY:700,pointerId:1,pointerType:'touch'});launcher.element.events.focusin();assert.equal(menu.hidden,true);main.events.pointerup({pointerId:1});main.events.click({detail:1});assert.equal(opened,0);assert.equal(menu.hidden,false);
 main.events.click({detail:1,pointerType:'touch'});assert.equal(opened,1);
 launcher.setProfile({launcher:{corner_buttons:{enabled:false}}});assert.equal(menu.children.length,0);
 launcher.destroy();
});
test('launcher bubbles show three suggestions, a finished run note on top, and only valid flags',async()=>{
 const el=()=>({dataset:{},style:{},children:[],hidden:false,attrs:{},append(...c){this.children.push(...c)},replaceChildren(...c){this.children=c},setAttribute(k,v){this.attrs[k]=v},addEventListener(t,f){this['on'+t]=f}});
 const {createLauncherBubbles}=await moduleAt('window.js',{document:{createElement:el}});
 const launcher={element:el()};const used=[];let crossed=0;
 const bubbles=createLauncherBubbles(launcher,{onUse:item=>used.push(item.id),onNoteDismiss:()=>{crossed+=1}});
 const list=launcher.element.children[0];assert.equal(list.hidden,true);
 bubbles.setItems([{id:'a',text:'A'},{id:'b',text:'B'},{id:'c',text:'C'},{id:'d',text:'D'},{id:7,text:'bad'}]);
 assert.equal(list.children.length,3);assert.equal(list.hidden,false);list.children[0].children[0].onclick();assert.deepEqual(used,['a']);
 bubbles.setAttention({flag:'<b>',note:'x'});assert.equal(launcher.element.dataset.flag,undefined,'a flag outside a-z_ is ignored');
 bubbles.setAttention({flag:'complete',note:'Done',session_id:'s1'});assert.equal(launcher.element.dataset.flag,'complete');
 assert.equal(list.children.length,3);assert.equal(list.children[0].children[0].textContent,'Done');assert.equal(list.children[0].className,'wa-suggest-bubble wa-attention-bubble');
 list.children[0].children[1].onclick();assert.equal(launcher.element.dataset.flag,undefined);assert.equal(list.children.length,3);assert.equal(crossed,1);bubbles.clearAttention();assert.equal(crossed,1,'only the cross answers the note');
 bubbles.setItems([]);assert.equal(list.hidden,true);
});
test('the button paints only known colours and this app\'s own pictures',async()=>{
 const {surfaceStyle,pictureUrl}=await moduleAt('launcher-look.js',{URL});const style=surface=>JSON.parse(JSON.stringify(surfaceStyle(surface)));
 const set=style({fill:'#0e7c66',fill_alpha:0.5,ink:'#fff',border_width_px:2,border_tone:'accent',radius_px:[16,16,4,16],padding_px:[0,18],shadows:[{x_px:3,y_px:4,colour:'#000000'},{inset:true,spread_px:1,colour:'rgba(0, 0, 0, 0.2)'}],outline:{width_px:2,offset_px:3,colour:'accent'}});
 assert.deepEqual(set,{background:'color-mix(in srgb,#0e7c66 50%,transparent)',color:'#fff',border:'2px solid var(--launcher-accent)',borderRadius:'16px 16px 4px 16px',padding:'0px 18px',boxShadow:'3px 4px 0px 0px #000000, inset 0px 0px 0px 1px rgba(0, 0, 0, 0.2)',outline:'2px solid var(--launcher-accent)',outlineOffset:'3px'});
 assert.ok(Object.values(style(undefined)).every(value=>value===''),'nothing set keeps the stylesheet');
 assert.equal(style({fill:null,border_width_px:0,shadows:[]}).background,'none');assert.equal(style({shadows:[]}).boxShadow,'none');
 for(const bad of ['url(https://x.test/a.png)','red;x:y','var(--x)','rgb(url(x))'])assert.equal(style({fill:bad}).background,'',bad);
 assert.equal(pictureUrl('/web/chat-images/button-pup-face.svg'),'https://app.test/web/chat-images/button-pup-face.svg');
 for(const bad of ['https://x.test/a.svg','//x.test/a.svg','/web/chat-images/../a.svg','/chat-images/one/short.svg','javascript:1',7,null])assert.equal(pictureUrl(bad),'');
});
test('every icon the button may use has a drawing',async()=>{
 const {BUTTON_ICONS}=await moduleAt('launcher-look.js',{URL}),{ICONS}=await moduleAt('launcher-icons.js');
 assert.equal(BUTTON_ICONS.filter(name=>!ICONS[name]).join(),'message-circle','window.js draws that one itself');assert.equal(Object.keys(ICONS).filter(name=>!BUTTON_ICONS.includes(name)).join(),'');
});
