//! The fixed native page scripts, byte-identical to the Python Browser Control adapter they
//! replace. Model text only ever reaches them as arguments, never as script source.

/// A page script with `secretRule` before it: which fields hold a password, a code, a PIN or a
/// card. `secret.js` is the Browser Extension's own file (`web/browser-extension/secret.js`,
/// kept equal by `tests/test_secret_fields.py`). Its `globalThis` is a private object here, so
/// the page neither sees the rule nor puts another in its place.
macro_rules! with_secret_rule {
    ($body:literal) => {
        concat!(
            "const secretRule=(()=>{const window={},globalThis=window;\n",
            include_str!("secret.js"),
            "\nreturn globalThis.__webagentSecret;})();\n",
            $body
        )
    };
}

/// Rendered text of a selector's outermost matches, credentials redacted.
pub const READ: &str = with_secret_rule!(
    r#"
/* V3_READ */
// Every match of the selector, outermost only, in document order; rendered text only.
const roots=[...document.querySelectorAll(arguments[0]||'body')].filter((node,i,all)=>!all.some(other=>other!==node&&other.contains(node)));
if (!roots.length) return {text:'',missing:true,truncated:false,matches:0};
const offset=arguments[3],end=offset+arguments[2];
let text='',count=0,truncated=false;
const EDITOR='[contenteditable],[role=textbox],[role=searchbox],[role=combobox],[role=spinbutton]';
for (const root of roots) {
 const walk=document.createTreeWalker(root,NodeFilter.SHOW_TEXT);let node;
 while ((node=walk.nextNode())) {
  if (++count>20000) {truncated=true;break;}
  const parent=node.parentElement;
  if (!parent || parent.closest('script,style,input,textarea,[data-secret],[data-sensitive]')) continue;
  // A field for a code that is no input, such as an editable box.
  let box=parent.closest(EDITOR);
  while (box && !secretRule.of(box)) box=box.parentElement?.closest(EDITOR);
  if (box) continue;
  // checkVisibility also covers hidden, display:none and visibility:hidden ancestors.
  if (!parent.checkVisibility({checkOpacity:true,checkVisibilityCSS:true})) continue;
  const chunk=node.nodeValue.replaceAll(arguments[1],'[redacted]').trim();
  if (!chunk) continue;
  text+=chunk+'\n';
  if (text.length>end) {truncated=true;break;}
 }
 if (truncated) break;
}
return {text:text.slice(offset,end),missing:false,truncated:truncated,matches:roots.length,
 next_offset:truncated?Math.min(end,text.length):null};
"#
);

/// Every text of the page, each with the sum of 1 when the selector asks for it, 2 when it is not
/// hidden in any way, 4 when it seems too small or too far out to be seen and 8 when `innerText`
/// returns it (also what only its opacity hides); 0 is hidden, or what a control is called, for `page_text` to take typed values out of
/// before anything is cut. Open shadow roots and the page's own frames are drawn, never asked for.
pub const TEXTS: &str = with_secret_rule!(
    r#"
/* V3_TEXTS */
const roots=new Set(document.querySelectorAll(arguments[0]||'body'));
if (!roots.size) return {texts:[],missing:true,truncated:false,matches:0};
const under=new Map();
const inside=n=>{const path=[];let found=false;
 for (let at=n;at;at=at.parentElement) {if (under.has(at)) {found=under.get(at);break;} path.push(at);if (roots.has(at)) {found=true;break;}}
 for (const at of path) under.set(at,found);return found;};
let matches=0;for (const n of roots) if (!n.parentElement||!inside(n.parentElement)) matches++;
const EDITOR='[contenteditable],[role=textbox],[role=searchbox],[role=combobox],[role=spinbutton]';
const SEEN={checkOpacity:true,checkVisibilityCSS:true};
const texts=[],names=[];let size=0,truncated=false;
const put=(kind,text)=>{if (truncated||texts.length>=200000||(size+=text.length)>2000000) {truncated=true;return;} texts.push([kind,text]);};
// Too small or too far out to be seen, as text for screen readers is.
const unseen=n=>{const r=n.getBoundingClientRect();if (!n.childNodes.length) return false;
 if (r.right+scrollX<=0||r.bottom+scrollY<=0) return r.width>0||r.height>0;
 if (r.width>1&&r.height>1) return false;
 const s=getComputedStyle(n);return s.display!=='contents'&&s.display!=='inline'&&(s.overflowX!=='visible'||s.clip!=='auto'||s.clipPath!=='none');};
// An element without a box of its own (display: contents, as every slot) is as visible as what it
// stands in, and the browser calls it hidden.
const looks=(n,how)=>{for (let e=n;e;e=e.assignedSlot||e.parentElement||e.getRootNode().host) {
  if (e.checkVisibility(how)) return true;
  const s=getComputedStyle(e);if (s.display!=='contents'||s.visibility!=='visible') return false;}
 return false;};
// In the order the page is drawn in: `light` is the page's own tree, `up` the one a slot takes its content from.
const stack=[{n:document.documentElement,at:{light:true,up:null},out:false}];
while (!truncated&&stack.length) {
 const {n,at,out}=stack.pop();
 if (n.nodeType===3) {
  const parent=n.parentElement;
  // Only spaces: they part the words around them.
  if (!n.nodeValue.trim()) {const last=texts[texts.length-1];if (last&&!last[1].endsWith(' ')) last[1]+=' ';continue;}
  // Bare text in a component is as visible as the slot it is drawn in, or as the component.
  const seat=n.assignedSlot||parent||n.getRootNode().host;
  const seen=!seat||looks(seat,SEEN),told=seen||looks(seat,{checkVisibilityCSS:true});
  let asked=parent&&seen&&at.light&&inside(parent)&&!parent.closest('[data-secret],[data-sensitive]');
  for (let box=asked&&parent.closest(EDITOR);box;box=box.parentElement?.closest(EDITOR)) if (secretRule.of(box)) asked=false;
  put((asked?1:0)|(seen?2:0)|(out?4:0)|(told?8:0),n.nodeValue);
  continue;
 }
 if (n.nodeType!==1) continue;
 // What controls are called is not always drawn: only known, never returned from here.
 for (const a of ['aria-label','title','placeholder','alt']) if (n.hasAttribute(a)&&n.getAttribute(a)&&names.length<20000)
  names.push([(a==='placeholder'||a==='alt')&&n.checkVisibility(SEEN)?2:0,'\u0000'+n.getAttribute(a)+'\u0000']);
 if (/^(script|style|noscript|template|input|textarea)$/i.test(n.tagName)) continue;
 let inner=n.childNodes,to=at;
 if (n.shadowRoot) {inner=n.shadowRoot.childNodes;to={light:false,up:at};}
 else if (/^slot$/i.test(n.tagName)&&at.up&&n.assignedNodes().length) {inner=n.assignedNodes();to=at.up;}
 else if (/^i?frame$/i.test(n.tagName)) {inner=[];to={light:false,up:null};
  try {if (n.contentDocument&&n.contentDocument.documentElement) inner=[n.contentDocument.documentElement];} catch(error) {/* another website's */}}
 const hidden=out||unseen(n);
 for (let k=inner.length-1;k>=0;k--) stack.push({n:inner[k],at:to,out:hidden});
}
for (const [kind,text] of names) put(kind,text);
return {texts,missing:false,truncated,matches};
"#
);

/// Layout facts for rendered matches; page-level checks first.
pub const MEASURE: &str = with_secret_rule!(
    r#"
/* V3_MEASURE */
// Rendered matches only. `checks` sorts first in results, so its page-level facts survive any cut.
const sel=arguments[0],limit=arguments[1],offset=arguments[2],withStyles=arguments[3];
const vw=innerWidth,vh=innerHeight,r=v=>Math.round(v*10)/10,root=document.documentElement;
const all=[...document.querySelectorAll(sel)];
const nodes=all.filter(n=>n.checkVisibility({checkVisibilityCSS:true}));
const props=['display','position','zIndex','fontSize','fontWeight','lineHeight','color','backgroundColor','borderRadius',
 'borderTopWidth','paddingTop','paddingRight','paddingBottom','paddingLeft','marginTop','marginRight','marginBottom','marginLeft',
 'overflowX','overflowY','opacity','textOverflow','whiteSpace','touchAction'];
// A field for a code, or something that holds or stands in one: its text is not named.
const coded=n=>{for(let at=n;at;at=at.parentElement?.closest('input,textarea,[contenteditable],[role]'))if(secretRule.of(at))return true;
 return [...n.querySelectorAll('[contenteditable],[role]')].some(at=>secretRule.of(at));};
const label=n=>(n.closest('[data-secret],[data-sensitive]')||n.matches('input,textarea,select'))?'':
 (n.getAttribute('aria-label')||(coded(n)?'':n.innerText)||n.getAttribute('title')||'').trim().replace(/\s+/g,' ').slice(0,arguments[4]||60);
const rows=nodes.map(n=>{const b=n.getBoundingClientRect();
 return {node:n,tag:n.tagName.toLowerCase(),id:n.id||null,label:label(n),box:{x:r(b.x),y:r(b.y),width:r(b.width),height:r(b.height)},
  in_viewport:b.left>=-0.5&&b.top>=-0.5&&b.right<=vw+0.5&&b.bottom<=vh+0.5,
  // A field's own overflow would tell how long its value is.
  overflow:n.matches('input,textarea')?{x:0,y:0}:{x:Math.max(0,n.scrollWidth-n.clientWidth),y:Math.max(0,n.scrollHeight-n.clientHeight)}};});
const brief=x=>({label:x.label,id:x.id,width:x.box.width,height:x.box.height});
const small=rows.filter(x=>x.box.width<44||x.box.height<44).sort((a,b)=>Math.min(a.box.width,a.box.height)-Math.min(b.box.width,b.box.height));
const clipped=rows.filter(x=>x.overflow.x>0||x.overflow.y>0);
const page=rows.slice(offset,offset+limit).map(x=>{const out={tag:x.tag,id:x.id,label:x.label,box:x.box,in_viewport:x.in_viewport,overflow:x.overflow};
 if(withStyles){const st=getComputedStyle(x.node),style={};for(const p of props)style[p]=st[p];out.style=style;}return out;});
return {checks:{viewport:{width:vw,height:vh},page_overflow_x:Math.max(0,root.scrollWidth-root.clientWidth),
  matches:all.length,rendered:rows.length,under_44px:{count:small.length,smallest:small.slice(0,5).map(brief)},
  outside_viewport:rows.filter(x=>!x.in_viewport).length,content_overflowing:{count:clipped.length,first:clipped.slice(0,5).map(brief)}},
 elements:page,next_offset:offset+limit<rows.length?offset+limit:null};
"#
);

/// Running animations and transitions, optionally under a selector.
pub const ANIMATIONS: &str = r#"
/* V3_ANIMATIONS */
const scope=arguments[0]?[...document.querySelectorAll(arguments[0])]:null;
if (scope&&!scope.length) return {missing:true,count:0,animations:[]};
const list=scope?[...new Set(scope.flatMap(n=>n.getAnimations({subtree:true})))]:document.getAnimations();
const name=n=>!n?'':n.tagName.toLowerCase()+(n.id?'#'+n.id:'')+(typeof n.className==='string'&&n.className.trim()?'.'+n.className.trim().split(/\s+/).slice(0,2).join('.'):'');
return {missing:false,count:list.length,animations:list.slice(0,arguments[1]).map(a=>{
 const e=a.effect,t=e&&e.getTiming?e.getTiming():{},c=e&&e.getComputedTiming?e.getComputedTiming():{};
 return {type:a.constructor.name,name:a.animationName||a.transitionProperty||a.id||'',target:name(e&&e.target),
  play_state:a.playState,duration_ms:typeof t.duration==='number'?t.duration:null,delay_ms:t.delay||0,easing:t.easing||'',
  iterations:t.iterations===Infinity?'infinite':t.iterations,progress:c.progress==null?null:Math.round(c.progress*1000)/1000,
  current_ms:a.currentTime==null?null:Math.round(a.currentTime)};})};
"#;

/// One poll of a `wait_for` condition.
pub const CHECK: &str = with_secret_rule!(
    r#"
/* V3_CHECK */
// One poll of a wait condition; the first call starts the page-change clock and keeps a
// bounded list of recent change times and targets, so a selector can scope the quiet check.
if (!window.__v3Quiet) {
 const q=window.__v3Quiet={start:performance.now(),last:performance.now(),changes:[],trimmed:0};
 new MutationObserver(list=>{const t=performance.now();q.last=t;
  for(const m of list)q.changes.push([t,m.target]);
  if(q.changes.length>4000){q.trimmed=q.changes[q.changes.length-2001][0];q.changes.splice(0,q.changes.length-2000);}
 }).observe(document.documentElement,{subtree:true,childList:true,attributes:true,characterData:true});
}
const condition=arguments[0],selector=arguments[1],text=arguments[2],quiet=arguments[3],now=performance.now();
const pick=()=>[...document.querySelectorAll(selector||'body')];
const shown=n=>n.checkVisibility({checkOpacity:true,checkVisibilityCSS:true});
if (condition==='visible') return pick().some(shown);
if (condition==='hidden') return !pick().some(shown);
// A code in an editable box is no text of the page: nobody is told whether it starts with a guess.
const plainText=n=>{
 for(let at=n;at;at=at.parentElement?.closest('[contenteditable],[role]'))if(secretRule.of(at))return '';
 let all=n.innerText;
 for(const box of n.querySelectorAll('[contenteditable],[role]'))if(secretRule.of(box)&&box.innerText.trim())all=all.replaceAll(box.innerText.trim(),'\u0000');
 return all;};
if (condition==='text') return pick().some(n=>shown(n)&&plainText(n).includes(text));
if (condition==='quiet') {
 const q=window.__v3Quiet;
 if (!selector) return now-q.last>=quiet;
 const roots=pick();
 // A missing target, or dropped history inside the window, cannot prove quiet.
 if (!roots.length||q.trimmed>now-quiet) return false;
 let last=q.start;
 for (const [t,target] of q.changes) if (t>last&&roots.some(r=>r.contains(target))) last=t;
 return now-last>=quiet;
}
// Endless animations such as spinners never finish, so only finite running ones count.
if (condition==='animations_done') return (selector?pick().flatMap(n=>n.getAnimations({subtree:true})):document.getAnimations())
 .every(a=>a.playState!=='running'||(a.effect&&a.effect.getTiming().iterations===Infinity));
if (condition==='network_idle') {
 const last=Math.max(0,...performance.getEntriesByType('resource').map(e=>e.responseEnd));
 return document.readyState==='complete'&&now-last>=quiet;
}
return false;
"#
);

/// The app's boot stage: `ready`, `signed_out` or `booting`.
/// The page's main areas, for a `read` without a selector: up to 12 landmarks and labelled
/// regions, each with a selector that reads it alone and its text length.
pub const AREAS: &str = r#"
/* V3_AREAS */
const pick=[...document.querySelectorAll('main,nav,aside,header,footer,dialog[open],[role=main],[role=navigation],[role=dialog],[role=region][aria-label],section[aria-label]')]
  .filter(n=>n.checkVisibility&&n.checkVisibility()).slice(0,40);
const css=n=>n.id?'#'+CSS.escape(n.id):n.getAttribute('aria-label')?n.localName+'[aria-label="'+n.getAttribute('aria-label').replace(/"/g,'\\"')+'"]':n.classList.length?n.localName+'.'+[...n.classList].slice(0,2).map(c=>CSS.escape(c)).join('.'):n.localName;
const out=[];
for(const n of pick){const selector=css(n);if(out.some(a=>a.selector===selector))continue;
  out.push({selector,label:(n.getAttribute('aria-label')||n.localName).slice(0,arguments[0]||60),chars:(n.innerText||'').length});
  if(out.length>=12)break;}
return out;
"#;

pub const READY: &str = r#"
/* V3_BOOT */
// The app's own boot signals (web/boot/boot.js): revealed once the app is ready, curtain removed after.
const shown=n=>n&&n.checkVisibility({checkOpacity:true,checkVisibilityCSS:true});
if (shown(document.querySelector('input[name=password]'))) return 'signed_out';
if (window.__boot&&window.__boot.revealed&&!document.getElementById('boot-curtain')) return 'ready';
return 'booting';
"#;

/// Scrolls the target's nearest scroll container, or the page.
pub const SCROLL: &str = r#"
/* V3_SCROLL */
// The app scrolls inside panels, so act on the target's nearest scroll container and say which it was.
const el=arguments[0]?document.querySelector(arguments[0]):null,dx=arguments[1],dy=arguments[2];
if (arguments[0]&&!el) return {missing:true};
const scroller=n=>{for(let x=n;x&&x!==document.body&&x!==document.documentElement;x=x.parentElement){
 const st=getComputedStyle(x);if(/(auto|scroll)/.test(st.overflowY+' '+st.overflowX)&&(x.scrollHeight>x.clientHeight||x.scrollWidth>x.clientWidth))return x;}
 return document.scrollingElement;};
const s=el?scroller(el):document.scrollingElement;
if (el&&!dx&&!dy) el.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'});
else s.scrollBy({left:dx,top:dy,behavior:'instant'});
const name=n=>n===document.scrollingElement?'page':n.tagName.toLowerCase()+(n.id?'#'+n.id:'')+(typeof n.className==='string'&&n.className.trim()?'.'+n.className.trim().split(/\s+/)[0]:'');
const b=el?el.getBoundingClientRect():null;
return {missing:false,container:name(s),scroll_x:Math.round(s.scrollLeft),scroll_y:Math.round(s.scrollTop),
 max_x:Math.max(0,s.scrollWidth-s.clientWidth),max_y:Math.max(0,s.scrollHeight-s.clientHeight),
 target_box:b?{x:Math.round(b.x),y:Math.round(b.y),width:Math.round(b.width),height:Math.round(b.height)}:null};
"#;

/// The focused element, with whether it is a credential field.
pub const FOCUS: &str = with_secret_rule!(
    r#"
/* V3_FOCUS */
// A field for a code, or something that holds or stands in one: its text is not named.
const coded=n=>{for(let at=n;at;at=at.parentElement?.closest('input,textarea,[contenteditable],[role]'))if(secretRule.of(at))return true;
 return [...n.querySelectorAll('[contenteditable],[role]')].some(at=>secretRule.of(at));};
const n=document.activeElement;
if (!n||n===document.body) return {tag:'body',id:null,label:'',secret:false};
const secret=n.matches('input[type=password],input[type=file]')||n.closest('[data-secret],[data-sensitive]')!==null||
 /password|secret|token|credential|api.?key/i.test([n.id,n.name,n.autocomplete].join(' '));
return {tag:n.tagName.toLowerCase(),id:n.id||null,label:(n.getAttribute('aria-label')||(n.matches('input,textarea,select')||coded(n)?'':n.innerText)||'').trim().replace(/\s+/g,' ').slice(0,arguments[0]||60),secret:secret};
"#
);

/// Browser-recorded load milestones for the current document.
pub const PERFORMANCE: &str = r#"
/* V3_PERFORMANCE */
// Browser-recorded milestones for the current document, in ms from the start of navigation.
return new Promise(resolve=>{
 const nav=performance.getEntriesByType('navigation')[0],paint=Object.fromEntries(performance.getEntriesByType('paint').map(e=>[e.name,e.startTime]));
 const found={lcp:null,cls:0,long:0,longest:0},r=v=>v==null?null:Math.round(v);
 const watch=(type,fn)=>{try{new PerformanceObserver(list=>list.getEntries().forEach(fn)).observe({type,buffered:true});}catch(error){}};
 watch('largest-contentful-paint',e=>{found.lcp=e.startTime;});
 watch('layout-shift',e=>{if(!e.hadRecentInput)found.cls+=e.value;});
 watch('longtask',e=>{found.long++;found.longest=Math.max(found.longest,e.duration);});
 setTimeout(()=>resolve({url_path:location.pathname,since_navigation_ms:r(performance.now()),
  time_to_first_byte_ms:r(nav&&nav.responseStart),dom_content_loaded_ms:r(nav&&nav.domContentLoadedEventEnd),load_ms:r(nav&&nav.loadEventEnd||null),
  first_paint_ms:r(paint['first-paint']),first_contentful_paint_ms:r(paint['first-contentful-paint']),largest_contentful_paint_ms:r(found.lcp),
  layout_shift_score:Math.round(found.cls*1000)/1000,long_tasks:found.long,longest_task_ms:r(found.longest),
  resources:performance.getEntriesByType('resource').length}),100);
});
"#;

/// The centre of the first rendered match.
pub const CENTER: &str = r#"
/* V3_CENTER */
const n=[...document.querySelectorAll(arguments[0])].find(x=>x.checkVisibility({checkVisibilityCSS:true}));
if (!n) return null;
const b=n.getBoundingClientRect();
return {x:Math.round(b.x+b.width/2),y:Math.round(b.y+b.height/2)};
"#;

/// A touch target's viewport centre and scroll offsets, brought into view first.
pub const TOUCH_TARGET: &str = r#"
/* V3_TOUCH_TARGET */
const n=[...document.querySelectorAll(arguments[0])].find(x=>x.checkVisibility({checkVisibilityCSS:true}));
if (!n) return null;
n.scrollIntoView({block:'nearest',inline:'nearest'});
const b=n.getBoundingClientRect();
return {x:Math.round(b.x+b.width/2),y:Math.round(b.y+b.height/2),scroll_left:Math.round(n.scrollLeft),scroll_top:Math.round(n.scrollTop)};
"#;

/// Starts recording who owns a touch gesture: the browser cancels the pointer and stops
/// letting the page cancel `touchmove` once it takes the pan for native scrolling.
pub const GESTURE_WATCH: &str = r#"
/* V3_GESTURE_WATCH */
const g={pointercancel:0,touchmove:0,uncancelable:0,prevented:0};
const opts={capture:true,passive:true};
const cancel=()=>{g.pointercancel++;};
const move=e=>{g.touchmove++;if(!e.cancelable)g.uncancelable++;setTimeout(()=>{if(e.defaultPrevented)g.prevented++;},0);};
addEventListener('pointercancel',cancel,opts);addEventListener('touchmove',move,opts);
window.__v3Gesture={g,stop(){removeEventListener('pointercancel',cancel,opts);removeEventListener('touchmove',move,opts);delete window.__v3Gesture;return g;}};
return true;
"#;

/// Stops the gesture recording and returns its counts.
pub const GESTURE_READ: &str = r#"
/* V3_GESTURE_READ */
return window.__v3Gesture?window.__v3Gesture.stop():null;
"#;

/// Starts counting DOM changes on the page or under a selector's outermost matches: kinds,
/// attribute names and the most changed elements, never text or attribute values.
pub const MUTATIONS_START: &str = r#"
/* V3_MUTATIONS_START */
if (window.__v3Mutations) window.__v3Mutations.observer.disconnect();
const sel=arguments[0];
const roots=sel?[...document.querySelectorAll(sel)].filter((node,i,all)=>!all.some(other=>other!==node&&other.contains(node)))
 :[document.documentElement];
if (!roots.length) {delete window.__v3Mutations;return {missing:true,matches:0};}
const name=n=>{if(n&&n.nodeType!==1)n=n.parentElement;if(!n)return '';
 return n.tagName.toLowerCase()+(n.id?'#'+n.id:'')+(typeof n.className==='string'&&n.className.trim()?'.'+n.className.trim().split(/\s+/).slice(0,2).join('.'):'');};
const w={t0:performance.now(),matches:roots.length,counts:{records:0,added_nodes:0,removed_nodes:0,attributes:0,text:0},
 attrs:new Map(),els:new Map(),elements_truncated:false};
w.take=list=>{const t=Math.round(performance.now()-w.t0);for(const m of list){w.counts.records++;
 if(m.type==='childList'){w.counts.added_nodes+=m.addedNodes.length;w.counts.removed_nodes+=m.removedNodes.length;}
 else if(m.type==='attributes'){w.counts.attributes++;if(w.attrs.size<200||w.attrs.has(m.attributeName))w.attrs.set(m.attributeName,(w.attrs.get(m.attributeName)||0)+1);}
 else w.counts.text++;
 const key=name(m.target);let e=w.els.get(key);
 if(!e){if(w.els.size>=500){w.elements_truncated=true;continue;}e={element:key,count:0,first_ms:t,last_ms:t};w.els.set(key,e);}
 e.count++;e.last_ms=t;}};
w.observer=new MutationObserver(w.take);
for (const r of roots) w.observer.observe(r,{subtree:true,childList:true,attributes:true,characterData:true});
window.__v3Mutations=w;
return {missing:false,matches:roots.length};
"#;

/// Stops the DOM-change count and returns it, most changed elements first.
pub const MUTATIONS_READ: &str = r#"
/* V3_MUTATIONS_READ */
const w=window.__v3Mutations,limit=arguments[0];
if (!w) return null;
w.take(w.observer.takeRecords());w.observer.disconnect();delete window.__v3Mutations;
const top=(rows,key)=>rows.sort((a,b)=>b[key]-a[key]).slice(0,limit);
return {watched_ms:Math.round(performance.now()-w.t0),matches:w.matches,...w.counts,
 attributes_changed:top([...w.attrs].map(([name,count])=>({name,count})),'count'),
 elements:top([...w.els.values()],'count'),distinct_elements:w.els.size,elements_truncated:w.elements_truncated};
"#;

/// Re-checks an input target at dispatch against the region last read.
pub const TARGET: &str = with_secret_rule!(
    r#"
/* V3_TARGET */
// A field for a code known by its label or hint only; a card is none a sign-in asks for.
const coded=n=>n.matches('input')&&secretRule.of(n)&&!/cc-|card|cvc|cvv|csc|cvn|ccnum/i.test(
 [n.id,n.name,n.autocomplete,n.placeholder,n.getAttribute('aria-label'),...[...(n.labels||[])].map(l=>l.textContent)].join(' '));
const credential=n=>coded(n)||n.matches('input')&&['password','email','text','tel','number',''].includes(n.getAttribute('type')||'')&&
 (n.type==='password'||n.type==='email'||/user|e-?mail|login|otp|one.?time|code|pass/i.test([n.id,n.name,n.autocomplete].join(' ')));
const target=document.querySelector(arguments[0]);
// The target must lie inside a region the agent read; other parts of the page may change freely.
const observed=[...document.querySelectorAll(arguments[1]||'body')];
if (!target||!target.isConnected||!observed.some(region=>region.contains(target))) return {allowed:false};
const secret=target.matches('input[type=password],input[type=file]') || target.closest('[data-secret],[data-sensitive]')!==null ||
 /password|secret|token|credential|api.?key/i.test([target.id,target.name,target.autocomplete].join(' '));
// The visible label (never an input value) lets the result say what was actually used.
const label=(target.getAttribute('aria-label')||([target,...target.querySelectorAll('[contenteditable],[role]')].some(n=>secretRule.of(n))?'':target.innerText)||'').trim().slice(0,arguments[2]||80);
return {allowed:true,secret:secret,credential:credential(target),href:target.closest('a[href]')?.href||'',tag:target.tagName.toLowerCase(),label:label};
"#
);

/// Whether an element is a sign-in field a vault value may go into; with a second argument `true` only
/// a password field. What the website filled in itself (a remembered user name) makes room.
pub const CREDENTIAL: &str = with_secret_rule!(
    r#"
/* V3_CREDENTIAL */
// A field for a code known by its label or hint only; a card is none a sign-in asks for.
const coded=n=>n.matches('input')&&secretRule.of(n)&&!/cc-|card|cvc|cvv|csc|cvn|ccnum/i.test(
 [n.id,n.name,n.autocomplete,n.placeholder,n.getAttribute('aria-label'),...[...(n.labels||[])].map(l=>l.textContent)].join(' '));
const credential=n=>coded(n)||n.matches('input')&&['password','email','text','tel','number',''].includes(n.getAttribute('type')||'')&&
 (n.type==='password'||n.type==='email'||/user|e-?mail|login|otp|one.?time|code|pass/i.test([n.id,n.name,n.autocomplete].join(' ')));
const n=arguments[0];
if (!credential(n)||(arguments[1]===true&&n.type!=='password')) return false;
if (n.value&&!n.readOnly) {n.value='';n.dispatchEvent(new Event('input',{bubbles:true}));}
return true;
"#
);

/// Whether literal text typed into an element would land in a field for a password, a code, a PIN
/// or a card: the element itself, the one its label stands for, or one inside it.
pub const SECRET_FIELD: &str = with_secret_rule!(
    r#"
/* V3_SECRET_FIELD */
const n=arguments[0];
if (secretRule.of(n)) return true;
if (n.matches('input,textarea,select')||n.isContentEditable) return false;
// What is typed into a frame lands in whatever field it has chosen.
if (n.matches('iframe,frame,object,embed')) return true;
const inside=(root,depth)=>[...root.querySelectorAll('*')].some(x=>(x.matches('input,textarea,[contenteditable],[role]')&&secretRule.of(x))||Boolean(x.shadowRoot&&depth<20&&inside(x.shadowRoot,depth+1)));
return Boolean(n.control&&secretRule.of(n.control))||Boolean(n.shadowRoot&&inside(n.shadowRoot,0))||inside(n,0);
"#
);

/// Whether a visible password field asks the user to sign in.
pub const SIGNIN: &str = r#"
/* V3_SIGNIN */
// A visible password field means the site is asking to sign in.
return [...document.querySelectorAll('input[type=password]')].some(n=>n.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}));
"#;

/// The page the app's shell shows, without its leading `#`: the shell writes it
/// (web/shell/shell.js `showAddress`) before it draws that page. Empty while the app starts.
pub const ROUTE: &str = r#"
/* V3_ROUTE */
return document.body?.dataset.route || '';
"#;

/// Covers credentials and editable content before a capture, also in the page's own frames and
/// open shadow roots, and above an open dialog.
pub const MASK: &str = with_secret_rule!(
    r#"
/* V3_MASK */
const boxes=[],whole={left:0,top:0,right:innerWidth,bottom:innerHeight};
const add=(rect,x,y,clip)=>{
 const left=Math.max(rect.left+x,clip.left),top=Math.max(rect.top+y,clip.top);
 const right=Math.min(rect.right+x,clip.right),bottom=Math.min(rect.bottom+y,clip.bottom);
 if (right>left&&bottom>top&&boxes.length<2000) boxes.push({left,top,width:right-left,height:bottom-top});
};
const FIELDS='input,textarea,[data-secret],[data-sensitive]';
const field=n=>n.matches(FIELDS)||(n.matches('[contenteditable],[role]')&&secretRule.of(n));
const innerOf=n=>{try {return /^i?frame$/i.test(n.tagName)?n.contentDocument:null;} catch(error) {return null;}};
const anyField=(root,depth)=>[...root.querySelectorAll('*')].some(n=>field(n)||(depth<20&&((n.shadowRoot&&anyField(n.shadowRoot,depth+1))||(innerOf(n)&&anyField(innerOf(n),depth+1)))));
const plain=n=>{
 for (let at=n;at;at=at.assignedSlot||at.parentElement||at.getRootNode().host) {
  const s=getComputedStyle(at);
  if ((s.transform!=='none'&&!/^matrix\(1, 0, 0, 1, [-\d.e]+, [-\d.e]+\)$/.test(s.transform))||(s.scale&&s.scale!=='none')||(s.rotate&&s.rotate!=='none')||(s.zoom&&s.zoom!=='1'&&s.zoom!=='normal')) return false;
 }
 return true;
};
const scan=(root,x,y,clip,depth)=>{
 for (const n of root.querySelectorAll('*')) {
  if (field(n)) add(n.getBoundingClientRect(),x,y,clip);
  if (depth>=20) continue;
  if (n.shadowRoot) scan(n.shadowRoot,x,y,clip,depth+1);
  // Another website's frame cannot be looked into.
  const inner=innerOf(n);
  if (!inner) continue;
  const rect=n.getBoundingClientRect(),style=getComputedStyle(n);
  const box={left:Math.max(clip.left,rect.left+x),top:Math.max(clip.top,rect.top+y),right:Math.min(clip.right,rect.right+x),bottom:Math.min(clip.bottom,rect.bottom+y)};
  // Drawn larger, smaller or turned: places inside it cannot be told, so it is covered whole.
  if (!plain(n)) {if (anyField(inner,0)) add(rect,x,y,clip);}
  else scan(inner,x+rect.left+n.clientLeft+parseFloat(style.paddingLeft||0),y+rect.top+n.clientTop+parseFloat(style.paddingTop||0),box,depth+1);
 }
};
const walk=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
let node,count=0;
while ((node=walk.nextNode()) && ++count<=5000) {
 if ((node.nodeValue.includes(arguments[0]) || (arguments[1] && node.nodeValue.includes(arguments[1]))) && node.parentElement) add(node.parentElement.getBoundingClientRect(),0,0,whole);
}
scan(document,0,0,whole,0);
const layer=document.createElement('div');
layer.setAttribute('data-v3-private-mask','1');
// The page's own styles cannot fade, move or hide the covers.
const firm=(el,more)=>{for (const [name,value] of Object.entries({all:'initial',display:'block',opacity:'1',visibility:'visible',transform:'none',translate:'none',scale:'none',
 rotate:'none',filter:'none','clip-path':'none',transition:'none',animation:'none',...more})) el.style.setProperty(name,value,'important');};
firm(layer,{position:'fixed',inset:'0',width:'100vw',height:'100vh','max-width':'none','max-height':'none',margin:'0',border:'0',padding:'0',
 background:'transparent',overflow:'visible','pointer-events':'none','z-index':'2147483647'});
for (const box of boxes) {
 const mask=document.createElement('div');
 firm(mask,{position:'fixed',left:box.left+'px',top:box.top+'px',width:box.width+'px',height:box.height+'px',background:'#555'});
 layer.appendChild(mask);
}
document.documentElement.appendChild(layer);
// Above an open dialog too, which is drawn over everything else whatever its z-index.
if (boxes.length) try {layer.popover='manual';layer.showPopover();} catch(error) {layer.removeAttribute('popover');}
return boxes.length;
"#
);

/// Removes the capture masks.
pub const UNMASK: &str = r#"
/* V3_UNMASK */
document.querySelectorAll('[data-v3-private-mask]').forEach(node=>node.remove());
"#;

/// The innermost element under the pointer that matches :hover, with its visible label.
pub const HOVER: &str = with_secret_rule!(
    r#"
/* V3_HOVER */
// A field for a code, or something that holds or stands in one: its text is not named.
const coded=n=>{for(let at=n;at;at=at.parentElement?.closest('input,textarea,[contenteditable],[role]'))if(secretRule.of(at))return true;
 return [...n.querySelectorAll('[contenteditable],[role]')].some(at=>secretRule.of(at));};
// The deepest hovered element, so a hover style, tooltip or pointer handler can be attributed.
const chain=[...document.querySelectorAll(':hover')];
const n=chain[chain.length-1];
if (!n) return {tag:'body',id:null,label:''};
return {tag:n.tagName.toLowerCase(),id:n.id||null,
 label:(n.getAttribute('aria-label')||n.getAttribute('title')||(n.matches('input,textarea,select')||coded(n)?'':n.innerText)||'').trim().replace(/\s+/g,' ').slice(0,arguments[0]||60)};
"#
);
