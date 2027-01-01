const {test}=require('node:test'),assert=require('node:assert/strict');
const tick=()=>new Promise(setImmediate);
// Dictated text is typed in a few letters at a time.
const until=async done=>{for(let i=0;i<200&&!done();i++)await new Promise(r=>setTimeout(r,10));};
class Element{
 constructor(tag='div'){this.tag=tag;this.children=[];this.listeners={};this.dataset={};this.style={};this.hidden=false;this.classes=new Set();this.classList={add:n=>this.classes.add(n),remove:n=>this.classes.delete(n),toggle:(n,on)=>on?this.classes.add(n):this.classes.delete(n)};}
 append(...nodes){for(const n of nodes){this.children.push(n);n.parent=this;}}replaceChildren(...nodes){this.children=[];this.append(...nodes);}before(){}setAttribute(k,v){this[k]=v;}addEventListener(k,fn){(this.listeners[k]??=[]).push(fn);}querySelectorAll(selector){return this.children.filter(c=>selector==='[data-proposal]'&&c.dataset.proposal!==undefined);}remove(){if(this.parent)this.parent.children=this.parent.children.filter(c=>c!==this);}click(){return this.onclick?.();}setSelectionRange(a,b){this.selectionStart=a;this.selectionEnd=b;}dispatchEvent(e){for(const fn of this.listeners[e.type]||[])fn(e);}focus(){}
}
// A microphone recorder as the browser gives it: samples arrive through the worklet's port, which answers a flush.
function recorder(made){
 const part=()=>({connect(){},disconnect(){}});
 class Context{constructor(){this.sampleRate=16000;this.state='running';this.audioWorklet={addModule:async()=>{}};}async resume(){}async suspend(){}async close(){}createMediaStreamSource(){return part();}createGain(){return {...part(),gain:{value:0}};}}
 class AudioWorkletNode{constructor(){Object.assign(this,part());this.port={onmessage:null,postMessage:()=>queueMicrotask(()=>this.port.onmessage?.({data:'flushed'}))};made(this);}}
 return{Context,AudioWorkletNode};
}
// The real modules, with this test's stand-ins for what the browser gives them.
async function modules(extra={}){
 for(const [name,value] of Object.entries(extra))Object.defineProperty(globalThis,name,{value,configurable:true,writable:true});
 return{audio:await import('../web/chat/controls/audio-capture.js'),media:await import('../web/chat/controls/composer-media.js')};
}
test('PCM capture clamps samples, sends waiting frames together until finish, and cancels delayed microphone acquisition',async()=>{
 let worklet,stopped=0,sent=[],completed=[],texts=[];
 const {Context,AudioWorkletNode}=recorder(node=>{worklet=node;});
 const stream={getTracks:()=>[{stop(){stopped++;}}]};
 const navigator={mediaDevices:{getUserMedia:async()=>stream}};
 const {audio}=await modules({window:{isSecureContext:true,AudioContext:Context,AudioWorkletNode},navigator});
 const samples=new Int16Array(audio.downsampleToPcm16(new Float32Array([-2,0,2]),16000));assert.deepEqual([...samples],[-32768,0,32767]);
 const c=audio.createAudioCapture({send:async(sid,body)=>{sent.push([sid,body]);if(body.op==='start')return{capture_id:'capture'};if(body.op==='chunk')return{text:'Quick'};if(body.op==='finish')return{text:'Quick question?'};return{};},onState(){},onText:t=>texts.push(t),onComplete:(text,sid)=>completed.push([text,sid]),onError:e=>{throw e;}});
 await c.start('session-a');worklet.port.onmessage({data:new Float32Array(16000).fill(.1)});await tick();await tick();
 assert.equal(c.active,true);assert.equal(completed.length,0);await c.finish();
 assert.deepEqual(completed,[['Quick question?','session-a']]);assert.equal(c.active,false);assert.equal(stopped,1);assert.deepEqual(sent.map(x=>x[1].op),['start','chunk','finish']);assert.deepEqual(texts,['Quick']);
 let resolve;navigator.mediaDevices.getUserMedia=()=>new Promise(r=>resolve=r);const pending=c.start('old');c.cancel();resolve(stream);await pending;
 assert(stopped>=2,'a microphone that arrives late is let go');assert.equal(sent.filter(x=>x[0]==='old').length,0);
});
test('staged upload completion is fenced by session, restores on return, and survives upload retry',async()=>{
 const nodes=new Map(['chat-input-row','chat-preview-bar','chat-voice-btn','chat-attach-btn','chat-file-input','chat-input'].map(id=>[id,new Element()]));
 const document={createElement:tag=>new Element(tag)},storage=new Map();let active='a',finishUpload,calls=[],changed=0,errors=[];
 const {media}=await modules({document,window:{speechSynthesis:{cancel(){}}},navigator:{},localStorage:{getItem:k=>storage.get(k),setItem:(k,v)=>storage.set(k,v)},URL:class extends URL{static createObjectURL(){return '';}static revokeObjectURL(){}}});
 const client={upload:async(sid,body)=>{calls.push(['upload',sid,body]);return new Promise(r=>finishUpload=r);},removeUpload:async(sid,id)=>calls.push(['delete',sid,id])};
 const controls=media.mountComposerMedia({root:{querySelector:s=>nodes.get(s.slice(1))},client,ensureSession:async()=>active,note:t=>errors.push(t),changed:()=>changed++,refresh:async()=>{},guard:fn=>async(...args)=>{try{return await fn(...args);}catch(e){errors.push(e.message);}},getState:()=>({shutoff:false})});
 controls.setAvailable(true);controls.open('a');const file={name:'notes.md',type:'',size:8,arrayBuffer:async()=>Uint8Array.from(Buffer.from('Evidence')).buffer};
 // Use an exact byte buffer, independent of pooled Node Buffer offsets.
 file.arrayBuffer=async()=>Uint8Array.from(Buffer.from('Evidence')).buffer;
 nodes.get('chat-file-input').files=[file];const upload=nodes.get('chat-file-input').onchange();await tick();assert.equal(controls.uploading,true);assert.throws(()=>controls.snapshot(),/Finish or remove/);
 active='b';controls.open('b');finishUpload({preview:false});await upload;assert.equal(controls.count,0);assert.deepEqual([...controls.snapshot()],[]);
 active='a';controls.open('a');assert.equal(controls.count,1);const ids=[...controls.snapshot()];assert.equal(ids.length,1);assert.equal(calls[0][1],'a');assert.equal(calls[0][2].media_type,'text/markdown');
 controls.committed('a',ids);assert.equal(controls.count,0);
 client.upload=async(sid,body)=>{calls.push(['upload',sid,body]);throw Error('temporary failure');};nodes.get('chat-file-input').files=[file];await nodes.get('chat-file-input').onchange();assert.equal(controls.uploading,true);assert.throws(()=>controls.snapshot());
 client.upload=async()=>({preview:false});const retry=nodes.get('chat-preview-bar').children[0].children.find(c=>c.textContent==='Retry');await retry.onclick();assert.equal(controls.uploading,false);
 controls.destroy();await tick();assert.equal(calls.filter(c=>c[0]==='delete').length,1);assert(changed>0);
});
test('v2 structured-text/media formats and speech redaction retain their behavior',async()=>{
 const {media}=await modules();for(const name of ['n.md','n.json','n.csv','n.pdf','n.png','n.mp3','n.mp4','n.yaml'])assert(media.allowedFile({name,type:''}));
 assert.equal(media.allowedFile({name:'program.exe',type:''}),false);
 const speech=media.textForSpeech('Read this '+String.fromCharCode(96).repeat(3)+'private code'+String.fromCharCode(96).repeat(3)+' https://example.test Bearer sk-1234567890abcdef');
 assert(!speech.includes('private code'));assert(!speech.includes('example.test'));assert(!speech.includes('sk-'));assert(speech.includes('[redacted]'));
});

test('composer uses advertised attachment size/count limits instead of 25 MB and 10',async()=>{
 const nodes=new Map(['chat-input-row','chat-preview-bar','chat-voice-btn','chat-attach-btn','chat-file-input','chat-input'].map(id=>[id,new Element()]));
 const errors=[],uploads=[];
 const {media}=await modules({document:{createElement:tag=>new Element(tag)},window:{speechSynthesis:{cancel(){}}},navigator:{},localStorage:{getItem:()=>null,setItem(){}},URL:class extends URL{static createObjectURL(){return '';}static revokeObjectURL(){}}});
 const controls=media.mountComposerMedia({root:{querySelector:s=>nodes.get(s.slice(1))},client:{upload:async(sid,body)=>{uploads.push(body);return{preview:false};},removeUpload:async()=>{}},ensureSession:async()=>'limits',note:t=>errors.push(t),changed(){},refresh:async()=>{},guard:fn=>fn,getState:()=>({shutoff:false})});
 controls.setAvailable(true,{max_file_size_mb:1,max_per_message:1});controls.open('limits');
 const file=size=>({name:'notes.txt',type:'text/plain',size,arrayBuffer:async()=>new Uint8Array([120]).buffer});
 nodes.get('chat-file-input').files=[file(1024*1024+1)];await nodes.get('chat-file-input').onchange();
 assert.equal(uploads.length,0);assert(errors.some(e=>e.includes('1 MB')));
 nodes.get('chat-file-input').files=[file(1),file(1)];await nodes.get('chat-file-input').onchange();
 assert.equal(uploads.length,1);assert(errors.some(e=>e.includes('At most 1')));
 controls.setAvailable(true,{max_file_size_mb:30,max_per_message:2});
 nodes.get('chat-file-input').files=[file(26*1024*1024)];await nodes.get('chat-file-input').onchange();
 assert.equal(uploads.length,2);assert.equal(controls.count,2);
 controls.destroy();
});

test('missing and null limits allow file sizes and counts beyond former caps',async()=>{
 const nodes=new Map(['chat-input-row','chat-preview-bar','chat-voice-btn','chat-attach-btn','chat-file-input','chat-input'].map(id=>[id,new Element()]));
 const errors=[],uploads=[];
 const {media}=await modules({document:{createElement:tag=>new Element(tag)},window:{speechSynthesis:{cancel(){}}},navigator:{},localStorage:{getItem:()=>null,setItem(){}},URL:class extends URL{static createObjectURL(){return '';}static revokeObjectURL(){}}});
 const controls=media.mountComposerMedia({root:{querySelector:s=>nodes.get(s.slice(1))},client:{upload:async(sid,body)=>{uploads.push(body);return{preview:false};},removeUpload:async()=>{}},ensureSession:async()=>'unrestricted',note:t=>errors.push(t),changed(){},refresh:async()=>{},guard:fn=>fn,getState:()=>({shutoff:false})});
 controls.setAvailable(true);controls.open('unrestricted');
 const file=()=>({name:'notes.txt',type:'text/plain',size:300*1024*1024,arrayBuffer:async()=>new Uint8Array([120]).buffer});
 nodes.get('chat-file-input').files=Array.from({length:12},file);await nodes.get('chat-file-input').onchange();
 assert.equal(uploads.length,12);assert.equal(errors.length,0);
 controls.setAvailable(true,{max_file_size_mb:null,max_per_message:null});
 nodes.get('chat-file-input').files=[file()];await nodes.get('chat-file-input').onchange();
 assert.equal(uploads.length,13);assert.equal(errors.length,0);controls.destroy();
});

test('dictation types at the cursor, shows a stop square while listening, and hands the composer back',async()=>{
 const nodes=new Map(['chat-input-row','chat-preview-bar','chat-voice-btn','chat-attach-btn','chat-file-input','chat-input'].map(id=>[id,new Element()]));
 const input=nodes.get('chat-input'),mic=nodes.get('chat-voice-btn');input.value='Hello world';input.selectionStart=input.selectionEnd=5;
 let worklet,inputs=0;input.addEventListener('input',()=>inputs++);
 const {Context,AudioWorkletNode}=recorder(node=>{worklet=node;});
 const {media}=await modules({document:{createElement:tag=>new Element(tag)},window:{isSecureContext:true,AudioContext:Context,AudioWorkletNode},navigator:{mediaDevices:{getUserMedia:async()=>({getTracks:()=>[{stop(){}}]})}},Event:class{constructor(type){this.type=type;}},URL:class extends URL{static createObjectURL(){return '';}static revokeObjectURL(){}}});
 const client={voiceAudio:async(sid,body)=>body.op==='start'?{capture_id:'c'}:body.op==='chunk'?{text:'big'}:body.op==='finish'?{text:'big, wide'}:{}};
 const errors=[],controls=media.mountComposerMedia({root:{querySelector:s=>nodes.get(s.slice(1))},client,ensureSession:async()=>'s',note:t=>errors.push(t),changed(){},refresh:async()=>{},guard:fn=>fn,getState:()=>({shutoff:false})});
 controls.setAvailable(true);controls.open('s');
 await mic.click();assert(mic.classes.has('recording'));assert.equal(mic.title,'Stop dictation');assert.equal(input.readOnly,true);
 worklet.port.onmessage({data:new Float32Array(3200).fill(.1)});await tick();await tick();
 await until(()=>input.value==='Hello big world');assert.equal(input.value,'Hello big world');
 await mic.click();await until(()=>input.value==='Hello big, wide world'&&!input.readOnly);
 assert.equal(input.value,'Hello big, wide world');assert.equal(input.selectionStart,'Hello big, wide'.length);
 assert.equal(input.readOnly,false);assert(!mic.classes.has('recording'));assert(inputs>=2);assert.deepEqual(errors,[]);
 controls.destroy();
});
