import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.PLAYWRIGHT_MODULE||'playwright');
const root=path.resolve(new URL('../../../..',import.meta.url).pathname);

// The saved build-audit setting the fixture answers: 'report', 'blocking', 'off', or null for no answer (404).
let auditMode='report';
function makeServer() {
  const server=http.createServer(async(req,res)=>{
    const url=new URL(req.url,'http://localhost');
    if(url.pathname==='/api/v3/auth/me'){res.setHeader('content-type','application/json');res.end(JSON.stringify({is_admin:true,csrf_token:'fixture'}));return;}
    if(url.pathname==='/api/v3/admin/configuration/build_audit'){
      res.setHeader('content-type','application/json');
      if(auditMode===null){res.statusCode=404;res.end('{}');return;}
      res.end(JSON.stringify({digest:'d',config:{prebuild:auditMode==='blocking'?'agent-a':'',report:auditMode==='report'?'agent-a':'',auditor:'agent-a',docs:'',steward:''}}));return;
    }
    if(url.pathname==='/api/v3/admin/performance'){
      const days=Number(url.searchParams.get('window_days')||30);
      res.setHeader('content-type','application/json');
      // The broker sends report_only and pipeline for every window but 7 days, which reads "Not measured".
      const flows=days===7?{}:{report_only:{pass:75,revise:15,superseded:1},
        pipeline:{released:20,not_audited:1,send_backs:3,blocking_findings:10,pauses:0,disputes:{opened:2,stands:1,withdrawn:1},
          wait_seconds:{count:10,median:41.2,p90:130,over_600:1},slot_wait_seconds:{count:4,median:12,p90:30},
          // 90 days: a broker without the late audit (R6a) sends no `late`.
          ...(days===90?{}:{late:days===365?{waiting:1,passed:3}:{waiting:1,running:0,passed:3,faults:1,never:2}})}};
      res.end(JSON.stringify({...flows,window_days:days,totals:{user_overrides:2},problems:{},tests:{},builders:[],auditors:[],audits:[],summary:null,
        auto_plus:{would_move_up:4,error_triggers:2,near_repeats:1,ended_by_success:2,ended_early:1,ended_by_call_limit:1,ended_untried:1,would_stop:1,dropped:0,
          tools:[{name:'shell',count:3},{name:'python',count:1}],classes:[{name:'rustc:E0308',count:2},{name:'',count:2}],
          rows:[{kind:'would_move_up',trigger:'error',outcome:'near',count:1,average_calls:0,within_one_call:1},
            {kind:'would_end',trigger:'step',outcome:'step_succeeded',count:2,average_calls:3,within_one_call:1}]}}));
      return;
    }
    if(url.pathname==='/fixture'){
      res.setHeader('content-type','text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><section id="perf"></section>'+
       '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'+
       // The app shell's own stylesheets (web/index.html), so the page is checked with its real styles.
       '<link rel="stylesheet" href="/web/boot/boot.css"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/scrollbars/scrollbars.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/components/page-compat/page-compat.css"><link rel="stylesheet" href="/web/components/models/models-base.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/components/models/model-analytics.css"><link rel="stylesheet" href="/web/components/models/model-menu.css"><link rel="stylesheet" href="/web/components/models/save-indicator.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/models/delete-control.css"><link rel="stylesheet" href="/web/components/search-field/search-field.css"><link rel="stylesheet" href="/web/components/plan-panel/plan-panel.css"><link rel="stylesheet" href="/web/components/option-list/option-list.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/subpage-list/subpage-list.css"><link rel="stylesheet" href="/web/content/content.css"><link rel="stylesheet" href="/web/components/badge/badge.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/card/card.css"><link rel="stylesheet" href="/web/components/confirm-dialog/confirm-dialog.css"><link rel="stylesheet" href="/web/components/elevation/elevation.css"><link rel="stylesheet" href="/web/components/grid/grid.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/stat/stat.css"><link rel="stylesheet" href="/web/components/stack/stack.css"><link rel="stylesheet" href="/web/components/tile/tile.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/chat/controls/session-title/session-title.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/session/shelf.css"><link rel="stylesheet" href="/web/chat/controls/session-dropdown/row.css"><link rel="stylesheet" href="/web/chat/composer-above.css"><link rel="stylesheet" href="/web/chat/composer/composer.css"><link rel="stylesheet" href="/web/chat/controls/input/input.css"><link rel="stylesheet" href="/web/components/refresh/refresh.css"><link rel="stylesheet" href="/web/components/sidebar-button/sidebar-button.css"><link rel="stylesheet" href="/web/components/control-box/control-box.css"><link rel="stylesheet" href="/web/components/press/press.css">'+
       '<link rel="stylesheet" href="/web/admin/pages/users/users.css">'+
       '<link rel="stylesheet" href="/web/admin/pages/issues/issues.css">'+
       '<link rel="stylesheet" href="/web/admin/pages/performance/performance.css">'+
       '<script type="module">import {mountPerformance} from "/web/admin/pages/performance/performance-page.js";await mountPerformance(document.querySelector("#perf"));</script>');
      return;
    }
    try{
      const file=path.resolve(root,'.'+url.pathname);if(!file.startsWith(root+'/'))throw Error('outside');
      res.setHeader('content-type',file.endsWith('.js')?'text/javascript':file.endsWith('.css')?'text/css':'application/json');
      res.end(await fs.readFile(file));
    }catch{res.statusCode=404;res.end('{}');}
  });
  return server;
}

let browser;
try{
  browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH||'/snap/bin/chromium',headless:true,args:['--no-sandbox']});
  const server=makeServer();
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const base='http://127.0.0.1:'+server.address().port;
  // Default window when nothing is stored.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'30');
    assert.deepEqual(errors,[]);
    // Auto-plus: tiles with their shares, the measurement rows and the triggering tools.
    const plus=page.locator('.pt-section',{has:page.locator('.pt-title',{hasText:'Auto-plus'})});
    await plus.waitFor();
    const tile=(label)=>plus.locator('.pt-tile',{has:page.locator('.pt-tile-label',{hasText:label})});
    assert.equal(await tile('Would move up').locator('.pt-tile-value').textContent(),'4');
    assert.match(await tile('Near repeats').getAttribute('title'),/^50% of error triggers/);
    assert.match(await tile('Ended early').getAttribute('title'),/^25% of moves/);
    assert.match(await tile('Step not tried again').getAttribute('title'),/^25% of moves: the calls went to other work/);
    const text=await plus.textContent();
    assert.match(text,/would move up/);
    assert.match(text,/rustc:E0308/);
    assert.equal(await plus.locator('table').nth(2).locator('tr').count(),2,'empty classes are left out');
    await context.close();
  }
  // Report-only results and blocking audits: numbers for 30 days, "Not measured" for 7, no sideways scroll at 390 px.
  for(const viewport of [{width:390,height:844},{width:1280,height:900}]){
    const context=await browser.newContext({viewport});
    const page=await context.newPage();
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(base+'/fixture');
    const box=(title)=>page.locator('.pt-section',{has:page.locator('.pt-title',{hasText:title})});
    const value=(title,label)=>box(title).locator('.pt-tile',{has:page.locator('.pt-tile-label',{hasText:new RegExp('^'+label+'$')})});
    await box('Blocking audits').locator('.pt-tile').first().waitFor();
    assert.equal(await value('Report-only results','Passed').locator('.pt-tile-value').textContent(),'75');
    assert.equal(await value('Report-only results','Never started').locator('.pt-tile-value').textContent(),'0');
    assert.equal(await value('Report-only results','Audits').locator('.pt-tile-value').textContent(),'91');
    assert.match(await value('Blocking audits','Findings withdrawn').getAttribute('title'),/^10%/);
    assert.equal(await value('Blocking audits','Left to the user').locator('.pt-tile-value').textContent(),'not measured');
    const first=await box('Blocking audits').locator('table tr').nth(1).locator('td').allTextContents();
    assert.deepEqual(first.slice(1),['10','41 s','2.2 min','1 (10%)']);
    assert.deepEqual((await box('Blocking audits').locator('table tr').nth(3).locator('td').allTextContents()).slice(1,2),['not measured']);
    // On Report only the zeros of Blocking audits are no result: one line says so.
    assert.equal(await box('Blocking audits').locator('.pt-audit-mode').textContent(),'Build audits are on Report only, so nothing is being held now.');
    assert.match(await box('Overview').textContent(),/Overruled by the user/);
    assert.ok(!(await box('Overview').textContent()).includes('User overrides'));
    // Every cell of the waiting table fits inside its box: nothing clipped at the right, no column squeezed to one word a line.
    const cells=await box('Blocking audits').locator('table').first().evaluate(t=>{const box=t.closest('.dt-wrap').getBoundingClientRect();
      return [...t.querySelectorAll('td')].map(td=>{const r=td.getBoundingClientRect();return {right:r.right<=box.right+1,width:r.width,text:td.textContent}});});
    assert.ok(cells.every(c=>c.right),'waiting table cells fit at '+viewport.width+' px');
    if(viewport.width<600)assert.ok(cells.filter(c=>c.text.startsWith('Release ready')).every(c=>c.width>=viewport.width/2),'the waiting name gets a full line on a phone');
    const wide=await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1);
    assert.equal(wide,true,'the page does not scroll sideways at '+viewport.width+' px');
    // The row "Late audits": the five counts, under their own headings; without `late`, "not measured" and dashes.
    const late=async()=>box('Blocking audits').locator('table').nth(1).evaluate(t=>[[...t.querySelectorAll('th')].map(n=>n.textContent),[...t.querySelectorAll('td')].map(n=>n.textContent)]);
    assert.deepEqual(await late(),[['After release','Waiting','Running','No proven fault','Proven faults','Never audited'],['Late audits','1','0','3','1','2']]);
    await page.selectOption('.pt-window','90');
    await page.waitForFunction(()=>[...document.querySelectorAll('.pt-section table')].some(t=>t.textContent.startsWith('After release')&&t.textContent.includes('not measured')));
    assert.deepEqual((await late())[1],['Late audits','not measured','—','—','—','—']);
    // A count missing inside `late` is not measured either, never 0.
    await page.selectOption('.pt-window','365');
    await page.waitForFunction(()=>[...document.querySelectorAll('.pt-section table')].some(t=>t.textContent.startsWith('After release')&&t.textContent.includes('Late audits1')));
    assert.deepEqual((await late())[1],['Late audits','1','not measured','3','not measured','not measured']);
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true,'no sideways scroll with the late row at '+viewport.width+' px');
    await page.selectOption('.pt-window','7');
    await page.waitForFunction(()=>[...document.querySelectorAll('.pt-section')].filter(s=>s.textContent.includes('Not measured')).length===2);
    for(const title of ['Report-only results','Blocking audits']){
      assert.match(await box(title).textContent(),/Not measured/);
      assert.equal(await box(title).locator('.pt-tile').count(),0);
    }
    assert.deepEqual(errors,[]);
    await context.close();
  }
  // The waiting table in a 491 px column (desktop with the chat panel open): every cell fits and the waiting name is the widest column.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.goto(base+'/fixture');
    await page.addStyleTag({content:'#perf{width:491px}'});
    const table=page.locator('.pt-section',{has:page.locator('.pt-title',{hasText:'Blocking audits'})}).locator('table').first();
    await table.waitFor();
    const fit=await table.evaluate(t=>{const box=t.closest('.dt-wrap');const widths=[...t.rows[0].cells].map(c=>c.getBoundingClientRect().width);
      return {inside:t.getBoundingClientRect().right<=box.getBoundingClientRect().right+1,noScroll:box.scrollWidth<=box.clientWidth+1,widths};});
    assert.ok(fit.inside&&fit.noScroll,'the waiting table fits 491 px');
    assert.ok(fit.widths[0]>Math.max(...fit.widths.slice(1)),'the waiting name is the widest column: '+fit.widths.join(','));
    // The late-audit row fits the same column.
    const lateFits=await page.locator('.pt-section',{has:page.locator('.pt-title',{hasText:'Blocking audits'})}).locator('table').nth(1)
      .evaluate(t=>{const box=t.closest('.dt-wrap');return box.scrollWidth<=box.clientWidth+1;});
    assert.ok(lateFits,'the late-audit table fits 491 px');
    await context.close();
  }
  // Blocking says nothing extra; Off has its own line; without the setting the page still shows, with no line.
  for(const [mode,line] of [['blocking',null],['off','Build audits are Off, so nothing is being held now.'],[null,null]]){
    auditMode=mode;
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.goto(base+'/fixture');
    const flow=page.locator('.pt-section',{has:page.locator('.pt-title',{hasText:'Blocking audits'})});
    await flow.locator('.pt-tile').first().waitFor();
    if(line)assert.equal(await flow.locator('.pt-audit-mode').textContent(),line);
    else assert.equal(await flow.locator('.pt-audit-mode').count(),0,String(mode));
    await context.close();
  }
  auditMode='report';
  // A stored valid window is selected on mount.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.addInitScript(()=>{try{localStorage.setItem('webagent.performance.windowDays','90');}catch{}})
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'90');
    await context.close();
  }
  // Choosing a window persists and survives a reload.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    await page.selectOption('.pt-window','7');
    await page.waitForTimeout(100);
    await page.reload();
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'7');
    await context.close();
  }
  // An invalid stored value is ignored.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.addInitScript(()=>{try{localStorage.setItem('webagent.performance.windowDays','42');}catch{}})
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'30');
    await context.close();
  }
  // Storage being blocked does not break the page.
  {
    const context=await browser.newContext({viewport:{width:1280,height:900}});
    const page=await context.newPage();
    await page.addInitScript(()=>{window.localStorage={getItem(){throw new Error('blocked');},setItem(){throw new Error('blocked');}};});
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(base+'/fixture');
    await page.waitForFunction(()=>document.querySelector('.pt-window')!==null);
    assert.equal(await page.locator('.pt-window').inputValue(),'30');
    assert.deepEqual(errors,[]);
    await context.close();
  }
  await new Promise(resolve=>server.close(resolve));
}finally{await browser?.close();}
