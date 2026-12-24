import {createChoiceRow,createConfigForm,createConfigList,createNumberRow,createSelectRow,createToggleRow} from '../../../components/config-rows/config-rows.js';
import {getAt,nest,mergePatch} from '../../../components/appearance-rows/appearance-model.js';
// Identity → Website chat widget, "Layout and size": whether a website shows the chat as a floating window or as a side
// panel, and how big each is. The values are part of the agent's `web` look overlay (chat-widget.json's widget.layout and
// widget.window, widget layer), so saving them does not sign widget visitors out. The Chat configurator and the Chat
// designer hold drafts of the same overlay: they hear `widget-layout-saved` on the shared `stage` and move onto it.

/** Event on the Identity page's stage after a save: detail is the saved look document. */
export const LAYOUT_SAVED='widget-layout-saved';
/** The page's settings: form key → where the value sits under a component's widget layer. A size covers two keys. */
const SETTINGS={
 layout:['widget.layout',['layout']],
 side:['widget.layout',['panel','side']],
 make_room:['widget.layout',['panel','make_room']],
 start_open:['widget.layout',['panel','start_open']],
 resizable:['widget.window',['window','resizable']],
};
const SIZES={
 panel_width:['widget.layout',['panel','width']],
 window_width:['widget.window',['window','width']],
 window_height:['widget.window',['window','height']],
};
/** What each size may be in either unit, and the value choosing that unit starts from. */
const share=start=>({min:10,max:100,start});
const RANGES={
 panel_width:{px:{min:300,max:2000,start:400},'%':share(30)},
 window_width:{px:{min:300,max:2000,start:440},'%':share(30)},
 window_height:{px:{min:320,max:2000,start:620},'%':share(70)},
};
const TITLES={panel_width:'Panel width',window_width:'Window width',window_height:'Window height'};
const unitPath=path=>[...path.slice(0,-1),path.at(-1)+'_unit'];

/** The form's values as the agent's website chat has them now. */
export function layoutValues(effective){
 const at=([component,path])=>getAt(effective?.components?.[component]?.widget,path);
 return {...Object.fromEntries(Object.entries(SETTINGS).map(([key,where])=>[key,at(where)])),
  ...Object.fromEntries(Object.entries(SIZES).map(([key,[component,path]])=>[key,{width:at([component,path]),unit:at([component,unitPath(path)])||'px'}]))};
}
/** The look patch for what changed between two sets of form values; a size always goes with its unit. */
export function layoutPatch(before,after){
 let patch={};
 const add=(component,path,value)=>{patch=mergePatch(patch,{[component]:{widget:nest(path,value)}})};
 for(const [key,[component,path]] of Object.entries(SETTINGS))if(after[key]!==before[key])add(component,path,after[key]);
 for(const [key,[component,path]] of Object.entries(SIZES)){
  if(after[key].width===before[key].width&&after[key].unit===before[key].unit)continue;
  add(component,path,after[key].width);add(component,unitPath(path),after[key].unit);
 }
 return patch;
}

export async function renderWidgetLayout(section,request,{agentId,stage}){
 const path='/agents/'+encodeURIComponent(agentId)+'/chat-config/web';
 const heading=document.createElement('h4');heading.className='ac-subheading';heading.textContent='Layout and size';
 const status=document.createElement('p');status.className='ac-hint';status.setAttribute('role','status');
 const host=document.createElement('div');host.dataset.widgetLayout='';host.append(heading,status);section.append(host);
 let saved;try{saved=layoutValues((await request(path)).effective)}catch(error){status.textContent='Layout settings unavailable: '+error.message;return}
 const form=createConfigForm(host,{saveLabel:'Save layout',onSave:async values=>{
  for(const [key,title] of Object.entries(TITLES)){
   const {width,unit}=values[key],{min,max}=RANGES[key][unit];
   if(!(width>=min&&width<=max))throw Error(title+' must be '+min+' to '+max+(unit==='%'?'%.':' px.'));
  }
  const patch=layoutPatch(saved,values);
  // Only these settings are written, so the look's latest revision is the right one to write on.
  const now=await request(path);
  const next=await request(path,'PATCH',{patch,expected_revision:now.revision});
  saved=layoutValues(next.effective);status.textContent='Layout saved. Websites use it from the next page they load.';
  stage.dispatchEvent(new CustomEvent(LAYOUT_SAVED,{detail:next}));
 }});
 const add=(create,list,key,options)=>create(list,{key,form,value:saved[key],...options});
 const size=(list,key,options)=>add(createNumberRow,list,key,{title:TITLES[key],units:['px','%'],ranges:RANGES[key],...options});
 add(createChoiceRow,createConfigList(host,{label:'Layout'}),'layout',{title:'Layout',options:[
  {value:'floating',title:'Floating window',hint:'A window over the page, opened with the chat button.'},
  {value:'panel',title:'Side panel',hint:'A full-height panel at the edge of the page. Phones still get the floating window.'}]});
 const group=title=>{const label=document.createElement('div');label.className='ac-label stp-area';label.textContent=title;host.append(label);return createConfigList(host,{label:title})};
 const panel=group('Side panel');
 size(panel,'panel_width',{hint:'Pixels, or a share of the visitor’s browser window.'});
 add(createSelectRow,panel,'side',{title:'Side',options:[['right','Right'],['left','Left']]});
 add(createSelectRow,panel,'make_room',{title:'When open',hint:'Where pushing would leave the page too narrow, the panel slides over it instead.',
  options:[['push','Push the page over'],['over','Slide over the page']]});
 add(createToggleRow,panel,'start_open',{title:'Start open',hint:'Open on a visitor’s first page. It stays closed on phones and where it would cover the page.'});
 const floating=group('Floating window');
 size(floating,'window_width');
 size(floating,'window_height');
 add(createToggleRow,group('Both layouts'),'resizable',{title:'Visitors can resize',hint:'Their size is remembered on that website and used instead of yours.'});
 form.attach();
}
