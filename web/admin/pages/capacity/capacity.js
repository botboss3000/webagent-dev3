// App → Capacity: reads the administrator-only /api/v3/admin/system/capacity answer and turns it
// into the page's verdict line, six tiles and sections. Pure apart from readCapacity's fetch, so
// the node tests cover it. A failed or malformed read is "Unavailable", never zeros; numbers that
// arrive with a later release say "Not measured yet".
const LEVELS=new Set(['normal','watch','problem']);
const count=value=>Number.isInteger(value)&&value>=0;
const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
export const MARKS={normal:['●','Normal'],watch:['▲','Watch'],problem:['■','Problem'],unavailable:['■','Unavailable'],unmeasured:['○','Not measured yet']};

/** Fetch and check the answer; failures come back as {read_error}. */
export async function readCapacity(signal){
 try{
  const response=await fetch('/api/v3/admin/system/capacity',{credentials:'same-origin',cache:'no-store',signal});
  if(!response.ok)throw Error(response.status===401?'Sign in required':response.status===403||response.status===404?'Administrator access required':'Capacity unavailable ('+response.status+')');
  const view=await response.json();
  const sections=['loops','runs','databases','api','refusals','worker','access_checks'];
  if(!object(view)||view.schema_version!==1||!count(view.sampled_at)||!count(view.age_seconds)||!object(view.verdict)||!LEVELS.has(view.verdict.state)
   ||!Array.isArray(view.verdict.reasons)||!view.verdict.reasons.every(r=>typeof r==='string')||!object(view.thresholds)||!count(view.thresholds.stale_after_seconds)
   ||!sections.every(name=>object(view[name])))throw Error('Invalid capacity response');
  return view;
 }catch(error){if(error.name==='AbortError')throw error;return {read_error:error.message};}
}

const plural=(n,word)=>n+' '+word+(n===1?'':'s');
/** Bytes as MiB or GiB, one decimal. */
export function bytes(n){
 if(!count(n))return '—';
 const gib=n/1073741824;
 return gib>=1?gib.toFixed(1)+' GiB':(n/1048576).toFixed(0)+' MiB';
}
const unmeasured=section=>object(section)&&section.measured===false;
const unavailable=section=>!object(section)||section.available===false;
/** One gauge {now,max,level} as text and level; `format` renders each figure. */
function gaugeField(label,gauge,format=String){
 if(unavailable(gauge)||!count(gauge.now))return {label,value:'Unavailable',level:'unavailable'};
 const max=count(gauge.max)?gauge.max:null;
 return {label,value:format(gauge.now)+(max===null?' (no limit)':' of '+format(max)),level:LEVELS.has(gauge.level)?gauge.level:'unavailable',bar:max?Math.min(1,gauge.now/max):null};
}
const plain=(label,value)=>({label,value:value===null||value===undefined?'—':String(value),level:null});
const later=(label,section)=>({label,value:'Not measured yet (release '+(section?.arrives_in||'R2')+')',level:'unmeasured'});

/** Program memory the allocator keeps without using it: `anon` minus in use, never below 0. */
export function keptFree(anon,inUse){return count(anon)&&count(inUse)?Math.max(0,anon-inUse):null;}

/** Memory rows: each process's program memory against its container's limit (Watch from the
 * memory alert's percent), then the allocator's in use and free, the allocator settings and automatic
 * release this process started with, and a marker when the settings file now differs; a loop's figures are as of its
 * last counters row. Missing figures read Unavailable, never zero. */
export function memoryFields(view){
 const alert=count(view.thresholds?.memory_alert_percent)?view.thresholds.memory_alert_percent:80;
 const rows=[['API',view.memory?.api,null]];
 for(const loop of Array.isArray(view.memory?.loops)?view.memory.loops:[])rows.push(['Loop '+loop.index,loop.memory,loop.memory?.at]);
 const fields=[];
 for(const [name,report,at] of rows){
  const c=report?.container,a=report?.allocator;
  const old=count(at)&&count(view.sampled_at)?' · as of '+Math.max(0,view.sampled_at-at)+' s ago':'';
  if(!object(c)||!count(c.anon)){fields.push({label:name+' program memory',value:'Unavailable',level:'unavailable'});continue;}
  const max=count(c.max)?c.max:null;
  const level=max&&c.anon*100>=max*alert?'watch':'normal';
  fields.push({label:name+' program memory (container limit)',value:bytes(c.anon)+(max?' of '+bytes(max):' (no limit)')+old,level,bar:max?Math.min(1,c.anon/max):null});
  // glibc keeps counting pages it has given back as free, so what is kept is program memory minus in use.
  // Kept free is this process's own program memory minus in use and its large mapped blocks: a loop container holds every loop process.
  const own=report?.process?.anon;
  fields.push(object(a)&&count(a.in_use)?plain(name+' allocator',bytes(a.in_use)+' in use'+(count(own)?' · '+bytes(keptFree(own,a.in_use+(count(a.mapped)?a.mapped:0)))+' kept free':'')):{label:name+' allocator',value:'Unavailable',level:'unavailable'});
  // What this process applied at its own start (not the file's current text): 0 is glibc's own value.
  const set=report?.allocator_setting;
  if(object(set)&&count(set.arena_max)&&count(set.trim_threshold_bytes))fields.push(plain(name+' allocator settings','memory pools '+(set.arena_max?'at most '+set.arena_max:'glibc default')+' · trim at '+(set.trim_threshold_bytes?bytes(set.trim_threshold_bytes):'glibc default')
    // Freed-memory wiping (R3), shown once the process reports it.
    +(typeof set.wipe_on_free==='boolean'?' · freed memory '+(set.wipe_on_free?'wiped':'not wiped'):'')
    +(count(set.perturb_byte)?' · glibc perturb '+(set.perturb_byte?set.perturb_byte:'off'):'')));
  const r=report?.auto_release;
  if(object(r))fields.push(plain(name+' automatic release',!r.enabled?'off':'on every '+r.interval_seconds+' s from '+bytes(r.min_free_bytes)+' kept · '+plural(r.releases,'release')+(r.releases?', last '+bytes(r.last_given_back_bytes)+' given back, longest '+r.longest_ms+' ms':'')));
  // The file on disk now holds other allocator values than this process started with.
  if(report?.restart_pending===true)fields.push(plain(name+' settings file','differs from these values · takes effect at next restart'));
 }
 fields.push(plain('Memory alert from','program memory at '+alert+' % of the limit'));
 return fields;
}

/** The page model: verdict, tiles and sections from a checked answer (or a read error). */
export function capacityModel(view,{nowMs=Date.now(),fetchedAtMs=nowMs}={}){
 if(!view||view.read_error){
  const text=view?.read_error||'Loading…';
  return {verdict:{state:view?'unavailable':'loading',text,detail:''},tiles:[],sections:[],reasons:view?[text]:[]};
 }
 const age=Math.max(0,Math.round((nowMs-fetchedAtMs)/1000))+view.age_seconds;
 const stale=age>view.thresholds.stale_after_seconds;
 const loops=view.loops,runs=view.runs,databases=view.databases,api=view.api,access=view.access_checks;
 const reasons=[...view.verdict.reasons];
 if(stale)reasons.unshift('numbers are '+age+' s old');
 const state=stale&&view.verdict.state==='normal'?'watch':view.verdict.state;
 const detail=['updated '+age+' s ago'];
 if(!unavailable(loops))detail.push(plural(loops.count,'loop'));
 const loopTile=unavailable(loops)?{value:'Unavailable',level:'unavailable'}
  :{value:loops.serving+' of '+loops.count+' serving',level:loops.serving===loops.count&&loops.count>0?'normal':'problem'};
 const runTile=unavailable(runs)?{value:'Unavailable',level:'unavailable'}:gaugeField('',runs.holding_places);
 // Idle account databases keep their slot until another account needs one: waiting requests are the signal.
 const dbTile={...gaugeField('',databases.open),level:count(databases.waiting)?(databases.waiting>0?'watch':'normal'):'unavailable'};
 const taskTile=unavailable(api)?{value:'Unavailable',level:'unavailable'}:gaugeField('',api.tasks);
 const tiles=[
  {key:'places',section:'runs',label:'Run places',value:runTile.value,level:runTile.level},
  {key:'starts',section:'runs',label:'Start wait',value:'Not measured yet',level:'unmeasured'},
  {key:'loops',section:'loops',label:'Loops',value:loopTile.value,level:loopTile.level},
  {key:'refused',section:'refusals',label:'Refused',value:'Not measured yet',level:'unmeasured'},
  {key:'databases',section:'databases',label:'Databases',value:dbTile.value,level:dbTile.level},
  {key:'tasks',section:'api',label:'API tasks',value:taskTile.value,level:taskTile.level},
 ];
 const sections=[];
 sections.push({id:'attention',title:'Needs attention ('+reasons.length+')',fields:reasons.length?reasons.map(r=>({label:'',value:r,level:state})):[plain('','Nothing needs attention.')]});
 sections.push({id:'loops',title:'Loops and heartbeat',fields:unavailable(loops)?[{label:'Loops',value:'Unavailable',level:'unavailable'}]:[
  ...loops.members.map(m=>({label:'Loop '+m.index,value:m.state+' · '+(m.heartbeat_age_seconds===null?'no heartbeat':'beat '+m.heartbeat_age_seconds+' s ago')+' · '+plural(m.runs_in_progress,'run')+' · '+plural(m.accounts,'account'),level:m.state==='serving'?'normal':'problem'})),
  plain('Accounts in all',loops.accounts_total),
  later('Loop pass time',loops.pass_time),
  later('Wait for the loop lock',loops.lock_wait),
 ]});
 sections.push({id:'runs',title:'Runs and starts',fields:unavailable(runs)?[{label:'Runs',value:'Unavailable',level:'unavailable'}]:[
  gaugeField('Runs holding a place (server ceiling)',runs.holding_places),
  plain('Ordinary runs start below',runs.ordinary_limit===null?'no limit':runs.ordinary_limit),
  plain('Places kept for administrators',runs.reserved_admin_runs),
  plain('Run slots held (includes stopped and parked runs)',runs.held_slots),
  gaugeField('Busiest agent: ordinary runs held',runs.busiest_agent),
  later('Runs waiting for a place',runs.waiting_for_place),
  later('Start wait',runs.start_wait),
  later('Claim refusals by reason',runs.claim_refusals),
 ]});
 sections.push({id:'databases',title:'Databases',fields:[
  gaugeField('Account databases open in the API (idle ones keep their slot until another account needs it)',databases.open),
  plain('Requests waiting for a database slot',databases.waiting),
  later('Refused for want of a slot',databases.refused),
  later('Each loop\'s account databases',databases.loops),
 ]});
 sections.push({id:'api',title:'API and container',fields:unavailable(api)?[{label:'API',value:'Unavailable',level:'unavailable'}]:[
  gaugeField('Container tasks',api.tasks),
  gaugeField('Container memory',api.memory_bytes,bytes),
  plain('Times the container was held back for processor time',api.cpu_throttled),
  plain('API process threads',api.threads),
  plain('Open file descriptors',api.open_descriptors),
  plain('Server load average (1, 5, 15 min)',api.load_average),
  later('Wait for the API lock',api.lock_wait),
 ]});
 sections.push({id:'memory',title:'Memory',fields:memoryFields(view)});
 sections.push({id:'refusals',title:'Refusals',fields:[later('503, 429 and 500 answers by cause',view.refusals)]});
 sections.push({id:'worker',title:'Tool worker',fields:[later('Worker reachable, round trip, commands, terminals, browsers',view.worker)]});
 const kinds=object(access?.kinds)?Object.entries(access.kinds):[];
 sections.push({id:'access',title:'Access checks',badge:unavailable(access)?'Unavailable':plural(access.disagreements,'disagreement'),fields:unavailable(access)?[{label:'Access checks',value:'Unavailable',level:'unavailable'}]:[
  plain('Mode',access.mode),
  {label:'Disagreements',value:String(access.disagreements),level:access.disagreements?'problem':'normal'},
  ...kinds.map(([kind,row])=>plain(kind.replace(/_/g,' '),row.checks+' checks · '+row.changed+' changed · '+row.disagreements+' disagreements')),
 ]});
 const [,word]=MARKS[state]||MARKS.unavailable;
 return {verdict:{state,text:word+' — '+(reasons.length?reasons[0]+(reasons.length>1?' (+'+(reasons.length-1)+' more)':''):'nothing near a limit'),detail:detail.join(' · ')},tiles,sections,reasons};
}
