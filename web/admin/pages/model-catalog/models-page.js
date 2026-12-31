'use strict';
import { mountModelTable } from '../../../components/models/model-table.js';
import { initModelAnalytics } from '../../../components/models/model-analytics.js';
import { batchedUsage, usageFetch } from '../../../components/models/v3-adapter.js';
import { showNotification } from '../../../chat/core/chat-action-panel.js';
import { mountSavePill } from '../../../components/save-pill/save-pill.js';
import { _markDrafted } from '../../../components/models/dom-utils.js';
import { createRowCompaction } from '../../../pages/agent/agent-models/compaction.js';
import { createCatalogBilling } from './billing.js';
const MISSING='NEED BACKEND CONTRACT';
const unavailable=async()=>new Response(JSON.stringify({error:MISSING}),{status:501,headers:{'Content-Type':'application/json'}});

// Actual reference template + renderer. Edits save to the catalog draft as they are made; the save
// pill lists each change from the published catalog, and its Save publishes the draft.
export async function mountAppModels(host) {
  let providers={};
  const controller=new AbortController();let disposed=false,table,analytics,observer;
  let loadGeneration=0,roster,published={},pendingKeys=[],staged=[],pill,healthView={};
  const signal=controller.signal;
  const live=()=>!disposed;
  async function request(path,method='GET',body) {
    const auth=await fetch('/api/v3/auth/me',{credentials:'same-origin',cache:'no-store',signal});
    if(!auth.ok)throw Error('Sign in required');const me=await auth.json();
    if(!me.is_admin)throw Error('Administrator access required');
    const response=await fetch('/api/v3'+path,{method,credentials:'same-origin',cache:'no-store',signal,
      headers:{'Content-Type':'application/json',...(method==='GET'?{}:{'x-csrf-token':me.csrf_token})},
      ...(body===undefined?{}:{body:JSON.stringify(body)})});
    const data=await response.json().catch(()=>({}));
    if(!response.ok)throw Object.assign(Error(data.message||data.error||'Request failed ('+response.status+')'),{body:data});
    if(!live())throw Error('Catalog page closed');return data;
  }
  const templateResponse=await fetch(new URL('./page.html',import.meta.url),{cache:'no-store',signal});
  if(!templateResponse.ok)throw Error('Model Catalog template unavailable');
  const template=document.createElement('template');template.innerHTML=await templateResponse.text();
  if(!live())return()=>{};
  host.replaceChildren(template.content.querySelector('template').content.cloneNode(true));
  host.classList.add('v3-reference-models');host.querySelector('#settings-page-models').hidden=false;
  for(const href of ['/web/components/models/reference.css','/web/components/models/pending.css','/web/components/save-pill/save-pill.css','/web/components/config-text/config-text.css','/web/pages/agent/agent-models/model.css','/web/pages/shared/compaction.css','/web/admin/pages/model-catalog/models.css']) {
    const link=document.createElement('link');link.rel='stylesheet';link.href=href;host.prepend(link);
  }
  const q=selector=>host.querySelector(selector);
  const status=q('#ac-model-scope-status');
  const path='/admin/models/catalog';
  // Each model's limits as the server works them out (window, output maximum, defaults), by entry id.
  let limitViews={};
  const rowCompaction=createRowCompaction({view:()=>({models:limitViews})},{catalog:true});
  function error(e) {if(live()&&e.name!=='AbortError')status.textContent=e.message;}
  const bridge=row=>String(row.provider||'').endsWith('_bridge');
  function rows(entries) {return Object.values(entries).map(e=>({entry_id:e.id,provider:e.transport,model:e.upstream_model,display_name:e.display_name,
    api_key:'',decision_capable:e.capabilities.includes('decision'),text_capable:e.capabilities.includes('text'),vision_capable:e.capabilities.includes('vision'),image_capable:e.capabilities.includes('image'),voice_capable:e.capabilities.includes('voice'),video_capable:e.capabilities.includes('video'),bridge_clients:e.bridge_client?[e.bridge_client]:[],bridge_route:e.bridge_route||'',catalog_origin:'platform',
    compaction:e.compaction||null,default_effort:e.effort||'',backups:e.backups||[],auto_resume_on_usage_reset:!!e.auto_resume_on_usage_reset,
    administrators_only:!!e.administrators_only,health:healthView[e.id]||null}));}
  // The catalog entries the server stores, one per row.
  const entries=list=>Object.fromEntries(list.map(row=>[row.entry_id,{id:row.entry_id,display_name:row.display_name||row.model,upstream_model:row.model,transport:row.provider,
    capabilities:[...(row.decision_capable?['decision']:[]),...(row.text_capable?['text']:[]),...(row.vision_capable?['vision']:[]),...(row.image_capable?['image']:[]),...(row.voice_capable?['voice']:[]),...(row.video_capable?['video']:[])],
    ...(bridge(row)?{bridge_client:row.bridge_clients?.[0],...(row.bridge_route?{bridge_route:row.bridge_route}:{})}:{}),
    // Context limits and effort every agent that adds the model starts from; its ceiling is the agents' limit.
    ...(row.compaction&&Object.keys(row.compaction).length?{compaction:row.compaction}:{}),...(row.default_effort?{effort:row.default_effort}:{}),
    // Catalog backups tried before an agent's aliases, and a bridge model's usage-limit resume.
    ...(row.backups?.length?{backups:[...row.backups]}:{}),...(bridge(row)&&row.auto_resume_on_usage_reset?{auto_resume_on_usage_reset:true}:{}),
    ...(row.administrators_only&&row.provider!=='local'?{administrators_only:true}:{})}]));
  function setRoster(data) {
    roster=data.roster||{revision:0,draft:{},published_revision:null};
    published=(roster.history||[]).find(h=>h.revision===roster.published_revision)?.entries||{};
    // Published models whose new key waits for Save (ids only; keys never reach the page).
    pendingKeys=data.pending_keys||[];
    healthView=data.health||{};limitViews=data.models||{};rowCompaction.refresh();
    staged=rows(roster.draft);
  }
  // Drops a published model's pending key; the published key stays.
  async function dropKey(id) {
    const saved=await request(path+'/entries/'+encodeURIComponent(id)+'/credential/pending','DELETE',{expected_revision:roster.revision});
    if(saved.revision)roster.revision=saved.revision;
    pendingKeys=pendingKeys.filter(entry=>entry!==id);paint();
  }
  // Draft writes run one at a time, each over the revision the one before returned. Metadata
  // first; every key write uses the newly returned fence. Keys never enter history, and a bridge
  // row has no key: it runs on the catalog's own bridge link.
  let queue=Promise.resolve();
  const queued=work=>{const result=queue.then(work,work);queue=result.catch(()=>{});return result;};
  async function putDraft(next,keyRows=[]) {
    const response=await request(path,'PUT',{expected_revision:roster.revision,entries:next});
    const saved=response.roster;
    roster={...roster,...saved,draft:saved.draft||next};
    limitViews=response.models||limitViews;rowCompaction.refresh();
    for(const row of keyRows){
      const key=await request(path+'/entries/'+encodeURIComponent(row.entry_id)+'/credential','PUT',{expected_revision:roster.revision,api_key:row.api_key});
      roster.revision=key.revision;row.api_key='';
    }
    if(keyRows.length)pendingKeys=(await request(path)).pending_keys||[];
    staged=rows(roster.draft);paint();
  }
  const FIELD_NAMES={display_name:'name',upstream_model:'model ID',transport:'provider',capabilities:'capabilities',bridge_client:'computer',bridge_route:'route',compaction:'context limits',effort:'default effort',backups:'backups',auto_resume_on_usage_reset:'resume after usage limit',administrators_only:'administrators only'};
  const same=(a,b)=>JSON.stringify(a??null)===JSON.stringify(b??null);
  const label=e=>e.display_name||e.upstream_model;
  /** Each change from the published catalog, with an undo that writes the draft without it. */
  function changes() {
    const now=entries(staged),before=entries(rows(published)),list=[];
    const undo=change=>()=>queued(async()=>{const next=entries(staged);change(next);await putDraft(next);await table?.reload();});
    for(const id of Object.keys(now))if(!before[id])list.push({label:'Added '+label(now[id]),undo:undo(n=>{delete n[id];})});
    for(const id of Object.keys(before))if(!now[id])list.push({label:'Removed '+label(before[id]),undo:undo(n=>{n[id]=before[id];})});
    for(const id of Object.keys(now))if(before[id]&&!same(now[id],before[id])) {
      const fields=Object.keys(FIELD_NAMES).filter(k=>!same(now[id][k],before[id][k])).map(k=>FIELD_NAMES[k]);
      list.push({label:label(before[id])+': changed '+(fields.join(', ')||'settings'),undo:undo(n=>{n[id]=before[id];})});
    }
    for(const id of pendingKeys)list.push({label:'API key replaced for '+label(now[id]||before[id]||{display_name:id}),undo:()=>queued(()=>dropKey(id))});
    return list;
  }
  function paint() {if(live())pill?.set({changes:changes(),problems:[]});tint();}
  // Tints each model row the draft adds or changes, or that has a pending key; repainted after
  // every change and table redraw.
  function tint() {
    if(!live())return;
    const now=entries(staged),before=entries(rows(published));
    const ids=new Set([...Object.keys(now).filter(id=>!same(now[id],before[id])),...pendingKeys]);
    for(const wrap of host.querySelectorAll('#ac-model-host [data-entry-id]'))_markDrafted(wrap.querySelector(':scope > .ac-saved-row'),ids.has(wrap.dataset.entryId),{fit:false});
  }
  let providerFiles=null;
  // Read the catalog's health again after Check now/Clear and rebuild the staged rows from the
  // current draft so the table's reload shows the new state.
  async function refreshHealth() {
    const data=await request(path);
    healthView=data.health||{};limitViews=data.models||limitViews;rowCompaction.refresh();
    staged=rows(roster.draft);paint();
  }
  const adapter={
    loadConfig:async()=>({provider:'deepseek',roster:structuredClone(staged),role_assignments:{}}),
    checkModelHealth:async entryId=>{
      const result=await request('/models/health/check','POST',{entry_id:entryId,catalog:true});
      await refreshHealth();return result;
    },
    clearModelHealth:async entryId=>{
      const result=await request('/models/health/clear','POST',{entry_id:entryId,catalog:true});
      await refreshHealth();return result;
    },
    // The model table's health poll reads the catalog again without reloading the table.
    refreshHealth:async()=>{await refreshHealth();return {roster:structuredClone(staged)};},
    // Provider files on the server name the platform providers; the subscription is per-account only.
    loadPresets:async()=>{
      const {providers:files}=await request('/models/providers');
      providers=Object.fromEntries(files.filter(f=>f.provider!=='openai_subscription').map(f=>[f.provider,{name:f.name,base_url:f.base_url,validated:f.validated,
        efforts:f.efforts||[],default_effort:f.default_effort||'',models:f.models||[]}]));
      return providers;
    },
    saveRoster:async({providers:next})=>{
      if(!live())throw Error('Catalog is not editable');
      for(const row of next){
        if(!providers[row.provider])throw Error('Unsupported platform provider');
        if(!row.entry_id&&providers[row.provider].validated===false)throw Error(providers[row.provider].name+' is not yet validated');
        if(typeof row.model!=='string'||row.model.length<1||row.model.length>200||!/^[!-~]+$/.test(row.model))throw Error('Invalid upstream model ID');
        if(row.reference_cost_input!=null||row.reference_cost_output!=null)throw Error(MISSING+': pricing');
        row.entry_id||='model_'+crypto.randomUUID().replaceAll('-','');
      }
      await queued(()=>putDraft(entries(next),next.filter(row=>row.api_key&&!bridge(row))));return{providers:next};
    },
    // Local models come from the server's relay, each marked with whether it answers now.
    fetchModels:async({provider,api_key})=>provider==='local'
      ?{models:(await request(path+'/local-models')).models.map(m=>({id:m.id,name:m.name+(m.up?'':' (not answering)'),decision_capable:m.capabilities.includes('decision'),text_capable:m.capabilities.includes('text')}))}
      :request('/models/discovery','POST',{provider,api_key}),
    // Context, output maximum and token estimate come from the live provider file row, as on an
    // agent's Model page.
    fetchModelInfo:async(model,provider)=>{
      providerFiles||=request('/models/providers').then(r=>r.providers).catch(error=>{providerFiles=null;throw error;});
      const m=(await providerFiles).find(f=>f.provider===provider)?.models?.find(row=>row.id===model);
      return m?{...(m.context?{context:m.context}:{}),...(m.max_output?{max_output:m.max_output}:{}),
        ...(m.characters_per_token?{characters_per_token:m.characters_per_token}:{})}:{};
    },
    fetchModelUsage:batchedUsage(query=>request('/admin/usage/models/totals?'+query)),
    saveDefaultEntryId:async()=>{throw Error('Defaults belong to user accounts, not app publication');},
    subscriptionRequest:unavailable,
    // The catalog's own paired computers: never a user's own computers.
    bridgeClients:()=>request('/models/bridge/clients?scope=catalog'),
    pairBridge:()=>request('/models/bridge/pairing?scope=catalog','POST'),
    revokeBridgeClient:clientId=>request('/models/bridge/clients/'+encodeURIComponent(clientId)+'?scope=catalog','DELETE'),
  };
  function markPending() {
    for(const element of host.querySelectorAll('.ac-model-meta-defaultline,.ac-saved-credentials .list-title')) {
      if(element.querySelector('.v3-contract-pending'))continue;const label=document.createElement('span');label.className='v3-contract-pending';label.textContent=MISSING;element.append(label);
    }
    for(const control of host.querySelectorAll('.ac-model-meta-defaultline input'))control.disabled=true;
  }
  const extras=q('#ac-model-adv-extras');extras.classList.remove('ac-kv-hidden');
  for(const control of extras.querySelectorAll('input,select,button')) {
    control.disabled=true;const label=document.createElement('span');label.className='v3-contract-pending';label.textContent=MISSING;control.after(label);
  }
  analytics=initModelAnalytics(q('#ac-model-analytics'),{fetchFn:usageFetch('/admin/usage/models'),apiPath:p=>p,scope:'global',modelsOnly:true,description:'Usage of the catalog models across all users.',costNote:'Costs here are an estimate from what the providers report. What owners are charged comes from the billing service.',
    onHistoryCleared:model=>{table?.reload();showNotification({key:'usage-reset',title:'Usage history cleared for '+model,message:'Earlier usage is hidden from the all-users graph and totals.',actions:[{label:'Undo',kind:'approve',run:async()=>{
      await request('/admin/usage/models/undo','POST');await Promise.all([table?.reload(),analytics.reload()]);
    }}]});}});
  const nameOf=id=>{const row=staged.find(r=>r.entry_id===id),old=published[id];return row?row.display_name||row.model:old?label(old):id;};
  const billing=createCatalogBilling(q('#ac-model-billing'),{request,nameOf});
  async function load() {
    const generation=++loadGeneration;table?.destroy();table=null;
    status.textContent='Loading…';
    const data=await request(path);
    if(!live()||generation!==loadGeneration)return;
    setRoster(data);status.textContent='';
    table=mountModelTable(q('#ac-model-host'),{adapter,draftSaves:true,catalogOnly:true,inlineCatalogAdd:true,manualModelEntry:true,usageScope:'global',fetchFn:unavailable,
      onRoster:r=>analytics?.setModelLabels(r),onModelFocus:m=>analytics?.setModelFocus(m),advancedExtra:body=>body.append(extras),
      rowDetailExtra:(body,row,save)=>{billing.mount(body,row,save);rowCompaction.mount(body,row,save);}});
    markPending();paint();void billing.load();
  }
  // Save publishes the draft; Reset writes the published catalog back as the draft.
  pill=mountSavePill(q('.ac-category-body'),{leavePrompt:'The model catalog has unsaved changes. They stay as a draft. Leave the page?',
    onSave:()=>queued(async()=>{
      await request(path+'/publish','POST',{expected_revision:roster.revision});setRoster(await request(path));paint();
      showNotification({key:'catalog-published',title:'Model catalog saved',message:'The changes apply from the next model call of each agent.'});
    }),
    onReset:()=>queued(async()=>{for(const id of [...pendingKeys])await dropKey(id);await putDraft(entries(rows(published)));await table?.reload();})});
  observer=new MutationObserver(()=>{markPending();tint();});observer.observe(q('#ac-model-host'),{subtree:true,childList:true});
  const dispose=()=>{if(disposed)return;disposed=true;++loadGeneration;controller.abort();observer?.disconnect();pill?.destroy();table?.destroy();analytics?.destroy?.();billing.destroy();staged=[];host.replaceChildren();};
  try{await load();}catch(e){error(e);}
  return dispose;
}
