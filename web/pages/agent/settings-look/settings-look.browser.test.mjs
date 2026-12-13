import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// The settings look shared by the agent Models and Abilities pages: the hero, titled cards,
// summary chips and the model pickers laid out as job tiles. Checked at desktop and phone
// width, in the dark default and the light theme, with no sideways scroll.
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const types={'.css':'text/css','.js':'text/javascript','.mjs':'text/javascript','.woff2':'font/woff2'};
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +'<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
   +'<link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/pages/agent/agents.css"><link rel="stylesheet" href="/web/pages/agent/model/model.css">'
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
    const body=modelSection(cols.main,'Chat modes','Each chat mode uses the Default model unless you pick another.','look-jobs');
    renderPickers(body,draft,[['mode','ask','Ask','Investigate and answer.','text'],['mode','plan','Plan','Plan first.','text'],['mode','auto','Auto','Work on its own.','text']],{canEdit:true});
    const side=look.lookCard({title:'Usage',hint:'Recent use.'});cols.side.append(side.element);
    side.body.textContent='No recorded model usage.';
    // The abilities context readout and level picker, which sit in the side column there.
    const ctx=look.lookCard({title:'Context'});cols.side.append(ctx.element);
    ctx.body.innerHTML='<section class="agent-context-composition"><aside class="agent-context-composition-details">Legend</aside>'
     +'<div class="agent-context-composition-primary"><div style="width:188px;height:188px"></div></div></section>'
     +'<div class="member-policy-selector"><label>Level</label><select class="member-policy-select"><option>Operator</option></select></div>';
    await document.fonts.ready;
    const card=body.closest('.look-card');const cs=getComputedStyle(card);
    const rows=[...body.querySelectorAll('.look-job-list > .ac-ability-row')];
    const probe=document.createElement('div');probe.style.background='var(--bg-elev)';shell.append(probe);
    const tokenBg=getComputedStyle(probe).backgroundColor;probe.remove();
    return {emptyHidden,isLook:shell.classList.contains('agent-look'),
     title:document.querySelector('.look-title').textContent,
     titleFont:getComputedStyle(document.querySelector('.look-title')).fontFamily,
     stats:[...hero.stats.children].map(li=>[li.textContent,li.className]),statsHidden:hero.stats.hidden,
     cardTitle:card.querySelector('h2.look-card-title')?.textContent,
     cardBg:cs.backgroundColor,tokenBg,cardRadius:parseFloat(cs.borderTopLeftRadius),cardPad:parseFloat(cs.paddingLeft),
     gridColumns:getComputedStyle(body.querySelector('.look-job-list')).gridTemplateColumns.split(' ').length,
     picked:rows.map(r=>r.hasAttribute('data-picked')),
     ringDiffers:getComputedStyle(rows[0]).boxShadow!==getComputedStyle(rows[1]).boxShadow,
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
   assert.equal(facts.emptyHidden,true,where+': no chips, no chip row');
   assert.ok(facts.isLook,where+': host marked as a look page');
   assert.equal(facts.title,'Models');
   assert.match(facts.titleFont,/Instrument Serif/,where+': title in the display serif');
   assert.deepEqual(facts.stats,[['2 models','look-stat'],['Default: Fixture one','look-stat is-accent'],['Read only','look-stat']],where+': chips');
   assert.equal(facts.statsHidden,false);
   assert.equal(facts.cardTitle,'Chat modes');
   assert.equal(facts.cardBg,facts.tokenBg,where+': card coloured from the theme token');
   assert.ok(facts.cardRadius>=16,where+': rounded card');
   assert.deepEqual(facts.picked,[true,false,false],where+': a job with its own model is marked');
   assert.ok(facts.ringDiffers,where+': the marked job is ringed');
   assert.deepEqual(facts.selects,['b','','']);
   assert.deepEqual(facts.sideStacks,[1,1],where+': context readout and level picker stack in the side column');
   assert.ok(facts.chartFirst,where+': the context chart leads its legend');
   assert.ok(facts.sideFits,where+': the context card fits its column');
   if(label==='desktop'){
    assert.ok(facts.gridColumns>=2,where+': job tiles side by side');
    assert.equal(facts.cardPad,22,where+': roomy card');
   }else{
    assert.equal(facts.gridColumns,1,where+': one tile per line');
    assert.equal(facts.cardPad,14,where+': tighter card on a phone');
    assert.ok(facts.sideBelow,where+': side column under the main one');
   }
   assert.equal(facts.overflow,false,where+': no sideways scroll');
   assert.deepEqual(errors,[]);
   await context.close();
  }
 }
}finally{await browser?.close();server.close();}
