// Browser fixture: Identity → Website chat widget, "Layout and size" (widget-layout.js) beside the real Chat configurator, on
// a stubbed chat-config/web. It checks the values shown, a unit choice, that Save writes only what changed on the latest
// revision, and that the configurator, which holds a draft of the same document, takes the new layout in instead of undoing it.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const CSS=['shared-assets/shared/css/design-system.css','components/subpage-list/subpage-list.css','pages/agent/agents.css','pages/agent/identity/identity.css','components/option-list/option-list.css','components/models/save-indicator.css','components/tooltip/tooltip.css','components/button/button.css', 'components/config-controls/config-controls.css','components/config-rows/config-rows.css'];
// The shipped values and settings this page works with (chat-widget.json, chat-ui.settings.json): the check runs without config/.
const WIDGET={layout:'floating',panel:{side:'right',width:400,width_unit:'px',min_width:300,make_room:'push',page_min_width:700,start_open:false},
 window:{width:440,width_unit:'px',height:620,height_unit:'px',min_width:300,min_height:320,resizable:true,movable:true,radius:null,background:null,theme:null},
 launcher:{mode:'button',label:'Chat'}};
const setting=(name,type,component,key,extra={})=>({id:'web.widget.'+name,type,pointer:'/components/widget.'+component+'/{layer}/'+key,overlay_pointer:'/widget.'+component+'/{layer}/'+key,...extra});
const DESCRIPTORS={settings:[setting('layout','enum','layout','layout',{enum:['floating','panel']}),setting('panel_width','integer','layout','panel/width',{min:10,max:2000}),
 setting('window_width','integer','window','window/width',{min:10,max:2000}),setting('window_height_unit','enum','window','window/height_unit',{enum:['px','%']}),
 setting('window_height','integer','window','window/height',{min:10,max:2000}),setting('window_radius','integer','window','window/radius',{min:0,max:64}),
 setting('window_resizable','boolean','window','window/resizable'),setting('launcher_label','string','launcher','launcher/label',{max_length:200})]};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  const json=value=>{res.setHeader('content-type','application/json');res.end(JSON.stringify(value));};
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'+CSS.map(c=>`<link rel="stylesheet" href="/web/${c}">`).join('')+'<main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json')return json({enabled:false});
  if(u==='/config/web/chat-ui.settings.json')return json(DESCRIPTORS);
  if(u==='/config/web/looks.json')return json({looks:[]});
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(root+'/web/'))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [true,false]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1280,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error('pageerror: '+e.message);});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.evaluate(async({widget,settings,light})=>{
   document.body.classList.toggle('light-mode',light);
   const {createSubpageList}=await import('/web/components/subpage-list/subpage-list.js');
   const {renderAppearance}=await import('/web/pages/agent/identity/appearance.js');
   const {renderEmbedSettings}=await import('/web/pages/agent/identity/embed.js');
   const {layOver,mergePatch}=await import('/web/components/appearance-rows/appearance-model.js');
   const LAYERS=['common','desktop','mobile','widget'];
   const base={'widget.layout':{layout:widget.layout,panel:widget.panel},'widget.window':{window:widget.window},'widget.launcher':{launcher:widget.launcher}};
   const stub=window.stub={overlay:{},revision:7,patches:[]};
   const view=()=>structuredClone({overlay:stub.overlay,revision:stub.revision,warnings:[],
    inherited:{components:Object.fromEntries(Object.entries(base).map(([name,tree])=>[name,Object.fromEntries(LAYERS.map(layer=>[layer,tree]))])),styles:{}},
    effective:{components:Object.fromEntries(Object.entries(base).map(([name,tree])=>[name,Object.fromEntries(LAYERS.map(layer=>{
     const common=layOver(tree,stub.overlay[name]?.common);return [layer,layer==='common'?common:layOver(common,stub.overlay[name]?.[layer])];}))])),styles:{}}});
   const rows=settings.settings.filter(item=>/^web\.widget\./.test(item.id)).flatMap(item=>LAYERS.map(layer=>({id:item.id,owner:'agent_web_overlay',type:item.type,enum:item.enum,min:item.min,max:item.max,params:{layer}})));
   const request=async(url,method='GET',body)=>{
    if(url==='/auth/me')throw Error('signed out');
    if(url==='/agents/one/embed')return {revision:1,config:{enabled:true,allowed_origins:['https://example.com']}};
    if(url==='/agents/one/embed/triggers')return {revision:1,routing:'open_chat',rules:[]};
    if(url.startsWith('/config/settings'))return {settings:rows};
    if(url==='/agents/one/chat-config/chat')return {revision:1,overlay:{},effective:{}};
    if(url!=='/agents/one/chat-config/web')throw Error('Unscoped route '+url);
    if(method==='GET')return view();
    if(body.expected_revision!==stub.revision)throw Object.assign(Error('changed'),{status:409});
    stub.patches.push(structuredClone(body.patch));stub.overlay=mergePatch(stub.overlay,body.patch);stub.revision++;return view();
   };
   const register=window.register=createSubpageList(document.querySelector('#host'),{label:'Identity settings',categories:[{id:'website-chat-widget',hint:'Widget',icon:''},{id:'chat-configurator',hint:'Chat configurator',icon:''}]});
   await renderEmbedSettings(register.stage,request,{agentId:'one'});
   renderAppearance(register.stage,request,{agentId:'one',canManage:true});
   register.present();register.open('website-chat-widget');
  },{widget:WIDGET,settings:DESCRIPTORS,light:touch});
  const box=page.locator('[data-widget-layout]');
  const save=box.getByRole('button',{name:'Save layout'});
  const field=name=>box.getByRole('spinbutton',{name,exact:true});
  const choose=(name,value)=>box.getByRole('combobox',{name,exact:true}).evaluate((select,value)=>{select.value=value;select.dispatchEvent(new Event('change',{bubbles:true}));},value);
  await save.waitFor();
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),true,'no sideways scroll');
  assert.equal(await box.getByRole('radio',{name:/Floating window/}).isChecked(),true);
  assert.deepEqual([await field('Panel width').inputValue(),await field('Window width').inputValue(),await field('Window height').inputValue()],['400','440','620']);
  assert.equal(await save.isDisabled(),true,'nothing to save yet');
  await box.getByRole('radio',{name:/Side panel/}).check();
  // A unit has its own range: choosing % starts from a sensible share instead of reading 400 as a percentage.
  await choose('Panel width unit','%');
  assert.equal(await field('Panel width').inputValue(),'30');
  await field('Panel width').fill('250');await field('Panel width').blur();
  await save.click();
  await box.getByText('Panel width must be 10 to 100%.').waitFor();
  assert.equal(await page.evaluate(()=>stub.patches.length),0,'an impossible size is not sent');
  await field('Panel width').fill('35');await field('Panel width').blur();
  await choose('Side','left');
  await field('Window height').fill('700');await field('Window height').blur();
  if(process.env.SHOT)await page.screenshot({path:`${process.env.SHOT}/widget-layout-${touch?'phone':'desktop'}.png`,fullPage:true});
  // Someone saved another part of the look meanwhile: these settings still save, on the latest revision.
  await page.evaluate(()=>{stub.overlay={'widget.window':{common:{window:{radius:9}}}};stub.revision++;});
  await save.click();
  await page.waitForFunction(()=>stub.patches.length===1);
  assert.deepEqual(await page.evaluate(()=>stub.patches[0]),{'widget.layout':{widget:{layout:'panel',panel:{side:'left',width:35,width_unit:'%'}}},'widget.window':{widget:{window:{height:700,height_unit:'px'}}}},'only what changed');
  await box.getByText('Layout saved').waitFor();
  assert.equal(await save.isDisabled(),true);
  // The configurator links here for the layout and size, and has taken the saved values in: nothing of it is an unsaved change.
  await page.evaluate(()=>register.open('chat-configurator'));
  const configurator=page.locator('[data-chat-configurator]');
  assert.equal(await configurator.locator('.save-shelf').isHidden(),true,'no unsaved change');
  assert.equal(await configurator.getByRole('spinbutton',{name:/Website widget window (width|height)/}).count(),0,'the sizes moved');
  assert.equal(await configurator.getByRole('spinbutton',{name:/window radius/i}).inputValue(),'9','the rest stayed');
  // Going back to the app's look keeps where the chat sits.
  await configurator.getByRole('button',{name:'Use the app’s look for everything'}).click();
  await configurator.locator('.save-shelf').getByRole('button',{name:'Save',exact:true}).click();
  await page.waitForFunction(()=>stub.patches.length===2);
  assert.deepEqual(await page.evaluate(()=>stub.overlay),{'widget.layout':{widget:{layout:'panel',panel:{side:'left',width:35,width_unit:'%'}}},'widget.window':{widget:{window:{height:700,height_unit:'px'}}}});
  await configurator.getByRole('button',{name:'Website chat widget'}).click();
  await page.waitForTimeout(600);
  assert.equal(await save.isVisible(),true,'the link opens this page');
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
