import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// The settings look shared by the agent Models and Abilities pages: the title, then the page's parts
// in shared cards, each the one box, spaced by the shared grid, and the model pickers laid out as job
// tiles. Checked at desktop and phone width, in the dark default and the light theme, with no sideways scroll.
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);
const types={'.css':'text/css','.js':'text/javascript','.mjs':'text/javascript','.woff2':'font/woff2'};
const sheet=file=>'<link rel="stylesheet" href="/web/'+file+'">';
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +['shell/tokens.css','shared-assets/shared/css/design-system.css','components/card/card.css','components/grid/grid.css','components/list/list.css',
    'components/config-rows/config-rows.css','pages/agent/agents.css','pages/agent/model/model.css','pages/agent/settings-look/settings-look.css'].map(sheet).join('')
   +'<main id="host" style="padding:12px"></main>');return;}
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
    const {lookHero}=await import('/web/pages/agent/settings-look/settings-look.js');
    const {cardSection,renderPickers,SYSTEM_SLOTS}=await import('/web/pages/agent/model/pickers.js');
    const shell=document.createElement('div');document.getElementById('host').append(shell);
    shell.append(lookHero(shell,'Models'));
    const parts=document.createElement('div');parts.className='grid grid-one';shell.append(parts);
    const roster={entry_ids:['a','b'],mode_models:{},roles:{session_naming:{entry_id:'b'}}};
    const draft={roster:()=>roster,capabilities:()=>['text'],modelName:id=>id==='a'?'Fixture one':'Fixture two',view:()=>({draft:{roster}}),save:async()=>({})};
    // The models table: rows that run to the card's edges.
    const table=cardSection(parts,{label:'Your models',flush:true});
    table.insertAdjacentHTML('beforeend','<div class="list"><div class="list-row ac-saved-head">Model</div><div class="list-row">Fixture one</div></div>');
    // Compaction: the picker and the agent-wide settings in one card.
    const comp=cardSection(parts,{label:'Compaction',flush:true}),compPicker=document.createElement('div');comp.append(compPicker);
    renderPickers(compPicker,draft,[['role','compaction','Compaction model','Writes the summary of older messages when a chat gets long.','text']],{canEdit:true,beside:true});
    comp.insertAdjacentHTML('beforeend','<section class="mcs"><div class="list"><div class="list-row">Fold boundary</div></div></section>');
    const jobs=cardSection(parts,{title:'App jobs',className:'look-jobs'}),host=document.createElement('div');jobs.append(host);
    renderPickers(host,draft,SYSTEM_SLOTS.map(slot=>['role',...slot]),{canEdit:true});
    await document.fonts.ready;
    const style=(el,...keys)=>(c=>keys.map(key=>c[key]))(getComputedStyle(el)),bare=el=>style(el,'backgroundColor','boxShadow');
    const norm=c=>{const d=document.createElement('canvas').getContext('2d');d.fillStyle='#000';d.fillStyle=c;d.fillRect(0,0,1,1);return [...d.getImageData(0,0,1,1).data].slice(0,3).join(',')};
    const rows=[...jobs.querySelectorAll('.look-job-list > .list-row')],cards=[table,comp,jobs];
    const probe=document.createElement('div');probe.style.background='var(--bg-elev)';shell.append(probe);
    const tokenBg=norm(getComputedStyle(probe).backgroundColor);probe.remove();
    // A job with two models keeps both pickers inside its own tile, under each other.
    const pair=(tile=>{const box=tile.getBoundingClientRect(),picks=[...tile.querySelectorAll('select')].map(s=>s.getBoundingClientRect());
     return {count:picks.length,inside:picks.every(r=>r.left>=box.left&&r.right<=box.right+1),stacked:picks[1].top>=picks[0].bottom};})(jobs.querySelector('.model-job-pair'));
    return {pair,tokenBg,isLook:shell.classList.contains('agent-look'),
     title:document.querySelector('.look-title').textContent,titleFont:style(document.querySelector('.look-title'),'fontFamily')[0],
     cards:cards.map(card=>[0,1].map(i=>i?style(card,'backgroundColor','paddingLeft')[1]:norm(style(card,'backgroundColor','paddingLeft')[0]))),lifted:cards.every(card=>style(card,'boxShadow')[0]!=='none'),
     gaps:cards.slice(1).map((card,i)=>Math.round(card.getBoundingClientRect().top-cards[i].getBoundingClientRect().bottom)),
     lists:[...parts.querySelectorAll('.list')].map(bare),tile:bare(rows[0]),
     compPickerHeight:comp.querySelector('.mode-list > .list-row').getBoundingClientRect().height,
     headLine:parseFloat(style(table.querySelector('.ac-saved-head'),'borderTopWidth')[0]),
     gridColumns:style(jobs.querySelector('.look-job-list'),'gridTemplateColumns')[0].split(' ').length,
     borders:rows.map(r=>style(r.querySelector('select'),'borderTopWidth','borderTopColor','boxShadow').join(' ')),
     selects:rows.slice(0,3).map(r=>r.querySelector('select').value),
     overflow:document.documentElement.scrollWidth>innerWidth};
   });
   const where=label+(light?' light':' dark');
   assert.deepEqual(facts.pair,{count:2,inside:true,stacked:true},label);
   assert.ok(facts.isLook,where+': host marked as a look page');
   assert.equal(facts.title,'Models');
   assert.match(facts.titleFont,/Instrument Serif/,where+': title in the display serif');
   assert.deepEqual(facts.cards,[[facts.tokenBg,'0px'],[facts.tokenBg,'0px'],[facts.tokenBg,'16px']],where+': shared cards from the theme token; rows run to the edges, a titled card keeps its inset');
   assert.ok(facts.lifted,where+': the cards lift off the page');
   assert.deepEqual(facts.gaps,[24,24],where+': the cards are evenly spaced');
   for(const list of [...facts.lists,facts.tile])assert.deepEqual(list,['rgba(0, 0, 0, 0)','none'],where+': the card is the one box');
   assert.ok(facts.compPickerHeight<130,where+': the compaction picker is not stretched ('+facts.compPickerHeight+'px)');
   assert.equal(facts.headLine,0,where+': no line across the top of the table header');
   assert.equal(new Set(facts.borders).size,1,where+': a job with its own model has the same thin border as the others');
   assert.deepEqual(facts.selects,['b','','']);
   if(label==='desktop')assert.ok(facts.gridColumns>=2,where+': job tiles side by side');
   else assert.equal(facts.gridColumns,1,where+': one tile per line');
   assert.equal(facts.overflow,false,where+': no sideways scroll');
   assert.deepEqual(errors,[]);
   await context.close();
  }
 }
}finally{await browser?.close();server.close();}
