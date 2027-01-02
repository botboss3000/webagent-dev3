const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
class E {
 constructor(tag='div'){this.tag=tag;this.children=[];this.attributes={};this.dataset={};this.hidden=false;this.isConnected=true;this.textContent='';this.listeners={};}
 append(...items){for(const item of items){item.parent=this;this.children.push(item);}}
 replaceChildren(...items){this.children=[];this.append(...items);}
 get lastChild(){return this.children.at(-1);}
 get firstChild(){return this.children[0]||null;}
 get nextSibling(){const c=this.parent?.children||[];return c[c.indexOf(this)+1]||null;}
 insertBefore(node,before){if(node.parent)node.parent.children=node.parent.children.filter(c=>c!==node);node.parent=this;node.isConnected=true;const i=this.children.indexOf(before);if(i<0)this.children.push(node);else this.children.splice(i,0,node);}
 replaceWith(node){const c=this.parent.children,i=c.indexOf(this);node.parent=this.parent;node.isConnected=true;c.splice(i,1,node);this.isConnected=false;}
 querySelectorAll(s){return [...(this.tag===s?[this]:[]),...this.children.flatMap(c=>c.querySelectorAll(s))].filter(n=>n!==this||this.tag===s);}
 setAttribute(k,v){this.attributes[k]=v;}
 addEventListener(name,fn){this.listeners[name]=fn;}
 querySelector(s){return this.children.find(c=>s.startsWith('.')?(c.className||'').split(' ').includes(s.slice(1)):c.tag===s)||this.children.map(c=>c.querySelector(s)).find(Boolean)||null;}
 showModal(){this.open=true;}
 close(){this.open=false;}
 focus(){}
 remove(){this.isConnected=false;if(this.parent)this.parent.children=this.parent.children.filter(c=>c!==this);}
}
const flat=n=>[n.textContent,...n.children.map(flat)].join(' ');
const tick=()=>new Promise(setImmediate);
// The panel imports its card primitives from approval-card.js; run both as one script.
const panelSource=()=>['approval-card.js','chat-action-panel.js'].map(f=>fs.readFileSync(path.join(__dirname,f),'utf8')).join('\n').replace(/^(import|export) \{[^}]*\}( from '[^']*')?;$/gm,'').replaceAll('export function','function');
async function moduleAt(file,host){
 const sent=[],document={dispatchEvent:event=>sent.push(event.type),createElement:t=>new E(t),createTextNode:text=>Object.assign(new E('#text'),{textContent:text})};
 const context=vm.createContext({document,crypto:require('node:crypto').webcrypto,Set,Map,URL,CustomEvent});
 vm.runInContext(file==='chat-action-panel.js'?panelSource():fs.readFileSync(path.join(__dirname,file),'utf8').replaceAll('export function','function'),context);
 return {api:context,root:{querySelector:()=>host},sent};
}
test('paused and stopped runs stay quiet while observer and recovery notices retain guarded actions',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host),calls=[];let guarded=0;
 const ui=api.mountChatActionPanel({root,guard:fn=>(...args)=>{guarded++;return fn(...args);}});
 for(const status of ['paused','stopped'])for(const canControl of [true,false])assert.equal(ui.showRun({run:{id:status,status,error:'Cancelled by user'},canControl}),undefined);
 assert.equal(host.children[2].children.length,0);
 const waiting=ui.showRun({run:{id:'waiting',status:'waiting_approval',pending:{arguments:{secret:'hidden'},can_decide:false}},canControl:false});assert.match(flat(waiting),/Waiting for the authorized user/);assert.doesNotMatch(flat(waiting),/hidden/);
 const recovery=ui.showRun({run:{id:'uncertain',status:'paused',uncertain:true},canControl:true,expanded:new Set(),renderRecovery:(run,{button,decide})=>{const body=new E();body.append(button('Run again',()=>decide('retry','known')));return body;},recover:(...args)=>calls.push(args)});
 assert.equal(recovery.querySelector('.chat-action-approve').className,'chat-action-action chat-action-approve');recovery.querySelector('button').onclick();assert.deepEqual(calls[0],['retry','known']);assert.equal(guarded,1);assert.doesNotMatch(flat(recovery),/Resume run/);
 for(const status of ['completed','running','queued','failed'])assert.equal(ui.showRun({run:{id:status,status}}),undefined);
 ui.clearRuns();assert.equal(host.children[2].children.length,0);ui.destroy();assert.equal(host.children.length,0);
});
test('a staff member\'s request names who asks; any other card does not',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host);
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async()=>({routes:[]}),note:()=>{}});
 const show=(id,more)=>flat(ui.showTool({approval:{id,name:'file_write',arguments:{},...more},run:{id:'r-'+id},active:null,expanded:new Set(),decide:async()=>{},cancel:async()=>{}}));
 assert.match(show('s1',{asked_by:'Sam (staff) asks to use file_write'}),/Sam \(staff\) asks to use file_write/);
 assert.doesNotMatch(show('s2',{}),/asks to use/);
});
test('send failure card survives run refreshes; Retry and Dismiss clear it',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host);let retried=0;
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async()=>({routes:[]}),note:()=>{}});
 ui.showSendError({message:'Model unavailable',retry:async()=>{retried++;}});
 assert.match(flat(host),/Message not sent/);assert.match(flat(host),/Model unavailable/);
 ui.clearRuns();assert.match(flat(host),/Message not sent/);
 const buttons=node=>[...(node.tag==='button'?[node]:[]),...node.children.flatMap(buttons)];
 await buttons(host).find(b=>b.textContent==='Retry').onclick();assert.equal(retried,1);assert.doesNotMatch(flat(host),/Message not sent/);
 ui.showSendError({message:'again',retry:async()=>{}});buttons(host).find(b=>b.textContent==='Dismiss').onclick();assert.doesNotMatch(flat(host),/Message not sent/);
});
test('credential card follows its session request: link not vault name, draft kept, saved and dismissed server-side',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host);const calls=[];
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async(...args)=>{calls.push(args);return {};},note:()=>{}});
 const all=(n,tag)=>[...(n.tag===tag?[n]:[]),...n.children.flatMap(c=>all(c,tag))];
 const detail={name:'source_x',origin:'https://api.github.com',requestId:'a'.repeat(64),revision:0,label:'GitHub token',createUrl:'https://github.com/settings/personal-access-tokens/new'};
 ui.showCredential(detail,'sid');const slot=host.children.at(-1);
 assert.ok(flat(slot).includes('GitHub token'));assert.ok(!flat(slot).includes('source_x'));
 const link=all(slot,'a')[0];assert.equal(link.href,detail.createUrl);assert.equal(link.target,'_blank');assert.equal(link.textContent,'github.com/settings/personal-access-tokens/new');
 const button=label=>all(slot,'button').find(b=>b.textContent===label);
 assert.equal(slot.querySelector('.chat-action-secure').attributes['aria-label'],'Private vault input');
 const note=slot.querySelector('.chat-action-note');assert.match(flat(note),/Only you see this value/);assert.ok(note.querySelector('.chat-action-secure'),'the note carries the shield');assert.equal(note.hidden,true);
 button('i').onclick();assert.equal(note.hidden,false);assert.equal(button('i').attributes['aria-expanded'],'true');
 button('i').onclick();assert.equal(note.hidden,true,'a second tap collapses the note');
 all(slot,'input')[0].value='typed';ui.showCredential({...detail},'sid');assert.equal(all(slot,'input')[0].value,'typed');
 await button('Save').onclick();
 assert.deepEqual(calls[0].slice(0,2),['/core/vault/sid/source_x','POST']);assert.equal(calls[0][2].value,'typed');assert.equal(calls[0][2].request_id,detail.requestId);
 assert.ok(flat(slot).includes('GitHub token saved'));ui.showCredential(null,'sid');assert.ok(flat(slot).includes('GitHub token saved'));
 assert.match(flat(slot),/continues by itself/);
 ui.clearCredential();assert.equal(slot.children.length,0);
 ui.showCredential({...detail,requestId:'b'.repeat(64)},'sid');await button('Dismiss').onclick();
 assert.deepEqual(calls[1].slice(0,2),['/core/vault/sid/source_x','DELETE']);assert.equal(calls[1][2].request_id,'b'.repeat(64));assert.equal(slot.children.length,0);
 ui.showCredential(detail,'sid');ui.showCredential(null,'other');assert.equal(slot.children.length,0);
 ui.destroy();
});
test('removing Git access names the chat and its request, so the server can close the panel and tell the agent',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host);const calls=[];
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async(...args)=>{calls.push(args);return {};},note:()=>{}});
 const buttons=node=>[...(node.tag==='button'?[node]:[]),...node.children.flatMap(buttons)];
 ui.showAccess({mode:'revoke',provider:'github',grantId:'g1',reach:'owner/repo',requestId:'c'.repeat(64)},'sid');
 await buttons(host).find(b=>b.textContent==='Remove access').onclick();
 assert.equal(JSON.stringify(calls),JSON.stringify([['/git-hosts/grants/g1','DELETE',{session:'sid',request_id:'c'.repeat(64)}]]));
 assert.match(flat(host),/continues by itself/);ui.destroy();
});
test('shared notices float without a visible composer, replace by key and close after a successful action',async()=>{
 const body=new E('body'),byId={};
 const all=()=>{const out=[],walk=n=>{for(const c of n.children){out.push(c);walk(c);}};walk(body);return out;};
 const document={body,createElement:t=>new E(t),getElementById:id=>byId[id]||all().find(n=>n.id===id)||null,
  querySelectorAll:s=>all().filter(n=>s==='[data-notification-key]'&&n.dataset.notificationKey)};
 const context=vm.createContext({document,setTimeout,clearTimeout});
 vm.runInContext(panelSource(),context);
 let undone=0,fail=true;
 context.showNotification({key:'usage',title:'First',timeout:0});
 context.showNotification({key:'usage',title:'Cleared',message:'Hidden',timeout:0,actions:[{label:'Undo',run:async()=>{if(fail)throw Error('Nothing to undo');undone++;}}]});
 const stack=body.children[0];assert.equal(stack.id,'app-notifications');assert.equal(stack.children.length,1);
 const card=stack.children[0],[undo,dismiss]=card.querySelector('.chat-action-actions').children;
 await undo.onclick();assert.equal(card.querySelector('.chat-action-message').textContent,'Nothing to undo');assert.equal(stack.children.length,1);
 fail=false;await undo.onclick();assert.equal(undone,1);assert.equal(stack.children.length,0);
 context.showNotification({title:'Other',timeout:0});dismiss.onclick();stack.children[0].querySelector('.chat-action-actions').children[0].onclick();assert.equal(stack.children.length,0);
});
test('a shared notice looks for the panel of a real message box, not an example on the page',()=>{
 const asked=[],real=new E();real.closest=()=>({getClientRects:()=>[1]});
 const example=new E();example.id='chat-action-panel';
 const document={body:new E('body'),createElement:t=>new E(t),getElementById:()=>example,querySelectorAll:()=>[],
  querySelector:s=>{asked.push(s);return s.startsWith('#composer #chat-action-panel')?real:null;}};
 const context=vm.createContext({document,setTimeout,clearTimeout});vm.runInContext(panelSource(),context);
 context.showNotification({title:'Saved',timeout:0});
 assert.equal(real.children.length,1);assert.equal(example.children.length,0);assert.match(asked[0],/data-chat-preview/);
});
test('refreshes keep unchanged cards, carry typed input across changes, defer during selection and remove finished runs',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host);
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async()=>({routes:[]}),note:()=>{}});
 const tools=host.children[1],runsSlot=host.children[2];
 const renderRecovery=(run,{code})=>{const body=new E();body.append(new E('textarea'),code('{"command":"echo"}'));return body;};
 const paint=(error='')=>{ui.beginRuns();ui.showRun({run:{id:'r1',status:'recovery',uncertain:true,error,pending:{name:'shell',arguments:{command:'echo'}}},canControl:true,expanded:new Set(),renderRecovery,recover:()=>{}});ui.showTool({approval:{id:'a1',name:'file_write',arguments:{path:'x'}},run:{id:'r2'},expanded:new Set(),decide:()=>{}});ui.endRuns();};
 paint();const card=runsSlot.children[0],approval=tools.children[0];
 assert.ok(card.querySelector('.chat-action-copy'),'recovery code has a Copy control');assert.ok(approval.querySelector('.chat-action-copy'),'approval code has a Copy control');
 paint();assert.equal(runsSlot.children.length,1);assert.equal(runsSlot.children[0],card,'an unchanged refresh keeps the node');assert.equal(tools.children[0],approval);
 card.querySelectorAll('textarea')[0].value='typed';
 paint('changed');const next=runsSlot.children[0];assert.notEqual(next,card);assert.equal(next.querySelectorAll('textarea')[0].value,'typed','typed recovery input survives a rebuild');
 next.contains=()=>true;api.getSelection=()=>({isCollapsed:false,rangeCount:1,anchorNode:next,focusNode:next});
 paint('again');assert.equal(runsSlot.children[0],next,'an active selection defers the rebuild');
 api.getSelection=()=>({isCollapsed:true,rangeCount:0});paint('again');assert.notEqual(runsSlot.children[0],next,'the deferred change applies after the selection ends');
 ui.beginRuns();ui.endRuns();assert.equal(runsSlot.children.length,0);assert.equal(tools.children.length,0);
 ui.destroy();
});
test('Allow site panel shows the host and reason, sends each decision and closes on dismiss',async()=>{
 // Allow for me sends the picked scope and hours (first choices: this chat, 1 hour).
 const host=new E(),{api,root,sent}=await moduleAt('chat-action-panel.js',host);const calls=[];
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async(...args)=>{calls.push(args);return {saved:true};},note:()=>{}});
 const all=(n,tag)=>[...(n.tag===tag?[n]:[]),...n.children.flatMap(c=>all(c,tag))];
 const detail={requestId:'c'.repeat(64),host:'example.com',reason:'Check the pricing page.'};
 ui.showSite(detail,'sid');const slot=host.children.find(c=>/Allow site/.test(flat(c)));
 assert.match(flat(slot),/example\.com and its subdomains/);assert.match(flat(slot),/Check the pricing page/);
 const button=label=>all(slot,'button').find(b=>b.textContent===label);
 await button('Allow for me').onclick();
 assert.deepEqual(calls[0].slice(0,2),['/browser/site-request','POST']);assert.equal(JSON.stringify(calls[0][2]),JSON.stringify({session:'sid',request_id:detail.requestId,decision:'remember',scope:'chat',hours:1}));
 // The answer is sent as the user's message, so the panel closes at once.
 assert.equal(slot.children.length,0);
 ui.showSite({...detail,requestId:'d'.repeat(64)},'sid');await button('Allow for this agent').onclick();
 assert.equal(calls[1][2].decision,'allow');assert.equal(slot.children.length,0);
 ui.showSite({...detail,requestId:'e'.repeat(64)},'sid');await button('Dismiss').onclick();
 assert.equal(calls[2][2].decision,'dismiss');assert.equal(slot.children.length,0);
 assert.deepEqual(sent,Array(3).fill('browser-sites-changed'),'the Browser page reads the sites again');
 ui.destroy();
});

test('an MCP call card names the remote tool and the connection by name, and keeps the id when the name cannot be read',async()=>{
 const host=new E(),{api,root}=await moduleAt('chat-action-panel.js',host);
 const asked=[];
 const ui=api.mountChatActionPanel({root,guard:fn=>fn,request:async(path)=>{asked.push(path);if(path.includes('locked'))throw Object.assign(Error('denied'),{status:403});if(path.includes('flaky'))throw Error('offline');return {connections:[{id:'shop',name:'My shop'}]};},note:()=>{}});
 const tools=host.children[1];
 const show=(id,agentId)=>ui.showTool({approval:{id,name:'mcp_call_tool',arguments:{connection_id:'shop',tool:'refund',arguments:{}}},run:{id:'r-'+id},active:null,agentId,expanded:new Set(),decide:async()=>{},cancel:async()=>{}});
 show('a1','agent');show('a2','agent');show('a3','locked');await tick();await tick();
 const line=n=>flat(tools.children[n].querySelector('.chat-action-remote'));
 assert.match(line(0),/Remote tool\s+refund\s+on connection\s+My shop \(shop\)/);
 assert.match(line(2),/on connection\s+shop\b/);assert.doesNotMatch(line(2),/My shop/);
 assert.equal(asked.filter(p=>p==='/agents/agent/mcp').length,1,'names are read once per agent');
 ui.showTool({approval:{id:'a4',name:'file_write',arguments:{path:'x'}},run:{id:'r4'},active:null,agentId:'agent',expanded:new Set(),decide:async()=>{},cancel:async()=>{}});
 assert.equal(tools.children[3].querySelector('.chat-action-remote'),null,'other tools have no remote line');
 // A network fault is read again on the next card; a refusal is not.
 show('a5','flaky');await tick();await tick();show('a6','flaky');await tick();await tick();
 assert.equal(asked.filter(p=>p==='/agents/flaky/mcp').length,2);
 show('a7','locked');await tick();
 assert.equal(asked.filter(p=>p==='/agents/locked/mcp').length,1);
 // A reader the call's input is private from gets no remote line, only the tool's name.
 ui.showTool({approval:{id:'a8',name:'mcp_call_tool'},run:{id:'r8'},active:null,agentId:'agent',expanded:new Set(),decide:async()=>{},cancel:async()=>{}});
 await tick();
 const hidden=tools.children[tools.children.length-1];
 assert.equal(hidden.querySelector('.chat-action-remote'),null);
 assert.match(flat(hidden),/mcp_call_tool/);assert.doesNotMatch(flat(hidden),/unknown/);
});
