import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
// USAGE-CHART-RANGE, -TOP, -COLOURS, -LAYOUT and -SIZE (model-analytics.js): the per-day chart
// opens on a padded week even for an agent with two days of use, switches to 4 weeks or a custom
// range, shows the six busiest series plus a grey Other, keeps a series' colour across views,
// carries the figures in one list under the plot (no floating panel), and is drawn at real
// pixel size on a phone with a list that opens for the rest.
const root=path.resolve(new URL('../../..',import.meta.url).pathname);
const server=http.createServer(async(req,res)=>{
 try{
  const u=new URL(req.url,'http://localhost').pathname;
  if(u==='/'){res.setHeader('content-type','text/html');res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
   +'<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css">'
   +'<link rel="stylesheet" href="/web/components/models/model-analytics.css">'
   +'<main id="host" style="padding:12px;max-width:1100px"></main>');return;}
  const file=path.resolve(root,'.'+u);
  if(!['web'].some(top=>file.startsWith(path.join(root,top)+'/')))throw Error('outside');
  res.setHeader('content-type',file.endsWith('.css')?'text/css':'text/javascript');res.end(await fs.readFile(file));
 }catch{res.statusCode=404;res.end('missing');}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));let browser;
try{
 browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH,args:['--no-sandbox']});
 for(const [label,viewport,touch] of [['desktop',{width:1200,height:900},false],['phone',{width:390,height:844},true]]){
  const context=await browser.newContext({viewport,hasTouch:touch,isMobile:touch});
  const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  // fixture: 'new' is one model used on the last two days; 'busy' is 24 models over 30 days,
  // whose hourly view puts models 4 to 9 first.
  const mount=fixture=>page.evaluate(async fixture=>{
   const {initModelAnalytics}=await import('/web/components/models/model-analytics.js');
   const host=document.getElementById('host');window.chart?.destroy?.();host.replaceChildren();
   const day=ms=>new Date(ms).toISOString().slice(0,10);const now=Date.now();
   const models=fixture==='new'?['m1']:Array.from({length:24},(_,i)=>'m'+(i+1));
   const payload=interval=>{
    if(fixture==='new')return {models,days:[1,0].map(back=>({date:day(now-back*864e5),models:{m1:{usage_tokens:1200,cost_usd:.01}}}))};
    if(interval==='hour')return {models:[...models].reverse(),days:Array.from({length:48},(_,h)=>({date:new Date(now-(47-h)*36e5).toISOString().slice(0,13)+':00:00Z',
     models:Object.fromEntries(models.map((m,i)=>[m,{usage_tokens:i>=3&&i<=8?10000-i:i+1,cost_usd:0}]))}))};
    return {models,days:Array.from({length:30},(_,d)=>({date:day(now-(29-d)*864e5),models:Object.fromEntries(models.map((m,i)=>[m,{usage_tokens:(24-i)*1000+d,cost_usd:(24-i)/100}]))}))};
   };
   window.requests=[];
   const fetchFn=async url=>{window.requests.push(url);const q=new URL(url,location.href).searchParams;
    return new Response(JSON.stringify(payload(q.get('interval'))),{status:200,headers:{'content-type':'application/json'}});};
   window.chart=initModelAnalytics(host,{fetchFn,apiPath:p=>p,scope:'user',agentId:'a1'});
   window.chart.setModelLabels(models.map(m=>({model:m,display_name:'Model '+m.slice(1)})));
   await new Promise(r=>setTimeout(r,150));
  },fixture);
  const state=()=>page.evaluate(()=>{
   const svg=document.querySelector('.ac-model-analytics-svg');const chart=document.querySelector('.ac-model-analytics-chart');
   const bars=[...document.querySelectorAll('.ac-model-analytics-bar')].map(b=>{const r=b.getBBox();return {x:r.x,width:r.width};});
   return {
    checked:document.querySelector('[data-model-analytics-range][aria-checked="true"]')?.dataset.modelAnalyticsRange,
    labels:[...document.querySelectorAll('.ac-model-analytics-axis')].map(t=>t.textContent),
    hover:Math.round(document.querySelector('.ac-model-analytics-hover-layer')?.getBoundingClientRect().width||0),
    bars,svgW:Number(svg?.getAttribute('width')),chartW:Math.round(chart.getBoundingClientRect().width),
    renderedW:Math.round(svg?.getBoundingClientRect().width||0),
    sum:document.querySelector('[data-model-analytics-sum]').textContent,
    rows:[...document.querySelectorAll('.ac-model-analytics-row')].map(r=>({text:r.textContent,series:r.dataset.modelSeries,color:r.querySelector('i').style.background,shown:r.getBoundingClientRect().height>0})),
    more:document.querySelector('[data-model-analytics-list-more]'),
    moreShown:(document.querySelector('[data-model-analytics-list-more]')?.getBoundingClientRect().height||0)>0,
    tips:document.querySelectorAll('.ac-model-analytics-chart .ac-model-analytics-tip').length,
    legends:document.querySelectorAll('.ac-model-analytics-legend, .ac-model-analytics-legend-item').length,
    lines:document.querySelectorAll('.ac-model-analytics-line').length,
    grid:document.querySelectorAll('.ac-model-analytics-grid').length,
    overflow:document.documentElement.scrollWidth>innerWidth,
   };
  });

  // What the cost figures are: silent, or that the server left catalog models out, or the page's own words.
  const noted=(more,extra)=>page.evaluate(async([more,extra])=>{
   const {initModelAnalytics}=await import('/web/components/models/model-analytics.js');
   const host=document.getElementById('host');host.replaceChildren();
   const data={models:['m1'],days:[{date:new Date().toISOString().slice(0,10),models:{m1:{usage_tokens:1200,cost_usd:0}}}],...more};
   const chart=initModelAnalytics(host,{fetchFn:async()=>new Response(JSON.stringify(data),{status:200}),apiPath:p=>p,...extra});
   await new Promise(r=>setTimeout(r,150));const line=host.querySelector('[data-model-analytics-note]');const text=line.hidden?'':line.textContent;chart?.destroy?.();host.replaceChildren();return text;
  },[more,extra]);
  assert.equal(await noted({},{}),'');
  assert.match(await noted({own_costs_only:true},{}),/^Costs cover your own models\./);
  assert.equal(await noted({own_costs_only:true},{costNote:'An estimate.'}),'An estimate.');

  // A new agent with two days of use still sees the whole week, its two bars at the right end.
  await mount('new');let s=await state();
  assert.equal(s.checked,'week',label+': the week is the default range');
  assert.equal(s.bars.length,2,label+': two days carry a bar');
  const slot=(s.svgW-s.hover)/7;
  assert.ok(s.bars.every(b=>b.width<=44.01),label+': a bar in a week is at most 44px wide, not the whole plot');
  assert.ok(Math.min(...s.bars.map(b=>b.x))>s.svgW*0.6,label+': the used days sit at the end of a 7-day window');
  assert.ok(slot>0&&s.grid>=2,label+': the plot carries a light scale');
  assert.match(s.sum,/2\.4K tokens/,label+': the header gives the range total');
  // 4 weeks: the same two bars become narrow and keep to the far right.
  await page.click('[data-model-analytics-range="month"]');s=await state();
  assert.equal(s.checked,'month');
  assert.ok(s.bars.every(b=>b.width<=s.svgW/28),label+': 4 weeks draws 28 day slots');
  assert.ok(Math.min(...s.bars.map(b=>b.x))>s.svgW*0.9,label+': the used days stay at the right end');
  // Custom: three days chosen in the menu.
  await page.click('[data-model-analytics-range="custom"]');
  const ends=await page.evaluate(()=>{const d=ms=>new Date(ms).toISOString().slice(0,10);return [d(Date.now()-2*864e5),d(Date.now())];});
  await page.fill('[data-model-analytics-from]',ends[0]);await page.fill('[data-model-analytics-to]',ends[1]);
  await page.click('[data-model-analytics-apply]');s=await state();
  assert.equal(s.checked,'custom');
  assert.equal(s.labels.length,3,label+': a custom 3-day range shows 3 days');

  // 24 models: the six busiest plus one grey Other, in one list under the plot.
  await mount('busy');s=await state();
  assert.equal(s.tips,0,label+': no floating panel covers the plot');
  assert.equal(s.legends,0,label+': no second legend repeats the list');
  assert.equal(s.rows.length,7,label+': six named rows and Other');
  assert.match(s.rows[6].text,/^18 other models/,label+': the rest fold into Other');
  assert.equal(s.rows[6].color,'var(--fg-4)');
  assert.equal(new Set(s.rows.slice(0,6).map(r=>r.color)).size,6,label+': six distinct colours');
  assert.equal(s.renderedW,s.svgW,label+': the drawing is shown at its real pixel width');
  assert.equal(s.svgW,s.chartW,label+': and fills the chart');
  assert.equal(s.overflow,false,label+': the page never scrolls sideways');
  const before=Object.fromEntries(s.rows.map(r=>[r.series,r.color]));
  if(label==='phone'){
   assert.deepEqual(s.rows.map(r=>r.shown),[true,true,true,true,false,false,false],label+': the first four rows show');
   assert.ok(s.moreShown);
   await page.click('[data-model-analytics-list-more]');s=await state();
   assert.ok(s.rows.every(r=>r.shown),label+': +3 more opens the list');
   // A swipe up over the bars scrolls the page and reads nothing; a tap reads the day under it.
   await page.evaluate(()=>{document.body.style.paddingBottom='1200px';document.querySelector('.ac-model-analytics-hover-layer').scrollIntoView({block:'center'});});
   const plot=await page.locator('.ac-model-analytics-hover-layer').boundingBox(),x=plot.x+plot.width/2,y=plot.y+plot.height*0.7;
   const from=await page.evaluate(()=>scrollY),sum=(await state()).sum,cdp=await context.newCDPSession(page);
   const finger=(type,at)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:at===null?[]:[{x,y:at}]});
   await finger('touchStart',y);for(let step=1;step<=8;step++)await finger('touchMove',y-step*12);await finger('touchEnd',null);await page.waitForTimeout(200);
   assert.ok(await page.evaluate(()=>scrollY)>from,label+': the page scrolled');
   assert.equal((await state()).sum,sum,label+': and the chart read nothing');
   const now=await page.locator('.ac-model-analytics-hover-layer').boundingBox();
   await page.touchscreen.tap(now.x+now.width/2,now.y+now.height/2);
   assert.match((await state()).sum,/(Mon|Tue|Wed|Thu|Fri|Sat|Sun), /,label+': a tap reads a day');
  }else{
   assert.ok(s.rows.every(r=>r.shown)&&!s.moreShown,label+': a wide chart shows every row');
   // Pointing at a day swaps the header and the list to that day.
   const layer=await page.locator('.ac-model-analytics-hover-layer').boundingBox();
   await page.mouse.move(layer.x+layer.width*0.5,layer.y+layer.height*0.5);
   s=await state();
   assert.match(s.sum,/(Mon|Tue|Wed|Thu|Fri|Sat|Sun), /,label+': the header names the pointed day');
  }
  // Lines: one line per shown series.
  await page.click('[data-chart-popover="more"]');await page.click('[data-model-analytics-layout="lines"]');
  s=await state();assert.equal(s.lines,7,label+': lines draws one line per row');
  // Per hour ranks the models the other way round; a model on screen in both keeps its colour.
  await page.selectOption('[data-model-analytics-interval]','hour');await page.waitForTimeout(150);await page.keyboard.press('Escape');
  s=await state();
  const after=Object.fromEntries(s.rows.map(r=>[r.series,r.color]));
  assert.equal(s.rows[0].series,'m4',label+': the hourly view has its own ranking');
  let kept=0;
  for(const [series,color] of Object.entries(after))if(before[series]&&series!=='__other__'){kept++;assert.equal(color,before[series],label+': '+series+' keeps its colour');}
  assert.equal(kept,3,label+': models 4 to 6 are on screen in both views');
  assert.equal(new Set(Object.values(after)).size,7,label+': still no repeated colour');
  assert.ok(await page.locator('.ac-model-analytics-range').isHidden(),label+': the day range control hides per hour');
  assert.deepEqual(errors,[],label+': no page errors');
  await context.close();
 }
 console.log('model-analytics browser test passed');
}finally{await browser?.close();server.close();}
