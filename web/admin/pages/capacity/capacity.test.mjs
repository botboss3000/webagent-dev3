import assert from 'node:assert/strict';
import test from 'node:test';
import { readCapacity, capacityModel, bytes, memoryFields, keptFree } from './capacity.js';

const later=release=>({measured:false,arrives_in:release});
const gauge=(now,max,level='normal')=>({now,max,level});
const member=(index,state='serving')=>({index,state,heartbeat_age_seconds:1,started_at:1,runs_in_progress:0,accounts:3});
const view=(over={})=>({schema_version:1,sampled_at:1000,age_seconds:0,
  verdict:{state:'normal',reasons:[]},thresholds:{watch_percent:70,stale_after_seconds:15,source:'live'},
  limits:{loops:2,max_active_runs:10,reserved_admin_runs:1,ordinary_limit:9,agent_cap:5,db_bound:192},
  loops:{available:true,count:2,serving:2,accounts_total:6,members:[member(0),member(1)],pass_time:later('R2'),lock_wait:later('R2')},
  runs:{available:true,holding_places:gauge(1,10),ordinary_limit:9,reserved_admin_runs:1,held_slots:4,busiest_agent:gauge(1,5),waiting_for_place:later('R2'),start_wait:later('R2'),claim_refusals:later('R2')},
  databases:{available:true,open:gauge(14,192),waiting:0,refused:later('R2'),loops:later('R2')},
  api:{available:true,tasks:gauge(123,1024),memory_bytes:gauge(536870912,2147483648),cpu_throttled:0,threads:40,open_descriptors:60,load_average:'0.5 0.4 0.3',lock_wait:later('R2')},
  refusals:later('R2'),worker:later('R3'),
  access_checks:{available:true,mode:'shadow',disagreements:0,kinds:{fence:{checks:9,changed:1,disagreements:0}}},...over});
const answer=(body,status=200)=>async()=>({ok:status===200,status,json:async()=>body});
const tile=(model,key)=>model.tiles.find(t=>t.key===key);
const field=(model,section,label)=>model.sections.find(s=>s.id===section).fields.find(f=>f.label===label);

test('a quiet server reads Normal with each number against its limit', () => {
  const model=capacityModel(view(),{nowMs:0,fetchedAtMs:0});
  assert.equal(model.verdict.state,'normal');
  assert.match(model.verdict.text,/^Normal/);
  assert.equal(model.verdict.detail,'updated 0 s ago · 2 loops');
  assert.equal(tile(model,'places').value,'1 of 10');
  assert.equal(tile(model,'loops').value,'2 of 2 serving');
  assert.equal(tile(model,'databases').value,'14 of 192');
  assert.equal(tile(model,'tasks').value,'123 of 1024');
  assert.equal(model.tiles.length,6);
  const full=capacityModel(view({databases:{...view().databases,open:gauge(192,192),waiting:0}}),{nowMs:0});
  assert.equal(tile(full,'databases').level,'normal');
  const waiting=capacityModel(view({databases:{...view().databases,open:gauge(192,192),waiting:2}}),{nowMs:0});
  assert.equal(tile(waiting,'databases').level,'watch');
  assert.equal(field(model,'api','Container memory').value,'512 MiB of 2.0 GiB');
  assert.equal(field(model,'runs','Runs holding a place (server ceiling)').bar,0.1);
});

test('later numbers say not measured yet, never zero', () => {
  const model=capacityModel(view(),{nowMs:0});
  assert.equal(tile(model,'starts').level,'unmeasured');
  assert.equal(tile(model,'refused').value,'Not measured yet');
  assert.match(field(model,'runs','Start wait').value,/Not measured yet \(release R2\)/);
  assert.match(model.sections.find(s=>s.id==='worker').fields[0].value,/release R3/);
});

test('the server verdict and its reasons lead; a stale answer turns Watch', () => {
  const watch=capacityModel(view({verdict:{state:'watch',reasons:['run places 8 of 10','x']}}),{nowMs:0});
  assert.equal(watch.verdict.state,'watch');
  assert.equal(watch.verdict.text,'Watch — run places 8 of 10 (+1 more)');
  assert.equal(watch.sections[0].title,'Needs attention (2)');
  const stale=capacityModel(view(),{nowMs:20000,fetchedAtMs:0});
  assert.equal(stale.verdict.state,'watch');
  assert.match(stale.verdict.text,/numbers are 20 s old/);
});

test('an unavailable section is shown as Unavailable', () => {
  const model=capacityModel(view({runs:{available:false,reason:'not_readable'},verdict:{state:'problem',reasons:['runs unavailable']}}),{nowMs:0});
  assert.equal(model.verdict.state,'problem');
  assert.equal(tile(model,'places').level,'unavailable');
  assert.equal(model.sections.find(s=>s.id==='runs').fields[0].value,'Unavailable');
  const stale=capacityModel(view({loops:{...view().loops,serving:1,members:[member(0),member(1,'stale')]}}),{nowMs:0});
  assert.equal(tile(stale,'loops').level,'problem');
});

test('refused, failed or malformed reads never look healthy', async () => {
  const original=globalThis.fetch;
  try{
    globalThis.fetch=answer({},403);
    assert.equal((await readCapacity()).read_error,'Administrator access required');
    globalThis.fetch=answer({...view(),verdict:{state:'fine',reasons:[]}});
    assert.equal((await readCapacity()).read_error,'Invalid capacity response');
    globalThis.fetch=answer({...view(),worker:null});
    assert.ok((await readCapacity()).read_error);
    globalThis.fetch=answer(view());
    assert.equal((await readCapacity()).schema_version,1);
  }finally{globalThis.fetch=original;}
  const model=capacityModel({read_error:'Capacity unavailable (500)'});
  assert.equal(model.verdict.state,'unavailable');
  assert.equal(model.tiles.length,0);
  assert.equal(bytes(undefined),'—');
});

test('memory rows show program memory against the limit and the allocator, never zeros', () => {
  const mib=n=>n*1048576;
  const memory={api:{container:{anon:mib(1700),max:mib(2048),current:mib(1900),inactive_file:0},process:{anon:mib(1700)},allocator:{taken:mib(1600),in_use:mib(400),free:mib(1200),mapped:0},at:1000},
    loops:[{index:0,memory:{container:{anon:mib(512),max:null},allocator:null,at:990}},{index:1,memory:null}]};
  const fields=memoryFields(view({memory,thresholds:{...view().thresholds,memory_alert_percent:80}}));
  const row=label=>fields.find(f=>f.label===label);
  assert.equal(row('API program memory (container limit)').value,'1.7 GiB of 2.0 GiB');
  assert.equal(row('API program memory (container limit)').level,'watch');
  assert.equal(row('API allocator').value,'400 MiB in use · 1.3 GiB kept free');
  assert.equal(row('Loop 0 program memory (container limit)').value,'512 MiB (no limit) · as of 10 s ago');
  assert.equal(row('Loop 0 allocator').level,'unavailable');
  assert.equal(row('Loop 1 program memory').value,'Unavailable');
  assert.equal(row('Memory alert from').value,'program memory at 80 % of the limit');
  const none=memoryFields(view());
  assert.equal(none.find(f=>f.label==='API program memory').level,'unavailable');
  assert.ok(capacityModel(view({memory}),{nowMs:0}).sections.some(s=>s.id==='memory'));
});

test('kept free is program memory minus in use, never below zero, and the automatic release reads plainly', () => {
  const mib=n=>n*1048576;
  assert.equal(keptFree(mib(1304),mib(104)),mib(1200));
  assert.equal(keptFree(mib(100),mib(120)),0);
  assert.equal(keptFree(null,mib(1)),null);
  const report=(auto,own=mib(1304))=>({container:{anon:mib(1304),max:mib(2048)},process:{anon:own},allocator:{taken:mib(1300),in_use:mib(104),free:mib(1197),mapped:0},auto_release:auto,at:1000});
  const on={enabled:true,interval_seconds:60,min_free_bytes:mib(256),releases:3,last_release_at:990,last_given_back_bytes:mib(820),longest_ms:45};
  // A loop's kept free comes from its own program memory (300 MiB), not its container's 1304 MiB.
  const rows=memoryFields(view({memory:{api:report(on),loops:[{index:0,memory:report({...on,enabled:false,releases:0},mib(300))},{index:1,memory:{...report(on),process:{anon:null}}}]}}));
  const row=label=>rows.find(f=>f.label===label);
  assert.equal(row('API allocator').value,'104 MiB in use · 1.2 GiB kept free');
  assert.equal(row('API automatic release').value,'on every 60 s from 256 MiB kept · 3 releases, last 820 MiB given back, longest 45 ms');
  assert.equal(row('Loop 0 automatic release').value,'off');
  assert.equal(row('Loop 0 allocator').value,'104 MiB in use · 196 MiB kept free');
  assert.equal(row('Loop 1 allocator').value,'104 MiB in use');
  // Large blocks mapped on their own are held too: 600 MiB own, 100 in use, 300 mapped leaves 200 kept free.
  const mapped={container:{anon:mib(900),max:mib(2048)},process:{anon:mib(600)},allocator:{taken:mib(150),in_use:mib(100),free:mib(50),mapped:mib(300)},at:1000};
  assert.equal(memoryFields(view({memory:{api:mapped,loops:[]}})).find(f=>f.label==='API allocator').value,'100 MiB in use · 200 MiB kept free');
});

test('each process shows the allocator settings it started with and a marker when the file now differs', () => {
  const mib=n=>n*1048576;
  const report=(extra={})=>({container:{anon:mib(500),max:mib(2048)},process:{anon:mib(500)},allocator:{taken:mib(400),in_use:mib(100),free:mib(300),mapped:0},
    allocator_setting:{arena_max:0,trim_threshold_bytes:mib(32)},auto_release:{enabled:true,interval_seconds:300,min_free_bytes:mib(1024),releases:0,last_release_at:0,last_given_back_bytes:0,longest_ms:0},at:1000,...extra});
  const rows=memoryFields(view({memory:{api:report({restart_pending:false}),loops:[{index:0,memory:report({restart_pending:true,allocator_setting:{arena_max:2,trim_threshold_bytes:0}})},{index:1,memory:report({restart_pending:null,allocator_setting:undefined})}]}}));
  const row=label=>rows.find(f=>f.label===label);
  assert.equal(row('API allocator settings').value,'memory pools glibc default · trim at 32 MiB');
  assert.equal(row('API automatic release').value.startsWith('on every 300 s from 1.0 GiB kept'),true);
  assert.equal(row('API settings file'),undefined);
  assert.equal(row('Loop 0 allocator settings').value,'memory pools at most 2 · trim at glibc default');
  assert.equal(row('Loop 0 settings file').value,'differs from these values · takes effect at next restart');
  assert.equal(row('Loop 1 allocator settings'),undefined);
  assert.equal(row('Loop 1 settings file'),undefined);
  const wiping=memoryFields(view({memory:{api:report({restart_pending:false,allocator_setting:{arena_max:0,trim_threshold_bytes:mib(32),wipe_on_free:true,perturb_byte:90}}),loops:[]}}));
  assert.equal(wiping.find(f=>f.label==='API allocator settings').value,'memory pools glibc default · trim at 32 MiB · freed memory wiped · glibc perturb 90');
});
