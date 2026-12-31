 'use strict';
// V3 boundary for the actual reference renderer. No v2 network fallback is allowed.
import { brand } from '../../shared-assets/brand/brand.js';
import { CUSTOM, customPart, providerPresets as presetsOf, requireAddress, requireUsable } from './provider-presets.js';
export const MISSING = 'Unavailable in v3';
const reject = detail => { throw Error(MISSING + ': ' + detail); };
const response = (data,status=200) => new Response(JSON.stringify(data),{status,headers:{'Content-Type':'application/json'}});
// Descriptive subscription fallback matches discovery, without editing shared catalog grants.
export function catalogCapabilityFlags(capabilities=[],transport) {
  const caps=new Set(capabilities);
  const legacySubscription=transport==='openai_subscription' && caps.size===1 && caps.has('text');
  return {
    decision_capable:caps.has('decision'),
    text_capable:caps.has('text'),
    vision_capable:caps.has('vision') || legacySubscription,
    image_capable:caps.has('image'),
    voice_capable:caps.has('voice'),
    video_capable:caps.has('video'),
  };
}

// The reference chart and table request v2 usage paths; serve them from v3 usage routes.
export function usageFetch(base) {
  const routes={'/admin/settings/model-usage-analytics':'/analytics','/admin/settings/model-usage':'/totals'};
  return async(path,options={})=>{
    const url=new URL(path,location.origin),route=routes[url.pathname],method=options.method||'GET';
    if(!route)return response({detail:MISSING},501);
    const headers={};
    if(method!=='GET')headers['x-csrf-token']=(await (await fetch('/api/v3/auth/me',{credentials:'same-origin',cache:'no-store'})).json()).csrf_token;
    return fetch('/api/v3'+base+route+url.search,{method,headers,credentials:'same-origin',cache:'no-store'});
  };
}
// Model rows asked for in the same moment share one totals request (`items`), so a page
// load reads the usage history once per 30 rows instead of once per row. The rows travel
// in the address, so a request carries at most 30 (about 80 passes the proxy's address
// limit), and the requests go one after another. fetchBatch(query) returns
// {results:[...]} in item order; a failed batch gives its waiting rows null.
export function batchedUsage(fetchBatch,extra={}){
  let waiting=null,queue=Promise.resolve();
  const flush=batch=>{
    for(let i=0;i<batch.length;i+=30){
      const part=batch.slice(i,i+30);
      const items=part.map(({args})=>({entry_id:args.entry_id||'',model:args.model||'',include_unassigned:!!args.include_unassigned}));
      queue=queue.then(()=>fetchBatch(new URLSearchParams({items:JSON.stringify(items),...extra}))
        .then(r=>part.forEach((row,j)=>row.resolve(r?.results?.[j]??null)),()=>part.forEach(row=>row.resolve(null))));
    }
  };
  return args=>new Promise(resolve=>{
    if(!waiting){waiting=[];setTimeout(()=>{const batch=waiting;waiting=null;flush(batch);},0);}
    waiting.push({args,resolve});
  });
}

// The agent Model page edits a shared draft (models, roles, backups, mode models, efforts,
// compaction and the details of the owner's own models); Publish applies it. New catalog records
// save at once so the draft can name them; a key for a published model waits in the draft as a
// pending key (sealed on the server) until Publish. onDraft(view) gets every new draft view.
export function createModelAdapter(request, agentId, onAssignment, {onDraft, onConflict}={}) {
  let data, catalog, account, draftView=null, destroyed=false;
  // Provider names, models and effort scales come from the server's provider files
  // (config/models/providers/*.json), read once per page mount.
  let providerPresets=null;
  async function presets(){
    if(!providerPresets){
      providerPresets=presetsOf((await request('/models/providers')).providers);
    }
    return providerPresets;
  }
  // A provider file's models stand in until a key or connection returns the live list.
  const previewModels=async provider=>((await presets())[provider]?.models||[]).map(m=>({id:m.id,name:m.name||m.id,
    text_capable:true,vision_capable:(m.input||[]).includes('image'),...(m.context?{context:m.context}:{}),...(m.max_output?{max_output:m.max_output}:{})}));
  async function accountChoices(){account=await request('/models/me/catalog');return account;}
  async function adopt(source,alias){
    const saved=await request('/models/agents/'+encodeURIComponent(agentId)+'/adoptions','POST',{
      client_request_id:crypto.randomUUID(),expected_roster_revision:catalog.agent_models?.[agentId]?.revision||0,source,alias});
    await readCatalog();return saved.entry_id;
  }
  // The final prices of catalog models for owners, by the id a list shows; null while billing has none
  // to give. A slow answer holds the lists back for a moment at most.
  let rates=null;
  const catalogRates=()=>rates??=Promise.race([
    request('/billing').then(billing=>billing.connected?request('/billing/rates'):null).then(answer=>answer&&new Map(answer.rates.map(rate=>['platform:'+rate.entry_id,rate]))),
    new Promise(done=>setTimeout(done,4000,null))]).catch(()=>null);
  const statuses=new Map();
  let queue=Promise.resolve();
  // Draft writes run one at a time, each over the revision the one before returned.
  const queued=work=>{const result=queue.then(work,work);queue=result.catch(()=>{});return result;};
  const drafts=new Map();
  const scope='/models/catalog?agent_id='+encodeURIComponent(agentId);
  const vault='/models/agents/'+encodeURIComponent(agentId)+'/credentials';
  const draftPath='/models/agents/'+encodeURIComponent(agentId)+'/model-draft';
  async function readCatalog(){
    if(!agentId) throw Error('Select an authorized agent first');
    data=await request(scope);catalog=data.catalog;return data;
  }
  function setDraft(view){draftView=view;if(!destroyed)onDraft?.(view);return view;}
  // Managers see the draft (the live setup when none is stored); others see the live roster.
  async function read(){
    await readCatalog();
    if(data.can_manage)setDraft(await request(draftPath));
    return data;
  }
  const roster=()=>draftView?.draft?.roster||catalog.agent_models?.[agentId];
  // Saves the whole draft over the revision last seen. When another manager saved first (409)
  // the page reloads their draft before the error is shown.
  async function putDraft(next){
    try{return setDraft(await request(draftPath,'PUT',{revision:draftView.revision,draft:next}));}
    catch(error){if(error.status===409){await read().catch(()=>{});onConflict?.();}throw error;}
  }
  // An entry as this page shows it: the draft's details over the catalog record.
  const shown=id=>{const e=catalog.entries[id];const d=draftView?.draft?.entries?.[id];return e&&d?{...e,...d,bridge_clients:d.bridge_clients||[],bridge_route:d.bridge_route,auto_resume_on_usage_reset:!!d.auto_resume_on_usage_reset}:e;};
  const rows=()=> (roster()?.entry_ids||[]).map(shown).filter(Boolean).map(e=>{
    const c=catalog.connections[e.connection_id];
    return {entry_id:e.id,connection_id:c.id,catalog_source_id:data.adoptions?.[e.id]?.source_id||(catalog.platform_sources?.[e.id]?'':'byo:'+e.id),provider:c.transport,model:e.upstream_model,display_name:data.adoptions?.[e.id]?.alias||e.display_name,
      base_url:c.transport==='deepseek'?'https://api.deepseek.com':'codex://chatgpt',...(data.custom||{})[c.id],api_key:'',
      ...catalogCapabilityFlags(e.capabilities,c.transport),
      default_effort:roster()?.efforts?.[e.id]||'',
      // The Model Catalog's effort for a catalog model, used when this agent sets none.
      catalog_effort:draftView?.models?.[e.id]?.catalog_effort||'',
      aliases:roster()?.aliases?.[e.id]||[],
      compaction:roster()?.compaction?.[e.id]||null,
      bridge_clients:e.bridge_clients||[],bridge_route:e.bridge_route||'',
      auto_resume_on_usage_reset:!!e.auto_resume_on_usage_reset,
      credential_configured:!!statuses.get(c.id)?.connected,
      credential_email:c.owner_id===data.caller_id ? (statuses.get(c.id)?.account_email||'') : '',
      catalog_origin:catalog.platform_sources?.[e.id]?'platform':'byo',
      // The caller's own saved model (My Models), which the row's More menu may delete.
      own_entry:e.owner_id===data.caller_id&&!catalog.platform_sources?.[e.id],
      // Why the owner cannot use this catalog model now, in the server's words; empty when they can, and for
      // one that is for administrators only: nothing they could buy opens it, and `health` says so.
      locked:catalog.platform_sources?.[e.id]&&!(data.available_entries||[]).includes(e.id)&&data.health?.[e.id]?.reason!=='administrators_only'?data.catalog_label||'':'',
      // A catalog model's name in the Model Catalog, shown as its Model name.
      catalog_name:catalog.platform_sources?.[e.id]?(catalog.platform_sources[e.id].entry?.display_name||e.display_name):'',
      health:data.health?.[e.id]||null};
  });
  async function save({providers,role_assignments={}}){
    if(destroyed)throw Error('Models page closed');
    if(!data.can_manage)throw Error('Agent model management is read-only');
    // Adopting a pick grants this agent the model and adds it, unassigned, to the live roster.
    // A draft that was current before then is rebased onto that new live revision below.
    const ownDraft=draftView.revision>0&&!draftView.stale;
    let adopted=false;
    for(const p of providers)if(p.api_key)requireAddress(p);
    for(const p of providers){
      // A fresh pick from either list is adopted first, even when the server already offers it in
      // this agent's catalog (published local models are offered to every agent unadopted).
      if(p.provider==='webagent_catalog'||p.provider==='my_models'){
        const choices=await accountChoices();const choice=((p.provider==='my_models'?choices.entries:choices.available_platform_models)||[]).find(c=>c.id===p.entry_id);
        if(!choice)throw Error('Model choice is no longer available');
        const alias=p.display_name||choices.aliases?.[choice.id]||choice.display_name;
        p.entry_id=await adopt({origin:choice.origin,entry_id:choice.id},alias);adopted=true;
        const entry=catalog.entries[p.entry_id];p.provider=catalog.connections[entry.connection_id].transport;p.model=entry.upstream_model;p.display_name=alias;
        p.catalog_origin=choice.origin;p.api_key='';
      } else if(data.adoptions?.[p.entry_id]&&p.display_name!==data.adoptions[p.entry_id].alias){
        const previous=data.adoptions[p.entry_id];
        await adopt({origin:previous.origin,entry_id:previous.source_id},p.display_name||p.model);adopted=true;
      }
    }
    const next=structuredClone(catalog);
    const rowIds=[],efforts={},details={},known={...await presets(),custom:CUSTOM};
    for(const p of providers){
      if(p.reference_cost_input!=null || p.reference_cost_output!=null)reject('reference pricing');
      if(!Object.hasOwn(known,p.provider))reject('provider transport');
      let e=next.entries[p.entry_id];
      if(!e){
        requireUsable(known[p.provider]);
        const id=p.entry_id||'model-'+crypto.randomUUID(); const connectionId=p.connection_id||drafts.get(id)||'connection-'+crypto.randomUUID();
        if(p.connection_id){
          const connection=next.connections[connectionId];
          if(!connection||connection.owner_id!==data.caller_id||connection.transport!==p.provider||!connection.allowed_agents.includes(agentId)||connection.revoked)throw Error('Subscription connection is unavailable');
        }
        next.connections[connectionId]??={id:connectionId,owner_id:data.caller_id,transport:p.provider,credential_ref:'provider_credential:'+crypto.randomUUID(),allowed_agents:[agentId],revision:1,revoked:false};
        e=next.entries[id]={id,owner_id:data.caller_id,connection_id:connectionId,upstream_model:p.model,display_name:p.display_name||p.model,capabilities:[['decision',!!p.decision_capable],['text',p.text_capable!==false],['vision',p.vision_capable],['image',p.image_capable],['voice',p.voice_capable],['video',p.video_capable]].filter(([,enabled])=>enabled).map(([name])=>name),allowed_agents:[agentId],revision:1};
        if(p.bridge_clients?.length)e.bridge_clients=[...p.bridge_clients];
        if(p.bridge_route)e.bridge_route=p.bridge_route;
        // Hydrate reference row identity only after the catalog write succeeds below.
      }else if(data.adoptions?.[e.id]||next.platform_sources?.[e.id]){
        if(p.api_key)throw Error('Adopted credentials cannot be replaced through the roster');
      }else if(e.owner_id===data.caller_id){
        // Name, capabilities and the bridge computer and route are draft details, applied to
        // the shared entry at Publish; only what differs from the entry is kept.
        const detail={display_name:p.display_name||e.upstream_model,
          capabilities:[['decision',!!p.decision_capable],['text',p.text_capable!==false],['vision',p.vision_capable],['image',p.image_capable],['voice',p.voice_capable],['video',p.video_capable]].filter(([,enabled])=>enabled).map(([name])=>name).sort(),
          ...(p.bridge_clients?.length?{bridge_clients:[...p.bridge_clients]}:{}),...(p.bridge_route?{bridge_route:p.bridge_route}:{}),
          ...(p.auto_resume_on_usage_reset&&p.provider?.endsWith('_bridge')?{auto_resume_on_usage_reset:true}:{})};
        const current={display_name:e.display_name,capabilities:[...e.capabilities].sort(),
          ...(e.bridge_clients?.length?{bridge_clients:e.bridge_clients}:{}),...(e.bridge_route?{bridge_route:e.bridge_route}:{}),
          ...(e.auto_resume_on_usage_reset?{auto_resume_on_usage_reset:true}:{})};
        if(JSON.stringify(detail)!==JSON.stringify(current))details[e.id]=detail;
      }else if(p.display_name!==e.display_name)throw Error('Only the model owner can rename this connection');
      rowIds.push(e.id);
      if(p.default_effort)efforts[e.id]=p.default_effort;
      if(p.api_key && (p.provider==='openai_subscription' || !/^[!-~]{8,512}$/.test(p.api_key)))throw Error('Invalid API key');
      if(p.api_key && next.connections[e.connection_id].owner_id!==data.caller_id)throw Error('Connection credentials are owner-only');
      if(!/^[!-~]{1,200}$/.test(p.model))throw Error('Invalid upstream model ID');
    }
    // Catalog records save at once; the live roster goes back unchanged. Keep records when a row
    // is removed; roster removal must not revoke a shared credential.
    if(JSON.stringify(next)!==JSON.stringify(catalog)){const saved=await request(scope,'PUT',next);data=saved;catalog=saved.catalog;}
    const draft=structuredClone(draftView.draft),cfg=draft.roster;
    cfg.entry_ids=rowIds;
    cfg.efforts=efforts;
    // Each saved model's ordered aliases: other roster models, never itself.
    const aliases={};
    for(const p of providers){
      const list=(p.aliases||[]).filter(id=>id!==p.entry_id&&rowIds.includes(id));
      if(p.entry_id&&list.length)aliases[p.entry_id]=list;
    }
    if(Object.keys(aliases).length)cfg.aliases=aliases;else delete cfg.aliases;
    // The table sets only the Modes, System and Decision defaults; the Compaction and System
    // pickers below it keep their own slots, dropped with their model (an empty entry is "none"). Mode models are pruned by
    // the server. The Decision default is optional, so unmarking it removes it.
    const DEFAULTS=['standard','system_default','decision_default'];
    const roles=Object.fromEntries(Object.entries(cfg.roles||{}).filter(([role,a])=>!DEFAULTS.includes(role)&&(a.entry_id===''||rowIds.includes(a.entry_id))));
    for(const role of DEFAULTS){
      const id=role_assignments[role];
      if(!id)continue;
      if(!cfg.entry_ids.includes(id))throw Error('Role is outside this agent roster');
      roles[role]=cfg.roles?.[role]?.entry_id===id?cfg.roles[role]:{entry_id:id};
    }
    cfg.roles=roles;
    // Each model's own compaction limits (blank fields use the defaults the page shows).
    const compaction={};
    providers.forEach((p,i)=>{if(p.compaction&&Object.keys(p.compaction).length)compaction[rowIds[i]]=p.compaction;});
    cfg.compaction=compaction;
    if(Object.keys(details).length)draft.entries=details;else delete draft.entries;
    if(adopted&&ownDraft)setDraft(await request(draftPath+'/discard','POST',{revision:draftView.revision}));
    await putDraft(draft);
    providers.forEach((p,i)=>{p.entry_id=rowIds[i];p.connection_id=catalog.entries[p.entry_id]?.connection_id||'';p.catalog_source_id=data.adoptions?.[p.entry_id]?.source_id||p.catalog_source_id||'';});
    await onAssignment?.(agentId,cfg);
    for(const p of providers){
      if(p.api_key){
        const e=catalog.entries[p.entry_id];const c=catalog.connections[e.connection_id];
        if(c.owner_id!==data.caller_id)throw Error('Connection credentials are owner-only');
        // A published model's new key waits for Publish; any other key is used at once.
        if(draftView.published?.roster?.entry_ids?.includes(e.id))setDraft(await request(draftPath+'/keys/'+encodeURIComponent(c.id),'PUT',{revision:draftView.revision,api_key:p.api_key,...customPart(p)}));
        else await request('/models/connections/'+encodeURIComponent(c.id)+'/api-key','PUT',{api_key:p.api_key,...customPart(p)});
        p.api_key='';
      }
    }
    // Credential writes advance revisions separately; refresh before the next catalog write.
    await readCatalog();return {providers};
  }
  const adapter={
    loadConfig:async()=>{await read();await Promise.all((roster()?.entry_ids||[]).map(async id=>{const c=catalog.connections[catalog.entries[id]?.connection_id];if(c)try{statuses.set(c.id,await request('/models/connections/'+encodeURIComponent(c.id)+'?agent_id='+encodeURIComponent(agentId)));}catch{statuses.delete(c.id);}}));return {provider:'webagent_catalog',roster:rows(),role_assignments:Object.fromEntries(Object.entries(roster()?.roles||{}).map(([r,a])=>[r,a.entry_id]))};},
    // Owner-only: removes a saved model from My Models and every agent using it.
    deleteMyModel:id=>request('/models/me/catalog/entries/'+encodeURIComponent(id),'DELETE'),
    // The model table's health poll reads fresh health without changing the catalog or draft.
    refreshHealth:async()=>{const fresh=await request(scope);return Object.entries(fresh?.health||{}).map(([entry_id,health])=>({entry_id,health}));},
    checkModelHealth:id=>request('/models/health/check','POST',{entry_id:id,agent_id:agentId}),
    clearModelHealth:id=>request('/models/health/clear','POST',{entry_id:id,agent_id:agentId}),
    saveRoster:payload=>queued(()=>save(payload)),
    loadPresets:async()=>({webagent_catalog:{name:`${brand.name} Catalog`,base_url:''},my_models:{name:'My Models',base_url:''},...await presets()}),
    fetchModels:async({provider,api_key,entry_id,...address})=>{
      if(provider==='openai_subscription'){
        const connectionId=catalog.entries[entry_id]?.connection_id||drafts.get(entry_id);
        if(!connectionId)return {models:await previewModels(provider),preview:true};
        try{return await request('/models/connections/'+encodeURIComponent(connectionId)+'/models?agent_id='+encodeURIComponent(agentId),'POST',{});}
        catch(error){
          if(error.status===428)return {models:await previewModels(provider),preview:true};
          return {models:[],error:error.message||'Subscription model catalog unavailable'};
        }
      }
      // Provider-file preview; a supplied key always uses live discovery.
      if(provider==='deepseek'&&!api_key?.trim())return {
        models:await previewModels(provider),
        preview:true,preview_message:'Current DeepSeek models. Enter an API key to confirm account access.',
      };
      if(provider!=='webagent_catalog'&&provider!=='my_models')return request('/models/discovery','POST',{provider,api_key,...customPart({provider,...address})});
      // WebAgent Catalog is the platform roster only; My Models is the account's saved BYO models.
      const own=provider==='my_models';
      const [choices,prices]=await Promise.all([accountChoices(),own?null:catalogRates()]);
      const locked=own?[]:(choices.locked_platform_models||[]).map(c=>({...c,locked:choices.locked_label}));
      return {models:[...(own?choices.entries:choices.available_platform_models)||[],...locked].map(c=>({
        id:c.id,display_name:choices.aliases?.[c.id]||c.display_name,name:choices.aliases?.[c.id]||c.display_name,catalog_name:c.display_name,
        ...catalogCapabilityFlags(c.capabilities,c.transport),origin:c.origin,catalog_origin:c.origin,locked:c.locked||'',rate:prices?.get(c.id)||null}))};
    },
    // Context, output maximum and token estimate come only from the live provider file row.
    fetchModelInfo:async(model,provider)=>{
      const m=(await presets())[provider]?.models.find(row=>row.id===model);
      return m?{...(m.context?{context:m.context}:{}),...(m.max_output?{max_output:m.max_output}:{}),
        ...(m.characters_per_token?{characters_per_token:m.characters_per_token}:{})}:{};
    },
    testProvider:input=>request('/models/providers/test','POST',input),
    // A catalog model's final price; its owner's plan or credit pays it.
    fetchCatalogRate:async id=>(await catalogRates())?.get(id)||null,
    fetchModelUsage:batchedUsage(query=>request('/usage/models/totals?'+query),{agent_id:agentId}),
    saveDefaultEntryId:async(id)=>{
      const choices=await accountChoices();let sourceId=id;
      if(id&&catalog.entries[id])sourceId=data.adoptions?.[id]?.source_id||(catalog.platform_sources?.[id]?id:'byo:'+id);
      if(sourceId?.startsWith('platform:')&&!choices.selected_platform_ids.includes(sourceId)){
        account=await request('/models/me/catalog','PUT',{revision:choices.revision,selected_platform_ids:[...choices.selected_platform_ids,sourceId],aliases:choices.aliases,default_entry_id:choices.default_entry_id});
      }
      account=await request('/models/me/catalog/default','PUT',{expected_revision:account.revision,default_entry_id:sourceId||null});return account;
    },
    // Named API keys live in this agent's vault; values come back only to their owner.
    listCredentials:()=>request(vault),
    // Bridge models: the caller's own paired computers (one link per user), so pairing or
    // removing one here is the same list Account > My models shows.
    bridgeClients:()=>request('/models/bridge/clients'),
    pairBridge:()=>request('/models/bridge/pairing','POST'),
    revokeBridgeClient:id=>request('/models/bridge/clients/'+encodeURIComponent(id),'DELETE'),
    loadCredential:label=>request(vault+'/load','POST',{label}),
    saveCredential:input=>request(vault,'PUT',input),
    deleteCredential:label=>request(vault,'DELETE',{label}),
    resetSubscriptionCredentials:async()=>{
      if(destroyed)throw Error('Models page closed');
      const result=await request('/models/connections/subscription/reset?agent_id='+encodeURIComponent(agentId),'POST');
      for(const id of result.connection_ids||[])statuses.set(id,{connected:false});
      await read();
      return result.connection_ids||[];
    },
    subscriptionRequest:async(path,options={})=>{
      // The reference control keeps its V2 paths; only this bridge reaches V3.
      if(destroyed)throw Error('Models page closed');
      const url=new URL(path,location.origin);const entryId=url.searchParams.get('entry_id');
      if(url.pathname.endsWith('/model-credentials/validate')){
        // A key validates when the provider accepts it for model discovery.
        const {provider,api_key,...own}=JSON.parse(options.body||'{}');
        try{await request('/models/discovery','POST',{provider,api_key,...customPart({provider,...own})});return response({validated:true});}
        catch(error){return response({detail:error.message||'Credential validation failed'},400);}
      }
      if(url.pathname.endsWith('/login/start')){
        if(!data.can_manage)throw Error('Read-only agent');
        const pending=await request('/models/connections/authorization/pending?agent_id='+encodeURIComponent(agentId));
        if(pending.pending){
          const id=Object.values(catalog.entries).find(e=>e.connection_id===pending.connection_id)?.id
            || 'model-'+pending.connection_id;
          drafts.set(id,pending.connection_id);
          return response({...pending,entry_id:id});
        }
        let connectionId=entryId&&(catalog.entries[entryId]?.connection_id||drafts.get(entryId));
        let id=entryId;
        if(!connectionId){
          id='model-'+crypto.randomUUID();connectionId='connection-'+crypto.randomUUID();
          const next=structuredClone(catalog);
          next.connections[connectionId]={id:connectionId,owner_id:data.caller_id,transport:'openai_subscription',credential_ref:'provider_credential:'+crypto.randomUUID(),allowed_agents:[agentId],revision:1,revoked:false};
          const saved=await request(scope,'PUT',next);data=saved;catalog=saved.catalog;drafts.set(id,connectionId);
        }
        if(catalog.connections[connectionId]?.owner_id!==data.caller_id)throw Error('Connection authorization is owner-only');
        const auth=await request('/models/connections/'+encodeURIComponent(connectionId)+'/authorization','POST');await read();
        return response({...auth,entry_id:id});
      }
      if(url.pathname.endsWith('/login/reset')){
        const connectionId=catalog.entries[entryId]?.connection_id||drafts.get(entryId);
        if(!connectionId)return response({reset:true});
        const result=await request('/models/connections/'+encodeURIComponent(connectionId)+'/authorization/reset','POST');
        return response(result);
      }
      if(url.pathname.endsWith('/auth/status')){
        const connectionId=catalog.entries[entryId]?.connection_id||drafts.get(entryId);
        if(!connectionId)return response({chatgpt_authorized:false});
        const state=await request('/models/connections/'+encodeURIComponent(connectionId)+'?agent_id='+encodeURIComponent(agentId));
        return response({chatgpt_authorized:state.connected,account:{email:state.account_email||''},authorization:state.authorization});
      }
      return response({detail:MISSING+': '+url.pathname},501);
    }
  };
  // Whole-draft saves, Publish and Discard.
  const draftActions={
    view:()=>draftView,
    reload:()=>queued(read),
    // The save pill's per-change undo writes the whole draft back with one piece restored.
    save:next=>queued(()=>putDraft(next)),
    // The roster the page shows (the draft's for managers, else the live one) and an entry's
    // capabilities with drafted details applied, for the Modes, Compaction and System pickers.
    roster:()=>roster(),
    capabilities:id=>shown(id)?.capabilities||[],
    modelName:id=>data.adoptions?.[id]?.alias||shown(id)?.display_name||id,
    // The catalog record behind a drafted entry: its published details and the agents using it.
    entry:id=>catalog.entries[id],
    // Drops a pending key: its sealed secret is deleted and the published key stays.
    dropKey:connectionId=>queued(async()=>setDraft(await request(draftPath+'/keys/'+encodeURIComponent(connectionId),'DELETE',{revision:draftView.revision}))),
    publish:()=>queued(async()=>{const view=setDraft(await request(draftPath+'/publish','POST',{revision:draftView.revision}));await readCatalog();return view;}),
    discard:()=>queued(async()=>{const view=setDraft(await request(draftPath+'/discard','POST',{revision:draftView.revision}));await readCatalog();return view;}),
  };
  return {adapter,draft:draftActions,ready:read,state:()=>data,destroy:()=>{destroyed=true;},blockedFetch:async()=>response({detail:MISSING},501)};
}
