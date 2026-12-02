import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readDashboard,metricOptions,samplingRows} from './advanced.js';
test('dashboard contract binds window and authority, and preserves unavailable responses',async()=>{
 const original=globalThis.fetch,controller=new AbortController();let mode='good';
 globalThis.fetch=async(path,options)=>{
  if(path==='/api/v3/admin/system/revision-shadow')return mode==='good'?new Response(JSON.stringify({mode:'shadow',kinds:{fence:{checks:3,disagreements:0}}})):new Response('{}',{status:403});
  assert.equal(path,'/api/v3/admin/system/dashboard?window=7d');
  assert.equal(options.signal,controller.signal);assert.equal(options.credentials,'same-origin');
  return mode==='denied'?new Response('{}',{status:403}):new Response(JSON.stringify(mode==='good'?{schema_version:1,window:'7d',history:{points:[]},database:{probes:[]},...Object.fromEntries(['scope','devices','git','loop','throughput','usage','runtime'].map(key=>[key,{}]))}:{}));
 };
 try{
  const good=await readDashboard(controller.signal,'7d');
  assert.ok(good.history);assert.equal(good.revision_shadow.kinds.fence.checks,3);
  mode='denied';assert.equal((await readDashboard(controller.signal,'7d')).error,'Administrator access required');
  mode='invalid';assert.match((await readDashboard(controller.signal,'7d')).error,/Invalid/);
  assert.ok(metricOptions.some(([key])=>key==='db_ms'));
 }finally{globalThis.fetch=original;}
});
test('shadow sampling rows name the mode and each loop as last reported',()=>{
 const sampling={settings:{sampling:'under_load'},loops:[{loop:0,on_now:false,since:0,mode:'under_load',in_flight:1,ceiling:5},{loop:1,on_now:true,since:1000,mode:'under_load'},{loop:2,on_now:false,since:0,mode:'always'}]};
 const rows=samplingRows(sampling);
 assert.deepEqual(rows[0],['Sampling mode','under load']);
 assert.deepEqual(rows[1],['Loop 0 sampling','off · 1/5 runs']);
 assert.match(rows[2][1],/^on since .+$/);
 assert.deepEqual(rows[3],['Loop 2 sampling','off (always)']);
 assert.deepEqual(samplingRows({settings:{sampling:'off'},loops:[]}),[['Sampling mode','every check']]);
 assert.deepEqual(samplingRows(undefined),[['Sampling mode','unknown']]);
});
