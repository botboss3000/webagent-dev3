import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/model-analytics.css"><link rel="stylesheet" href="/web/components/models/save-indicator.css"><link rel="stylesheet" href="/web/pages/shared/abilities/ability-table.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/subpage-list/subpage-list.css"><main id="host" style="padding:12px;max-width:650px"></main>');return;}
  if(u==='/config/ui/vibrate.json'){res.setHeader('content-type','application/json');res.end('{"enabled":true,"impact":{"enabled":true,"duration_ms":10},"release":{"enabled":true,"duration_ms":17}}');return;}
  const file=path.resolve(root,'.'+u);
  if(!['ui','web'].some(top=>file.startsWith(path.join(root,top)+'/')))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
const wait=ms=>new Promise(r=>setTimeout(r,ms));
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const touch of [false,true]){
  const context=await browser.newContext({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:900}});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');

  // Rows that save as you go: a resolved save keeps the value, a failed one reverts and says why.
  const saved=await page.evaluate(async()=>{
   const rows=await import('/web/components/config-rows/config-rows.js');
   window.rowsModule=rows;
   const host=document.getElementById('host');const list=rows.createConfigList(host,{label:'Fixture'});
   window.saves=[];window.failNext=false;
   const onSave=key=>async value=>{await new Promise(r=>setTimeout(r,20));if(window.failNext){window.failNext=false;throw Error('Server said no');}saves.push([key,value]);};
   window.toggle=rows.createToggleRow(list,{title:'Enabled',hint:'Turns it on',value:false,onSave:onSave('enabled')});
   window.select=rows.createSelectRow(list,{title:'Mode',options:[['a','A'],['b','B']],value:'a',onSave:onSave('mode')});
   window.text=rows.createTextRow(list,{title:'Name',value:'one',maxLength:20,onSave:onSave('name')});
   window.number=rows.createNumberRow(list,{title:'Limit',value:9,min:0,max:10,onSave:onSave('limit')});
   window.choice=rows.createChoiceRow(list,{title:'Access',options:[{value:'open',title:'Open'},{value:'closed',title:'Closed',hint:'Nobody'}],value:'open',onSave:onSave('access')});
   window.long=rows.createLongTextRow(list,{title:'Prompt',value:'',defaultText:'The default prompt',maxLength:12,onSave:onSave('prompt')});
   window.read=rows.createReadTextRow(list,{title:'Skill',value:'# Skill text'});
   return {rows:list.children.length};
  });
  assert.equal(saved.rows,7);
  // The parts of bigger panels: a group that opens, a value per layout with its ticks and way back, a slider, an order.
  const parts=await page.evaluate(async()=>{
   const rows=window.rowsModule,c=await import('/web/components/config-controls/config-controls.js');const host=document.createElement('div');document.getElementById('host').after(host);
   host.style.padding='0 8px';/* the last quiet button reaches 8px into its card's padding */const said=[];let slider;
   const {group,stage}=rows.createConfigGroup(host,{title:'Group',count:2,fill:at=>{
    slider=c.createSlider({label:'Corner',value:4,min:0,max:40,unit:'px',onChange:v=>said.push(v)});
    rows.createValuesRow(at,{title:'Corner'}).addValue({ticks:c.createTicks({label:'Layouts',options:[{value:'phone',label:'Phone'}],onChange:(id,on)=>said.push(id+on)}).element,controls:[slider.element],onReset:()=>said.push('reset')});
    rows.createOrderRow(at,{title:'Attach',earlier:{words:'Earlier',onPress(){},disabled:true},later:{words:'Later',onPress:()=>said.push('later')},actions:[{label:'Remove',onPress:()=>said.push('remove')}]});}});
   const closed=stage.children.length;group.open=true;await new Promise(r=>setTimeout(r,50));
   slider.input.value='99';slider.input.dispatchEvent(new Event('change'));stage.querySelector('.ctl-tick input').click();
   for(const b of stage.querySelectorAll('button:not(:disabled)'))b.click();
   const wide=host.scrollWidth<=host.clientWidth;host.remove();return {closed,rows:2,said,wide};
  });
  assert.deepEqual(parts,{closed:0,rows:2,said:[40,'phonetrue','reset','later','remove'],wide:true});
  // A list: one empty field, the next once it is filled, none past the most there can be, and room again after a removal.
  const grown=await page.evaluate(async()=>{
   const host=document.createElement('div');document.getElementById('host').after(host);const said=[];
   const list=rowsModule.createListRow(rowsModule.createConfigList(host),{title:'Questions',each:'Question',max:3,maxLength:20,onSave:async v=>said.push(v)});
   const fields=()=>[...list.control.querySelectorAll('input')],counts=[fields().length];
   for(const text of ['one',' two ','three']){const at=fields().at(-1);at.focus();at.value=text;at.dispatchEvent(new Event('input',{bubbles:true}));at.blur();counts.push(fields().length);}
   list.control.querySelector('button').click();counts.push(fields().length);
   const out={counts,said,left:fields().map(one=>one.value),hidden:getComputedStyle(fields().at(-1).nextElementSibling).visibility,wide:host.scrollWidth<=host.clientWidth};host.remove();return out;
  });
  assert.deepEqual(grown,{counts:[1,2,3,3,3],said:[['one'],['one','two'],['one','two','three'],['two','three']],left:['two','three',''],hidden:'hidden',wide:true});
  // The field of several lines has the fields' look.
  assert.deepEqual(await page.locator('.ctl-area:has(textarea[aria-label="Prompt"])').evaluate(box=>{const s=getComputedStyle(box),f=getComputedStyle(document.querySelector('[aria-label="Name"]'));return [s.borderTopWidth,s.borderTopLeftRadius,s.backgroundColor===f.backgroundColor];}),['0px','6px',true]);
  // The rows' fields: a filled box, no line around it, small corners; a dropdown's words, and its open list's, end at the right.
  const drawn=await page.evaluate(()=>['Mode','Name','Limit'].map(name=>{const s=getComputedStyle(document.querySelector('[aria-label="'+name+'"]'));return [s.borderTopColor,s.borderTopLeftRadius,s.backgroundColor!=='rgba(0, 0, 0, 0)'];}));
  assert.deepEqual(drawn,Array(3).fill(['rgba(0, 0, 0, 0)','6px',true]));
  const mode=page.locator('select[aria-label="Mode"]');
  assert.equal(await mode.evaluate(field=>getComputedStyle(field).textAlign),'right');
  await mode.click();assert.equal(await page.locator('.ctl-select-option').first().evaluate(row=>getComputedStyle(row).textAlign),'right');
  await page.keyboard.press('Escape');
  // A brief row: its state field is drawn and placed as the dropdown is, and its hint is one line until the row is open.
  const brief=await page.evaluate(async()=>{
   const {createStateField}=await import('/web/components/config-controls/config-controls.js');
   const list=document.querySelector('.cfr-list'),state=createStateField();state.show('On request','request');
   const made=rowsModule.createBriefRow(list,{title:'A skill',hint:'What it is for. '.repeat(40),field:state.element});
   const box=element=>{const b=element.getBoundingClientRect(),s=getComputedStyle(element);return [b.width,b.height,Math.round(b.right),s.borderTopLeftRadius,s.fontSize];};
   const dropdown=document.querySelector('select[aria-label="Mode"]'),below=(field,row)=>field.getBoundingClientRect().top>=row.querySelector('.list-title').getBoundingClientRect().bottom;
   const out={state:box(state.element),dropdown:box(dropdown),below:[below(state.element,made.row),below(dropdown,dropdown.closest('.cfr-row'))],closed:made.hint.getBoundingClientRect().height};
   made.row.classList.add('list-row-open');out.open=made.hint.getBoundingClientRect().height;made.row.remove();return out;
  });
  assert.deepEqual(brief.state,brief.dropdown,'the state field has the dropdown’s box');
  assert.equal(brief.below[0],brief.below[1],'and drops under the title when it does');
  assert.ok(brief.closed<20&&brief.open>brief.closed*2,'the hint is one line, then whole');
  assert.deepEqual(await page.evaluate(()=>{
   const host=document.createElement('div');document.body.append(host);
   const {row,slot}=rowsModule.createControlRow(rowsModule.createConfigList(host),{title:'Own control',hint:'Drawn by the caller'});
   slot.append(document.createElement('button'));
   const found=[row.textContent.includes('Own control'),row.textContent.includes('Drawn by the caller'),row.contains(slot)&&host.contains(row)];host.remove();return found;
  }),[true,true,true],'a row can hold a control its caller makes');
  await page.locator('.conn-toggle-wrap').first().click();await wait(500);
  assert.deepEqual(await page.evaluate(()=>saves.at(-1)),['enabled',true]);
  await page.evaluate(()=>{window.failNext=true;});
  await page.locator('.conn-toggle-wrap').first().click();await wait(700);
  assert.equal(await page.evaluate(()=>toggle.getValue()),true,'a failed save reverts the switch');
  assert.match(await page.locator('.cfr-error').first().textContent(),/Server said no/);
  await page.selectOption('select[aria-label="Mode"]','b');await wait(300);
  assert.deepEqual(await page.evaluate(()=>saves.at(-1)),['mode','b']);
  await page.fill('input[aria-label="Name"]','two');await page.locator('input[aria-label="Name"]').blur();await wait(300);
  assert.deepEqual(await page.evaluate(()=>saves.at(-1)),['name','two']);
  await page.click('button[aria-label="Increase Limit"]');await wait(300);
  assert.deepEqual(await page.evaluate(()=>saves.at(-1)),['limit',10]);
  assert.equal(await page.locator('button[aria-label="Increase Limit"]').isDisabled(),true,'the stepper stops at max');
  await page.locator('.ctl-choice',{hasText:'Closed'}).click();await wait(300);
  assert.deepEqual(await page.evaluate(()=>saves.at(-1)),['access','closed']);
  const editor=page.locator('textarea[aria-label="Prompt"]'),standIn=editor.locator('+ .ctl-area-default'),count=page.locator('.ctl-area-count').first();
  assert.equal(await standIn.innerText(),'The default prompt','an empty field shows the default');assert.equal((await count.innerText()).replace(/\s+/g,''),'0/12');
  await editor.click();await page.keyboard.type('abcdefghijklmnop');await wait(1200);
  assert.deepEqual(await page.evaluate(()=>saves.at(-1)),['prompt','abcdefghijkl'],'typing stops at maxLength');
  assert.equal((await count.innerText()).replace(/\s+/g,''),'12/12');assert.equal(await standIn.isVisible(),false);
  // It grows with its text, then scrolls; a long default is read by scrolling the empty field.
  const tall=await page.evaluate(()=>{
   const host=document.createElement('div');document.body.append(host);
   const row=rowsModule.createLongTextRow(rowsModule.createConfigList(host),{title:'Tall',minHeight:80,maxHeight:200}),area=row.control,box=area.parentElement,high=()=>Math.round(box.getBoundingClientRect().height),out=[high()];
   row.setValue('line\n'.repeat(7));out.push(high());row.setValue('line\n'.repeat(60));out.push(high());row.setValue('');row.setDefaultText('default\n'.repeat(60));out.push(high(),box.scrollHeight>box.clientHeight,area.value);host.remove();return out;
  });
  assert.equal(tall[0],80);assert.ok(tall[1]>100&&tall[1]<200,'it grows: '+tall);assert.deepEqual(tall.slice(2),[200,200,true,'']);
  // The corner beside the count sets its height, between its least and its most; typing then leaves that height.
  await page.evaluate(()=>{const host=document.createElement('div');host.id='pull';document.body.prepend(host);window.pulled=rowsModule.createLongTextRow(rowsModule.createConfigList(host),{title:'Pull',value:'short',maxLength:900,minHeight:80,maxHeight:200});});
  const grip=page.locator('#pull .ctl-area-grip'),high=()=>page.locator('#pull .ctl-area-text').evaluate(box=>Math.round(box.getBoundingClientRect().height));
  const pull=async by=>{const box=await grip.boundingBox(),x=box.x+box.width-8,y=box.y+box.height-8;await page.mouse.move(x,y);await page.mouse.down();await page.mouse.move(x,y+by,{steps:4});await page.mouse.up();return high();};
  assert.equal(await high(),80);assert.equal(await pull(50),130);assert.equal(await page.evaluate(()=>document.activeElement===pulled.control),false,'pulling does not start typing');
  await page.evaluate(()=>{pulled.setValue('line\n'.repeat(40));});assert.equal(await high(),130);assert.equal(await pull(400),200);assert.equal(await pull(-400),80);
  await page.evaluate(()=>document.getElementById('pull').remove());
  assert.equal(await page.locator('.rte-doc[aria-label="Skill"]').getAttribute('contenteditable'),'false');

  // A long title wraps beside its control and is never cut off (#570).
  const title=await page.evaluate(()=>{
   const host=document.getElementById('host');host.replaceChildren();
   const {row}=(window.rowsModule.createToggleRow)(window.rowsModule.createConfigList(host),{title:'Also review staff (owner and members added by hand)',hint:'Hint'});
   const name=row.querySelector('.list-title'),box=name.getBoundingClientRect(),control=row.querySelector('.conn-toggle-wrap').getBoundingClientRect();
   return {cut:name.scrollWidth>name.clientWidth,dots:getComputedStyle(name).whiteSpace,right:box.right,control:control.left,controlRight:control.right,top:control.top,bottom:box.bottom};
  });
  assert.equal(title.cut,false,'the title is not cut');assert.equal(title.dots,'normal');
  assert.ok(title.right<=title.control+1&&title.controlRight<=(touch?390:1200)&&title.top<title.bottom,'the control stays on the title line: '+JSON.stringify(title));

  // A control too wide to stand beside the title drops below it; the title is never squeezed to a few letters.
  // An optional yes/no setting with no value yet shows "Not set", not "off", and saves a real boolean.
  const unset=await page.evaluate(async()=>{
   const sp=await import('/web/components/config-rows/settings-page.js');
   const list=window.rowsModule.createConfigList(document.getElementById('host'),{label:'Optional'});
   window.optSaves=[];
   sp.createSettingRow(list,{id:'access.tier.owner_limits.catalog_models',type:'boolean',value:null,description:'Absent means allowed.'},
    {title:'Catalog models',onSave:async v=>{window.optSaves.push(v);}});
   const sel=document.querySelector('select[aria-label="Catalog models"]');
   return {shown:sel&&sel.options[sel.selectedIndex].text,toggles:list.querySelectorAll('.conn-toggle-wrap').length};
  });
  assert.deepEqual(unset,{shown:'Not set (app default)',toggles:0});
  await page.selectOption('select[aria-label="Catalog models"]','false');await wait(300);
  assert.deepEqual(await page.evaluate(()=>window.optSaves),[false]);
  await page.selectOption('select[aria-label="Catalog models"]','');await wait(400);
  assert.deepEqual(await page.evaluate(()=>window.optSaves),[false],'choosing Not set again saves nothing');
  assert.equal(await page.inputValue('select[aria-label="Catalog models"]'),'false','the row returns to the last saved choice');
  await page.setViewportSize({width:touch?440:460,height:844});
  const beside=await page.evaluate(()=>{
   const host=document.getElementById('host');host.replaceChildren();
   const {row}=rowsModule.createSelectRow(rowsModule.createConfigList(host),{title:'Chat style template',options:[['a','A long option name that makes the dropdown very wide here'],['b','B']],value:'a'});
   const name=row.querySelector('.list-title');return {width:name.getBoundingClientRect().width,height:name.getBoundingClientRect().height};
  });
  assert.ok(beside.width>=100&&beside.height<=40,'the title keeps its room: '+JSON.stringify(beside));
  await page.setViewportSize(touch?{width:390,height:844}:{width:1200,height:900});

  // Dropdown type-ahead: one letter pressed quickly steps through its matches; different letters form a prefix.
  await page.evaluate(async()=>{
   const {createSelect}=await import('/web/components/config-controls/config-controls.js');
   const host=document.getElementById('host');host.replaceChildren();
   window.ta=createSelect({label:'Provider',options:[['a','Anthropic'],['c1','Cerebras'],['c2','Claude'],['c3','Cohere'],['o','OpenAI']],value:'a'});
   host.append(ta.input);ta.input.focus();
  });
  const stepped=[];
  for(let i=0;i<3;i+=1){await page.keyboard.press('c');stepped.push(await page.evaluate(()=>ta.getValue()));}
  assert.deepEqual(stepped,['c1','c2','c3'],'quick repeated presses move to each match');
  await wait(800);
  await page.keyboard.press('c');await page.keyboard.press('l');await page.keyboard.press('a');
  assert.equal(await page.evaluate(()=>ta.getValue()),'c2','quickly typed letters find Claude');

  // A form saves its rows together.
  const form=await page.evaluate(async()=>{
   const rows=await import('/web/components/config-rows/config-rows.js');
   const host=document.getElementById('host');host.replaceChildren();const list=rows.createConfigList(host);
   window.formSaves=[];
   const form=rows.createConfigForm(host,{onSave:async values=>{formSaves.push(values);},onReset:async()=>{}, resetLabel:'Reset'});
   rows.createToggleRow(list,{title:'Flag',value:true,key:'flag',form});
   rows.createTextRow(list,{title:'Label',value:'x',key:'label',form});
   form.attach();
   return {disabled:host.querySelector('.cfr-form-bar .btn-primary').disabled};
  });
  assert.equal(form.disabled,true,'nothing to save yet');
  // Every shared form keeps its buttons together at the right by default.
  const bar=await page.evaluate(()=>{const el=document.querySelector('.cfr-form-bar');const [a,b]=[...el.querySelectorAll('button')].map(x=>x.getBoundingClientRect());
   return {end:el.getBoundingClientRect().right-parseFloat(getComputedStyle(el).paddingRight)-b.right,gap:b.left-a.right};});
  assert.ok(Math.abs(bar.end)<1&&bar.gap<=8.5,'the form buttons are right aligned');
  await page.fill('input[aria-label="Label"]','y');
  assert.equal(await page.locator('.cfr-form-state').textContent(),'Unsaved changes');
  await page.click('.cfr-form-bar .btn-primary');await wait(200);
  assert.deepEqual(await page.evaluate(()=>formSaves.at(-1)),{flag:true,label:'y'});
  assert.equal(await page.locator('.cfr-form-state').textContent(),'Saved');

  // showSaved:false: one press sends once and shows no Saving or Saved text; an error still shows.
  await page.evaluate(async()=>{
   const rows=await import('/web/components/config-rows/config-rows.js');
   const host=document.getElementById('host');host.replaceChildren();
   window.quietSaves=0;window.quietFail=false;window.quietStates=[];
   const list=rows.createConfigList(host,{label:'Quiet form'});
   const form=rows.createConfigForm(host,{showDirty:false,showSaved:false,onSave:async()=>{
     quietSaves++;await new Promise(r=>setTimeout(r,80));if(quietFail)throw Error('Refused');}});
   rows.createTextRow(list,{title:'Quiet field',value:'',key:'quiet',form});form.attach();
   const state=host.querySelector('.cfr-form-state');
   new MutationObserver(records=>{for(const record of records)for(const added of record.addedNodes)quietStates.push(added.textContent);}).observe(state,{childList:true});
  });
  await page.fill('input[aria-label="Quiet field"]','a');
  await page.evaluate(()=>{const save=document.querySelector('#host .cfr-form-bar .btn-primary');save.click();save.click();});
  await page.waitForTimeout(200);
  assert.deepEqual(await page.evaluate(()=>[quietSaves,quietStates.filter(Boolean)]),[1,[]],'one save, no saved text');
  await page.evaluate(()=>{quietFail=true;});
  await page.fill('input[aria-label="Quiet field"]','b');
  await page.click('#host .cfr-form-bar .btn-primary');
  await page.waitForFunction(()=>document.querySelector('#host .cfr-form-state').textContent==='Refused');
  // Form options: hide the dirty note while keeping Saving, Saved and errors; plain rows with no list frame; optional row hover.
  await page.evaluate(async()=>{
   const rows=await import('/web/components/config-rows/config-rows.js');
   const host=document.getElementById('host');host.replaceChildren();
   window.optionSaves=[];window.optionFail=false;
   const stage=rows.createConfigList(host,{label:'Plain form',plain:true});
   const form=rows.createConfigForm(host,{showDirty:false,onSave:async values=>{
     await new Promise(r=>setTimeout(r,80));
     if(window.optionFail)throw Error('Server refused');
     optionSaves.push(values);
   }});
   rows.createTextRow(stage,{title:'Plain field',value:'first',key:'plain',form,stacked:true,hover:false});
   rows.createTextRow(stage,{title:'Hover field',value:'second',key:'hover',form,stacked:true});
   form.attach();
  });
  const plainStyle=await page.evaluate(()=>{
   const stage=document.querySelector('.cfr-stage');
   if(!stage)return null;
   const rows=[...stage.querySelectorAll('.cfr-row')];
   const s=getComputedStyle(stage), r=getComputedStyle(rows[1]);
   return {list:document.querySelectorAll('#host .list').length, border:s.borderTopWidth,
     background:s.backgroundColor, divider:r.borderTopWidth, noHover:stage.querySelectorAll('.cfr-row.cfr-no-hover').length,
     rows:rows.length, aria:stage.getAttribute('aria-label')};
  });
  assert.ok(plainStyle,'createConfigList(plain:true) creates a .cfr-stage');
  assert.deepEqual(plainStyle,{list:0,border:'0px',background:'rgba(0, 0, 0, 0)',divider:'0px',noHover:1,rows:2,aria:'Plain form'},'plain rows sit directly on the stage');
  await page.fill('input[aria-label="Plain field"]','changed');
  assert.equal(await page.locator('#host .cfr-form-state').textContent(),'','the dirty note is hidden');
  assert.equal(await page.locator('#host .cfr-form-bar .btn-primary').isDisabled(),false,'Save is ready while the dirty note is hidden');
  // Every text the state line shows, in order: a quick save can pass "Saving…" between two polls,
  // so the test records the changes instead of trying to catch it live.
  await page.evaluate(()=>{const state=document.querySelector('#host .cfr-form-state');window.formStates=[];
   // Each record's own added text (paint sets textContent), so two quick changes are both kept.
   new MutationObserver(records=>{for(const record of records)for(const added of record.addedNodes){
    const text=added.textContent;if(window.formStates.at(-1)!==text)window.formStates.push(text);}})
    .observe(state,{childList:true,characterData:true,subtree:true});});
  await page.click('#host .cfr-form-bar .btn-primary');
  await page.waitForFunction(()=>document.querySelector('#host .cfr-form-state')?.textContent==='Saved');
  const shown=await page.evaluate(()=>window.formStates);
  assert.ok(shown.indexOf('Saving…')>=0&&shown.indexOf('Saving…')<shown.lastIndexOf('Saved'),'Saving… shows before Saved: '+JSON.stringify(shown));
  assert.deepEqual(await page.evaluate(()=>optionSaves.at(-1)),{plain:'changed',hover:'second'});
  await page.fill('input[aria-label="Plain field"]','again');
  await page.evaluate(()=>{window.optionFail=true;});
  assert.equal(await page.locator('#host .cfr-form-state').textContent(),'','no dirty note before the failing save');
  await page.click('#host .cfr-form-bar .btn-primary');
  await page.waitForFunction(()=>document.querySelector('#host .cfr-form-state')?.textContent==='Server refused');
  assert.equal(await page.locator('#host .cfr-form-state').getAttribute('data-state'),'error','errors still show with the dirty note hidden');
  assert.equal(await page.locator('#host .cfr-form-bar .btn-primary').isDisabled(),false,'a failed save keeps Save available');
  for(const light of [false,true]){
   await page.evaluate(on=>document.body.classList.toggle('light-mode',on),light);
   const rows=page.locator('.cfr-stage .cfr-row');
   await page.mouse.move(0,0);await wait(180);
   await rows.nth(1).hover();await wait(220);
   assert.notEqual(await rows.nth(1).evaluate(n=>getComputedStyle(n).backgroundColor),'rgba(0, 0, 0, 0)',`a default row highlights on hover (${light?'light':'dark'})`);
   await page.mouse.move(0,0);await wait(180);
   await rows.nth(0).hover();await wait(220);
   assert.equal(await rows.nth(0).evaluate(n=>getComputedStyle(n).backgroundColor),'rgba(0, 0, 0, 0)',`a row with hover off stays plain (${light?'light':'dark'})`);
  }
  await page.evaluate(()=>document.body.classList.remove('light-mode'));

  // A page pushed inside a category page: back and Escape leave one level at a time.
  await page.evaluate(async()=>{
   const {createSubpageList,createSubpage}=await import('/web/components/subpage-list/subpage-list.js');
   const {consumeBack}=await import('/web/shell/history-back.js');
   window.addEventListener('popstate',()=>consumeBack());
   const host=document.getElementById('host');host.replaceChildren();
   window.register=createSubpageList(host,{label:'Groups',categories:[{id:'group',title:'Group'}]});
   const section=createSubpage(register.stage,{id:'group',title:'Group'});
   section.body.textContent='Group page';
   register.present();
   window.popped=0;
  });
  await page.click('.spl-row[data-register-for="group"]');await wait(350);
  const pushed=await page.evaluate(()=>{const body=document.createElement('div');body.textContent='Ability page';return register.push({title:'Ability',body,onPop:()=>{popped+=1;}});});
  assert.equal(pushed,true);await wait(300);
  assert.equal(await page.locator('.spl-back-title').textContent(),'Ability');
  assert.equal(await page.evaluate(()=>register.depth()),2);
  await page.click('.spl-back');await wait(300);
  assert.equal(await page.locator('.spl-back-title').textContent(),'Group','back leaves the pushed page only');
  assert.equal(await page.evaluate(()=>popped),1);
  await page.evaluate(()=>{const body=document.createElement('div');body.textContent='Again';register.push({title:'Ability',body});});await wait(300);
  await page.keyboard.press('Escape');await wait(300);
  assert.equal(await page.evaluate(()=>register.depth()),1,'Escape leaves one level');
  if(touch){
   await page.evaluate(()=>{const body=document.createElement('div');register.push({title:'Ability',body});});await wait(300);
   await page.goBack();await wait(400);
   assert.equal(await page.evaluate(()=>register.depth()),1,'a phone back press leaves one level');
   await page.goBack();await wait(400);
   assert.equal(await page.locator('.spl-detail').isHidden(),true,'the next back press returns to the list');
  }
  assert.deepEqual(errors,[]);
  await context.close();
 }
}finally{await browser?.close();server.close();}
