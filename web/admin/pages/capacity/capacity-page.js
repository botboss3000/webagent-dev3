import { readCapacity, capacityModel, MARKS } from './capacity.js';
import { unfold } from '../../../components/motion/motion.js';
// App → Capacity (administrator only): can this server take more load, and is anything already
// refusing people? One request every 5 s while the page is visible (no push stream carries these
// numbers), paused while hidden and refreshed on return. Updates patch values in place, so open
// sections, scroll position and focus stay as they are.
const POLL_MS=5000;

/** Mount the page into `host`; return a disposer. */
export async function mountCapacity(host){
  host._capacityDispose?.();
  let stopped=false,paused=false,timer=0,controller=null,view=null,fetchedAt=0;
  const visible=()=>host.isConnected&&!host.closest('[hidden]')&&!document.hidden;
  const observer=new MutationObserver(()=>{if(!host.isConnected)dispose();});
  function dispose(){
    stopped=true;clearTimeout(timer);controller?.abort();observer.disconnect();
    document.removeEventListener('visibilitychange',onVisibility);
    if(host._capacityDispose===dispose)delete host._capacityDispose;
  }
  function onVisibility(){if(!document.hidden&&!paused&&!stopped)void refresh();}
  host._capacityDispose=dispose;
  observer.observe(document.body,{childList:true,subtree:true});
  document.addEventListener('visibilitychange',onVisibility);
  if(!document.querySelector('link[data-capacity-style]')){
    const link=document.createElement('link');link.rel='stylesheet';link.href=new URL('./page.css',import.meta.url).href;
    link.dataset.capacityStyle='true';document.head.append(link);
  }

  const node=(tag,className,text)=>{const el=document.createElement(tag);if(className)el.className=className;if(text!==undefined)el.textContent=text;return el;};
  host.replaceChildren();host.classList.add('v3-capacity');
  const head=node('div','cap-head');
  const title=node('h2','','Capacity');
  const tools=node('div','cap-tools');
  const pause=node('button','btn','Pause');pause.type='button';pause.setAttribute('aria-pressed','false');
  const now=node('button','btn','Refresh now');now.type='button';
  tools.append(pause,now);head.append(title,tools);
  const verdict=node('p','cap-verdict');verdict.setAttribute('role','status');
  const mark=node('span','cap-mark'),verdictText=node('span');verdict.append(mark,verdictText);
  const detail=node('p','cap-detail');
  const tileGrid=node('div','cap-tiles grid grid-narrow');
  const sectionList=node('div','cap-sections grid grid-wide grid-top');
  const links=node('p','cap-links');
  links.append('Change limits: ');
  for(const [index,[label,href]] of [['Functions','/app?tab=app&appView=functions'],['All Settings','/app?tab=app&appView=all-settings']].entries()){
    if(index)links.append(' · ');const a=node('a','',label);a.href=href;links.append(a);
  }
  const help=node('p','cap-help','Each number is judged against its own limit: Watch from the share set in config/system/capacity.json, Problem at the limit, and Unavailable (a problem) when it cannot be read. Numbers marked "Not measured yet" arrive with a later release. Counts reset when a process restarts.');
  host.append(head,verdict,detail,tileGrid,sectionList,links,help);

  const tiles=new Map(),sections=new Map();
  function openSection(id,scroll){
    const section=sections.get(id);if(!section)return;
    section.toggle.setAttribute('aria-expanded','true');section.body.hidden=false;
    if(scroll){section.root.scrollIntoView({block:'start',behavior:'smooth'});section.toggle.focus({preventScroll:true});}
  }
  function paintTile(tile){
    let entry=tiles.get(tile.key);
    if(!entry){
      const button=node('button','cap-tile card card-action card-number');button.type='button';
      const label=node('span','card-label',tile.label),value=node('span','card-value'),state=node('span','cap-tile-state');
      button.append(label,value,state);button.onclick=()=>openSection(tile.section,true);
      tileGrid.append(button);entry={button,value,state};tiles.set(tile.key,entry);
    }
    entry.button.dataset.level=tile.level;entry.value.textContent=tile.value;
    const [symbol,word]=MARKS[tile.level]||MARKS.unavailable;entry.state.textContent=symbol+' '+word;
  }
  function paintField(row,field){
    row.root.dataset.level=field.level||'';
    row.label.textContent=field.label;row.label.hidden=!field.label;
    const [symbol]=field.level?MARKS[field.level]||MARKS.unavailable:[''];
    row.value.textContent=(field.level&&field.level!=='normal'?symbol+' ':'')+field.value;
    row.bar.hidden=typeof field.bar!=='number';
    if(typeof field.bar==='number')row.fill.style.width=(field.bar*100).toFixed(1)+'%';
  }
  function paintSection(section){
    let entry=sections.get(section.id);
    if(!entry){
      const root=node('section','cap-section');
      const toggle=node('button','cap-section-head');toggle.type='button';
      const name=node('span','cap-section-title'),badge=node('span','cap-section-badge');toggle.append(name,badge);
      const body=node('div','cap-section-body');body.id='capacity-section-'+section.id;
      toggle.setAttribute('aria-controls',body.id);
      toggle.setAttribute('aria-expanded','false');body.hidden=true;
      toggle.onclick=()=>{const expanded=toggle.getAttribute('aria-expanded')==='true';toggle.setAttribute('aria-expanded',String(!expanded));body.hidden=expanded;void unfold(body,!expanded);};
      root.append(toggle,body);sectionList.append(root);
      entry={root,toggle,name,badge,body,rows:[]};sections.set(section.id,entry);
    }
    entry.name.textContent=section.title;entry.badge.textContent=section.badge||'';entry.badge.hidden=!section.badge;
    // Patch rows by position: keep existing nodes, add or drop only the difference.
    section.fields.forEach((field,index)=>{
      let row=entry.rows[index];
      if(!row){
        const root=node('div','cap-field');const label=node('span','cap-field-label'),value=node('span','cap-field-value');
        const bar=node('span','cap-bar'),fill=node('span','cap-bar-fill');bar.append(fill);bar.setAttribute('aria-hidden','true');
        root.append(label,value,bar);entry.body.append(root);row={root,label,value,bar,fill};entry.rows.push(row);
      }
      paintField(row,field);
    });
    for(const row of entry.rows.splice(section.fields.length))row.root.remove();
  }
  function paint(){
    const model=capacityModel(view,{nowMs:Date.now(),fetchedAtMs:fetchedAt});
    const state=model.verdict.state;
    verdict.dataset.level=state;
    mark.textContent=(MARKS[state]||MARKS.unavailable)[0]+' ';
    verdictText.textContent=state==='loading'?'Loading capacity…':state==='unavailable'?'Unavailable — '+model.verdict.text:model.verdict.text;
    if(model.verdict.detail)detail.textContent=model.verdict.detail+(paused?' · paused':'');
    else if(paused)detail.textContent='paused';
    for(const tile of model.tiles)paintTile(tile);
    for(const section of model.sections)paintSection(section);
    // A Needs attention list that gains entries opens itself once; it never closes on its own.
    const attention=sections.get('attention');
    if(attention&&model.reasons.length&&attention.toggle.dataset.autoOpened!=='true'){attention.toggle.dataset.autoOpened='true';openSection('attention',false);}
  }
  async function refresh(){
    clearTimeout(timer);timer=0;
    if(stopped)return;
    if(visible()&&!paused){
      controller?.abort();controller=new AbortController();
      try{
        const result=await readCapacity(controller.signal);
        if(stopped)return;
        if(result.read_error&&view&&!view.read_error){verdict.dataset.level='unavailable';mark.textContent=MARKS.unavailable[0]+' ';verdictText.textContent='Unavailable — '+result.read_error+' (showing the last numbers read)';}
        else{view=result;fetchedAt=Date.now();paint();}
      }catch(error){if(error.name!=='AbortError')throw error;return;}
    }
    if(!stopped&&!paused)timer=setTimeout(()=>void refresh(),POLL_MS);
  }
  pause.onclick=()=>{
    paused=!paused;pause.textContent=paused?'Resume':'Pause';pause.setAttribute('aria-pressed',String(paused));
    if(paused){clearTimeout(timer);timer=0;controller?.abort();paint();}else void refresh();
  };
  now.onclick=()=>{if(paused){paused=false;pause.textContent='Pause';pause.setAttribute('aria-pressed','false');}void refresh();};
  paint();
  await refresh();
  return dispose;
}
