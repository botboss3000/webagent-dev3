 'use strict';
import { mountModelTable } from '../../../components/models/model-table.js';
import { initModelAnalytics } from '../../../components/models/model-analytics.js';
import { createModelAdapter, usageFetch, usageQuery } from '../../../components/models/v3-adapter.js';
import { mountProviderUsage, entryModel } from '../../../components/models/provider-usage.js';
import { showNotification } from '../../../chat/core/chat-action-panel.js';
import { mountDraftShelf, draftedEntries } from './draft-shelf.js';
import { _markDrafted } from '../../../components/models/dom-utils.js';
import { mountCompactionCard, createRowCompaction } from './compaction.js';
import { modelSection, renderPickers, SYSTEM_SLOTS } from './pickers.js';

// Agent Models mount: usage and analytics, then the Models list (one marked Default), Modes,
// Compaction and System sections, and the save shelf, through the agent catalog adapter. Edits save to the shared model draft; Save publishes it.
export async function mountSelectionTable(host,{request,agentId,onAssignment}) {
  let shelf=null,card=null,rowCompaction=null,table=null,paintPickers=()=>{};
  const bridge=createModelAdapter(request,agentId,onAssignment,{
    onDraft:()=>{shelf?.update();rowCompaction?.refresh();card?.tint();tintRows();paintPickers();},
    // Another manager saved the draft first: show theirs.
    onConflict:()=>{card?.refresh();table?.reload();paintPickers();}});
  // BRIDGE-SHARING: an agent open to other people or visitors, or with the website widget on,
  // shows the bridge model warning more prominently. Reads a manager may make; refused ones count as not shared.
  // Tints each model row the draft changes; repainted after every draft change and table redraw.
  let tableHost=null;
  function tintRows(){
    if(!tableHost||!shelf)return;
    const ids=draftedEntries(bridge.draft.view());
    for(const wrap of tableHost.querySelectorAll('[data-entry-id]'))_markDrafted(wrap.querySelector(':scope > .ac-saved-row'),ids.has(wrap.dataset.entryId),{fit:false});
  }
  const id=encodeURIComponent(agentId);
  const sharing=Promise.allSettled([request('/models/agents/'+id+'/identity'),request('/agents/'+id+'/embed')]);
  await bridge.ready();
  const [identity,embed]=await sharing;
  const access=identity.value?.member_access||{};
  const sharedAgent=!!(access.visitor_access||access.app_login_members||embed.value?.config?.enabled);
  host.replaceChildren();
  const css=document.createElement('link');css.rel='stylesheet';css.href='/web/components/models/reference.css';
  const pendingCss=document.createElement('link');pendingCss.rel='stylesheet';pendingCss.href='/web/components/models/pending.css';
  const modelCss=document.createElement('link');modelCss.rel='stylesheet';modelCss.href='/web/pages/agent/model/model.css';
  const group=document.createElement('div');group.className='v3-reference-models';
  const shelfCss=document.createElement('link');shelfCss.rel='stylesheet';shelfCss.href='/web/components/save-shelf/save-shelf.css';
  const analyticsHost=document.createElement('div');analyticsHost.className='agent-model-analytics-host';
  const usageHost=document.createElement('div');usageHost.className='agent-provider-usage-host';
  const usageCss=document.createElement('link');usageCss.rel='stylesheet';usageCss.href='/web/components/models/provider-usage.css';
  const compactionHost=document.createElement('div');compactionHost.className='model-compaction-host';
  tableHost=document.createElement('div');tableHost.style.marginTop='8px';
  group.append(usageHost,analyticsHost);host.append(css,pendingCss,modelCss,shelfCss,usageCss,group);
  const modelsSection=modelSection(group,'Models','Exactly one model is the Default (★): open a model\'s ⋯ menu to make it the Default. The first model you add becomes the Default.');
  modelsSection.append(tableHost);
  // Each chat mode (Identity → Chat modes) may use its own text model; unset uses the Default.
  const modesSection=modelSection(group,'Modes','Each chat mode uses the Default model unless you pick another.');
  const modesHost=document.createElement('div');modesSection.append(modesHost);
  const modesLink=document.createElement('p');modesLink.className='ac-hint';modesLink.style.margin='8px 0 0';
  const modesAnchor=document.createElement('a');modesAnchor.textContent='Edit chat modes';
  modesAnchor.href='/app?tab=agents&agent='+encodeURIComponent(agentId)+'&agentView=identity&identitySection=chat-modes';
  modesLink.append(modesAnchor,' (names, prompts, custom modes) in Identity.');modesSection.append(modesLink);
  const compactionSection=modelSection(group,'Compaction','The model that writes history summaries the running model may not write itself.');
  const compactionPicker=document.createElement('div');compactionSection.append(compactionPicker,compactionHost);
  const systemSection=modelSection(group,'System','Models for app tasks. Each uses the Default model unless you pick another; voice, dictation and image generation list only capable models.');
  const systemHost=document.createElement('div');systemSection.append(systemHost);
  // OWNER-ONLY-MODELS: only the agent's owner changes its models; everyone else reads them.
  const state=bridge.state()||{};
  const canEdit=state.can_manage===true&&(!state.agent_owner_id||state.agent_owner_id===state.caller_id);
  if(!canEdit){const note=document.createElement('p');note.className='ac-hint';note.style.margin='8px 0 0';
    note.textContent='Only the agent\'s owner can change its models.';modelsSection.insertBefore(note,tableHost);}
  else{const mine=document.createElement('p');mine.className='ac-hint';mine.style.margin='8px 0 0';
    const a=document.createElement('a');a.href='/app?tab=account';a.textContent='My models';
    mine.append('Add your own models in ',a,'.');modelsSection.insertBefore(mine,tableHost);}
  // Provider accounts of this agent's models, for the people who manage it: their own computers,
  // and the catalog's computers when they may read them (administrators).
  if(state.can_manage===true){
    const agentQuery=extra=>new URLSearchParams({agent_id:agentId,...extra});
    mountProviderUsage(usageHost,{
      description:'Each provider account this agent\'s models use: its usage limits where the provider reports them, and each model\'s tokens with this agent.',
      load:async()=>{
        const [data,own,catalog,history]=await Promise.all([request('/models/catalog?agent_id='+encodeURIComponent(agentId)),
          request('/models/bridge/clients').catch(()=>({clients:[]})),request('/models/bridge/clients?scope=catalog').catch(()=>({clients:[]})),
          request('/usage/models/analytics?'+agentQuery({interval:'day',group_by:'models'})).catch(()=>null)]);
        const connections=data.catalog?.connections||{};
        return {models:Object.values(data.catalog?.entries||{}).map(e=>entryModel(e,connections)).filter(m=>m.provider),
          clients:[...(own.clients||[]),...(catalog.clients||[])],analytics:history};
      },
      totals:model=>request('/usage/models/totals?'+usageQuery({model:model.model,entry_id:model.entry_id},{agent_id:agentId})).catch(()=>null)});
  }
  const managed=canEdit&&!!bridge.draft.view();
  if(managed){
    rowCompaction=createRowCompaction(bridge.draft);
    // Save, Reset and each undo replace the setup the page shows.
    shelf=mountDraftShelf(group,bridge.draft,{onChanged:()=>{card.refresh();return table.reload();},
      onSaved:()=>showNotification({key:'model-published',title:'Model changes saved',message:'Each chat uses them from its next model call.'})});
    card=mountCompactionCard(compactionHost,bridge.draft,{canManage:true});
  }
  const modes=(identity.value?.execution_modes||[]).map(m=>['mode',m.id,m.label||m.id,m.description||'','text']);
  paintPickers=()=>{
    if(modes.length)renderPickers(modesHost,bridge.draft,modes,{canEdit:managed});
    else{modesHost.replaceChildren();const p=document.createElement('p');p.className='ac-hint';p.textContent='Chat modes are unavailable.';modesHost.append(p);}
    renderPickers(compactionPicker,bridge.draft,[['role','compaction','Compaction model','Starts on the Default model.','text']],{canEdit:managed});
    renderPickers(systemHost,bridge.draft,SYSTEM_SLOTS.map(slot=>['role',...slot]),{canEdit:managed});
  };
  paintPickers();
  // Clearing and resetting usage only records markers, so the latest one can be undone.
  const usageCleared=title=>{table.reload();showNotification({key:'usage-reset',title,message:'Earlier usage is hidden from the graph and the model table.',actions:[{label:'Undo',kind:'approve',run:async()=>{
    await request('/usage/models/undo?'+new URLSearchParams({agent_id:agentId}),'POST');await Promise.all([table.reload(),analytics.reload()]);
  }}]});};
  const analytics=initModelAnalytics(analyticsHost,{fetchFn:usageFetch('/usage/models'),apiPath:p=>p,scope:'user',agentId,description:'Compare the daily usage of every model used with this agent.',onHistoryCleared:model=>usageCleared('Usage history cleared for '+model)});
  table=mountModelTable(tableHost,{adapter:bridge.adapter,draftSaves:managed,
    ...(managed?{rowDetailExtra:(body,row,save)=>rowCompaction.mount(body,row,save)}:{}),sharedAgent,myModelsHref:'/app?tab=account',agentLocalRoster:true,cardText:{savedTitle:''},userCatalog:true,inlineCatalogAdd:true,subscriptionScope:'agent',manualModelEntry:true,
    fetchFn:bridge.blockedFetch,onRoster:p=>analytics?.setModelLabels(p),onModelFocus:m=>analytics?.setModelFocus(m),onModelChange:()=>{analytics?.reload();},
    advancedExtra:body=>{
      const row=document.createElement('div');row.className='ac-row';row.dataset.ownUsage='';row.innerHTML='<div class="ac-ability-row"><span class="ac-ability-label"><span class="ac-ability-name">Reset Usage Counters</span><span class="ac-ability-desc">Clear your own usage with this agent: the tokens and cost in the table and graph above. Other users\' usage is unchanged.</span></span></div><div class="ac-ability-body"><select class="ac-input"><option value="all">All (input + output + cost)</option><option value="input">Input Tokens only</option><option value="output">Output Tokens only</option><option value="cost">Cost only</option></select> <button type="button" class="ac-btn ac-btn-ghost" style="color:var(--danger)">Reset</button> <span class="ac-ability-desc" role="status"></span></div>';
      row.firstElementChild.onclick=()=>row.classList.toggle('expanded');
      const [select,button,status]=row.querySelectorAll('select,button,[role=status]');
      button.onclick=async()=>{
        if(!confirm('Reset '+select.selectedOptions[0].textContent+' usage for this agent?'))return;
        button.disabled=true;status.textContent='Resetting…';
        try{await request('/usage/models/reset?'+new URLSearchParams({agent_id:agentId,scope:select.value}),'POST');status.textContent='';await analytics.reload();usageCleared('Usage counters reset: '+select.selectedOptions[0].textContent);}
        catch(e){status.textContent=e.message||'Reset failed';}
        finally{button.disabled=false;}
      };
      body.append(row);
    }});
  await table.reload();
  let stopped=false;
  function markPending(el){if(el)el.classList.add('v3-pending-feature');}
  function pending(){
    if(stopped)return;
    tintRows();
    for(const el of group.querySelectorAll('.ac-model-meta-editable')){
      if(el.closest('.ac-model-meta-nameline'))continue;
      const line=el.closest('.ac-model-meta-line');markPending(line);el.setAttribute('aria-disabled','true');el.tabIndex=-1;el.style.pointerEvents='none';
    }
    // Saved subscription credentials remain unported; API keys use the agent vault.
    for(const row of tableHost.querySelectorAll('.ac-model-cfg-row')){
      const unported=row.querySelector('.ac-ability-name')?.textContent==='Connection';
      for(const btn of row.querySelectorAll('button'))if(['Load','Save'].includes(btn.textContent)){btn.hidden=unported;btn.style.display=unported?'none':'';}
    }
    if(!canEdit){for(const el of tableHost.querySelectorAll('.ac-model-meta-editable,.ac-saved-drag-handle')){el.style.pointerEvents='none';el.tabIndex=-1;el.setAttribute('aria-disabled','true');}}
    // Resetting your own usage needs no roster authority.
    if(!canEdit){for(const el of tableHost.querySelectorAll('input,select,textarea,button'))if(!el.closest('[data-own-usage]'))el.disabled=true;}
  }
  // Rebuilt rows and expanded details keep their pending color after rerender.
  const observer=new MutationObserver(pending);observer.observe(group,{childList:true,subtree:true});pending();
  return {reload:()=>table.reload(),getState:()=>table.getState(),destroy:()=>{stopped=true;shelf?.destroy();observer.disconnect();bridge.destroy();table.destroy();analytics?.destroy?.();host.replaceChildren();}};
}
