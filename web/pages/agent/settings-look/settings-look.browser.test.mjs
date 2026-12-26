import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// The settings look shared by the agent Models and Abilities pages: the hero, open sections
// whose items are the only boxes, summary chips and the model pickers laid out as job tiles. Checked at desktop and phone
// width, in the dark default and the light theme, with no sideways scroll.
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const types={'.css':'text/css','.js':'text/javascript','.mjs':'text/javascript','.woff2':'font/woff2'};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +'<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
   +'<link rel="stylesheet" href="/web/components/option-list/option-list.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/pages/agent/agents.css"><link rel="stylesheet" href="/web/pages/agent/model/model.css">'
   +'<link rel="stylesheet" href="/web/pages/agent/settings-look/settings-look.css"><main id="host" style="padding:12px"></main>');return;}
  const file=path.resolve(root,'.'+u);
  if(!file.startsWith(path.join(root,'web')+'/'))throw Error('outside');
  res.setHeader('content-type',types[path.extname(file)]||'application/octet-stream');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const [label,viewport,touch] of [['desktop',{width:1280,height:900},false],['phone',{width:390,height:844},true]]){
  for(const light of [false,true]){
   const context=await browser.newContext({viewport,hasTouch:touch,isMobile:touch});
   const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
   await page.goto('http://127.0.0.1:'+server.address().port+'/');
   if(light)await page.evaluate(()=>document.body.classList.add('light-mode'));
   const facts=await page.evaluate(async()=>{
    const look=await import('/web/pages/agent/settings-look/settings-look.js');
    const {modelSection,renderPickers}=await import('/web/pages/agent/model/pickers.js');
    const host=document.getElementById('host');
    const shell=document.createElement('div');host.append(shell);
    const hero=look.lookHero(shell,{title:'Models',lead:'Pick the models this agent runs on.'});
    shell.append(hero.element);
    const emptyHidden=hero.stats.hidden;
    hero.setStats([look.count(2,'model'),{text:'Default: Fixture one',tone:'accent'},null,{text:'Read only',title:'Owner only'}]);
    const cols=look.lookColumns({sideLabel:'Side'});shell.append(cols.element);
    const roster={entry_ids:['a','b'],mode_models:{ask:'b'},roles:{}};
    const draft={roster:()=>roster,capabilities:()=>['text'],modelName:id=>id==='a'?'Fixture one':'Fixture two',view:()=>({draft:{roster}}),save:async()=>({})};
    const body=modelSection(cols.main,'Chat modes','Each chat mode uses the Modes default unless you pick another.','look-jobs');
    renderPickers(body,draft,[['mode','ask','Ask','Investigate and answer.','text'],['mode','plan','Plan','Plan first.','text'],['mode','auto','Auto','Work on its own.','text']],{canEdit:true});
    const side=look.lookCard({title:'Usage',hint:'Recent use.'});cols.side.append(side.element);
    side.body.textContent='No recorded model usage.';
    // A table inside a wrapper card, as the models table sits: the list is the one box.
    const table=look.lookCard({title:'Your models'});cols.main.prepend(table.element);
    table.body.innerHTML='<section class="card mt-card"><div class="ac-list"><div hidden></div>'
     +'<div class="ac-ability-row ac-saved-head">Model</div><div class="ac-ability-row">Fixture one</div></div></section>';
    // The abilities context readout and level picker, which sit in the side column there.
    const ctx=look.lookCard({title:'Context'});cols.side.append(ctx.element);
    ctx.body.innerHTML='<section class="agent-context-composition"><aside class="agent-context-composition-details">Legend</aside>'
     +'<div class="agent-context-composition-primary"><div style="width:188px;height:188px"></div></div></section>'
     +'<div class="member-policy-selector"><label>Level</label><select class="member-policy-select"><option>Operator</option></select></div>';
    // Compaction: the picker and the agent-wide settings in one card.
    const comp=modelSection(cols.side,'Compaction','Who writes summaries, and how history folds.','look-jobs model-compaction-one');
    const compPicker=document.createElement('div');comp.append(compPicker);
    renderPickers(compPicker,draft,[['role','compaction','Compaction model','Starts on the System default.','text']],{canEdit:true});
    // A job with two models keeps both pickers inside its own tile, under each other.
    const {SYSTEM_SLOTS}=await import('/web/pages/agent/model/pickers.js');
    const jobs=modelSection(cols.main,'App jobs','','look-jobs');
    renderPickers(jobs,draft,SYSTEM_SLOTS.map(slot=>['role',...slot]),{canEdit:true});
    const pair=(tile=>{const box=tile.getBoundingClientRect(),picks=[...tile.querySelectorAll('select')].map(s=>s.getBoundingClientRect());
     return {count:picks.length,inside:picks.every(r=>r.left>=box.left&&r.right<=box.right+1),stacked:picks[1].top>=picks[0].bottom};})(jobs.querySelector('.model-job-pair'));
    const compHost=document.createElement('div');compHost.className='model-compaction-host';comp.append(compHost);
    compHost.innerHTML='<section class="card mt-card model-compaction-card"><div class="card-head"><h3 class="card-title">Context compaction</h3></div>'
     +'<div class="ac-list"><div class="ac-ability-row">Fold boundary</div></div></section>';
    await document.fonts.ready;
    const card=body.closest('.look-card');const cs=getComputedStyle(card);
    const rows=[...body.querySelectorAll('.look-job-list > .ac-ability-row')];
    const probe=document.createElement('div');probe.style.background='var(--bg-elev)';shell.append(probe);
    const tokenBg=getComputedStyle(probe).backgroundColor;probe.remove();
    return {pair,emptyHidden,isLook:shell.classList.contains('agent-look'),
     title:document.querySelector('.look-title').textContent,
     titleFont:getComputedStyle(document.querySelector('.look-title')).fontFamily,
     stats:[...hero.stats.children].map(li=>[li.textContent,li.className]),statsHidden:hero.stats.hidden,
     cardTitle:card.querySelector('h2.look-card-title')?.textContent,
     cardBg:cs.backgroundColor,cardShadow:cs.boxShadow,tokenBg,cardPad:parseFloat(cs.paddingLeft),
     tile:(c=>[c.backgroundColor,c.boxShadow])(getComputedStyle(rows[0])),
     jobList:(c=>[c.backgroundColor,c.boxShadow!=='none',parseFloat(c.borderTopLeftRadius)])(getComputedStyle(body.querySelector('.look-job-list'))),
     compBox:(c=>[c.backgroundColor,c.boxShadow!=='none'])(getComputedStyle(comp)),
     compInner:[comp.querySelector('.look-job-list'),comp.querySelector('.model-compaction-card .ac-list')]
      .map(el=>(c=>[c.backgroundColor,c.boxShadow])(getComputedStyle(el))),
     compPickerHeight:comp.querySelector('.look-job-list > .ac-ability-row').getBoundingClientRect().height,
     wrapper:(c=>[c.backgroundColor,c.boxShadow,parseFloat(c.paddingLeft)])(getComputedStyle(table.body.querySelector('.mt-card'))),
     list:(c=>[c.backgroundColor,parseFloat(c.borderTopWidth),c.boxShadow!=='none',parseFloat(c.borderTopLeftRadius)])(getComputedStyle(table.body.querySelector('.ac-list'))),
     headLine:parseFloat(getComputedStyle(table.body.querySelector('.ac-saved-head')).borderTopWidth),
     gridColumns:getComputedStyle(body.querySelector('.look-job-list')).gridTemplateColumns.split(' ').length,
     picked:rows.map(r=>r.hasAttribute('data-picked')),
     ringDiffers:getComputedStyle(rows[0].querySelector('select')).boxShadow!==getComputedStyle(rows[1].querySelector('select')).boxShadow,
     selects:rows.map(r=>r.querySelector('select')?.value),
     sideBelow:cols.side.getBoundingClientRect().top>=cols.main.getBoundingClientRect().bottom-1,
     sideStacks:[ctx.body.querySelector('.agent-context-composition'),ctx.body.querySelector('.member-policy-selector')]
      .map(el=>getComputedStyle(el).gridTemplateColumns.split(' ').length),
     chartFirst:ctx.body.querySelector('.agent-context-composition-primary').getBoundingClientRect().top
      <ctx.body.querySelector('.agent-context-composition-details').getBoundingClientRect().top,
     sideFits:ctx.element.scrollWidth<=ctx.element.clientWidth+1,
     overflow:document.documentElement.scrollWidth>innerWidth};
   });
   const where=label+(light?' light':' dark');
   assert.deepEqual(facts.pair,{count:2,inside:true,stacked:true},label);
   assert.equal(facts.emptyHidden,true,where+': no chips, no chip row');
   assert.ok(facts.isLook,where+': host marked as a look page');
   assert.equal(facts.title,'Models');
   assert.match(facts.titleFont,/Instrument Serif/,where+': title in the display serif');
   assert.deepEqual(facts.stats,[['2 models','look-stat'],['Default: Fixture one','look-stat is-accent'],['Read only','look-stat']],where+': chips');
   assert.equal(facts.statsHidden,false);
   assert.equal(facts.cardTitle,'Chat modes');
   assert.equal(facts.cardBg,'rgba(0, 0, 0, 0)',where+': a section sits open on the page');
   assert.equal(facts.cardShadow,'none',where+': a section draws no box');
   assert.equal(facts.cardPad,0,where+': a section adds no inset');
   assert.deepEqual(facts.tile,['rgba(0, 0, 0, 0)','none'],where+': a job sits on its list with no box of its own');
   assert.deepEqual(facts.jobList.slice(0,2),[facts.tokenBg,true],where+': the job list is the one box, coloured from the theme token');
   assert.ok(facts.jobList[2]>=16,where+': rounded job list');
   assert.deepEqual(facts.compBox,[facts.tokenBg,true],where+': compaction is one card');
   assert.deepEqual(facts.compInner,[['rgba(0, 0, 0, 0)','none'],['rgba(0, 0, 0, 0)','none']],where+': nothing is boxed inside the compaction card');
   assert.ok(facts.compPickerHeight<130,where+': the compaction picker is not stretched ('+facts.compPickerHeight+'px)');
   assert.deepEqual(facts.wrapper,['rgba(0, 0, 0, 0)','none',0],where+': the card around the table only holds it');
   assert.deepEqual(facts.list.slice(0,3),[facts.tokenBg,0,true],where+': the table is one box with no border inside it');
   assert.ok(facts.list[3]>=16,where+': rounded table');
   assert.equal(facts.headLine,0,where+': no line across the top of the table header');
   assert.deepEqual(facts.picked,[true,false,false],where+': a job with its own model is marked');
   assert.ok(facts.ringDiffers,where+': the marked job\'s picker is ringed');
   assert.deepEqual(facts.selects,['b','','']);
   assert.deepEqual(facts.sideStacks,[1,1],where+': context readout and level picker stack in the side column');
   assert.ok(facts.chartFirst,where+': the context chart leads its legend');
   assert.ok(facts.sideFits,where+': the context card fits its column');
   if(label==='desktop'){
    assert.ok(facts.gridColumns>=2,where+': job tiles side by side');
   }else{
    assert.equal(facts.gridColumns,1,where+': one tile per line');
    assert.ok(facts.sideBelow,where+': side column under the main one');
   }
   assert.equal(facts.overflow,false,where+': no sideways scroll');
   assert.deepEqual(errors,[]);
   await context.close();
  }
 }
}finally{await browser?.close();server.close();}
