 'use strict';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { mountModelTable } from '../../../components/models/model-table.js';
import { initModelAnalytics } from '../../../components/models/model-analytics.js';
import { createModelAdapter, usageFetch } from '../../../components/models/v3-adapter.js';
import { showNotification } from '../../../chat/core/chat-action-panel.js';
import { mountDraftShelf, draftedEntries } from './draft-shelf.js';
import { createModelLevels } from './levels.js';
import { createModes } from './modes.js';
import { _markDrafted } from '../../../components/models/dom-utils.js';
import { unfold } from '../../../components/motion/motion.js';
import { createRowCompaction } from './compaction.js';
import { mountCompactionCard } from './compaction-slider.js';
import { cardSection, renderPickers, SYSTEM_SLOTS } from './pickers.js';
import { createFirstStep } from './first-step.js';
import { readChatSettings } from './chat-settings.js';
import { createFinalResponse } from './final-response.js';
import { createVoice } from './voice.js';
import { createReview } from './review.js';
import { createSecretGuard } from './secret-guard.js';
import { levelRefusal } from '../visitor-level.js';
import { lookHero } from '../../shared/settings-look/settings-look.js';

// Modes and Models, in the settings look: the page title, the usage graph, the Models list (one marked
// Modes and System defaults), Compaction, then the chat modes, the final response, voice, message
// review (these four moved here from Identity) and the app jobs, and the save pill, through the agent
// catalog adapter. Model edits save to the shared model draft; Save publishes it with the rest.
export async function mountSelectionTable(host,{request,agentId,onAssignment}) {
  let levels=null,modes=null,shelf=null,card=null,rowCompaction=null,table=null,paintPickers=()=>{};
  const bridge=createModelAdapter(request,agentId,onAssignment,{
    onDraft:()=>{shelf?.update();rowCompaction?.refresh();card?.tint();tintRows();paintPickers();table?.refreshColumns?.();},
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
  // The agent's own chat settings the modes card edits (Confirm before Auto); null when unreadable.
  const chatRules=readChatSettings(request,agentId);
  await bridge.ready();
  const [identity,embed]=await sharing;
  const access=identity.value?.member_access||{};
  const sharedAgent=identity.value?.private===false||!!(access.visitor_access||embed.value?.config?.enabled);
  host.replaceChildren();
  const css=document.createElement('link');css.rel='stylesheet';css.href='/web/components/models/reference.css';
  const pendingCss=document.createElement('link');pendingCss.rel='stylesheet';pendingCss.href='/web/components/models/pending.css';
  const modelCss=document.createElement('link');modelCss.rel='stylesheet';modelCss.href='/web/pages/agent/agent-models/model.css';
  const group=document.createElement('div');group.className='v3-reference-models';
  const shelfCss=document.createElement('link');shelfCss.rel='stylesheet';shelfCss.href='/web/components/save-pill/save-pill.css';
  const analyticsHost=document.createElement('div');analyticsHost.className='agent-model-analytics-host';
  const compactionHost=document.createElement('div');compactionHost.className='model-compaction-host';
    host.append(css,pendingCss,modelCss,shelfCss,group);
  const hero=lookHero(group,'Modes and Models');
  group.append(hero);
  // One column spaces the page: the chart straight on the background, then a shared card for each part.
  const stack=document.createElement('div');stack.className='grid grid-one';group.append(stack);
  const firstStepHost=document.createElement('div');stack.append(firstStepHost);
  // USAGE-CHART-LAYOUT: the usage chart heads the models it measures.
  stack.append(analyticsHost);
  tableHost=cardSection(stack,{label:'Your models',flush:true});
  // The Compaction model and the agent-wide compaction settings are one card, just below the models.
  const compactionSection=cardSection(stack,{label:'Compaction',flush:true});
  const compactionPicker=document.createElement('div');compactionSection.append(compactionPicker,compactionHost);
  // Each chat mode is edited here, and may use its own text model; unset uses the Modes default.
  const modesHost=cardSection(stack,{label:'Chat modes',flush:true});
  const finalHost=cardSection(stack,{label:'Final response',flush:true});
  const voiceHost=cardSection(stack,{label:'Voice',flush:true});
  const reviewHost=cardSection(stack,{label:'Review incoming messages',flush:true});
  const secretHost=cardSection(stack,{label:'Secret guard',flush:true});
  const systemHost=cardSection(stack,{label:'App jobs',className:'look-jobs',flush:true});
  // OWNER-ONLY-MODELS: only the agent's owner changes its models; everyone else reads them.
  const state=bridge.state()||{};
  const canEdit=state.can_manage===true&&(!state.agent_owner_id||state.agent_owner_id===state.caller_id);
  if(!canEdit){const note=document.createElement('p');note.className='card-note';note.style.margin='0';
    note.textContent='Only the agent\'s owner can change its models.';tableHost.before(note);}
  const firstStep=canEdit?createFirstStep(firstStepHost,request):null;firstStepHost.hidden=true;
  const managed=canEdit&&!!bridge.draft.view();
  // A manager edits the modes themselves; their models stay the owner's.
  const managesModes=identity.value?.can_manage===true;
  // The saved modes' [id, name], kept in place for the member levels.
  const modeNames=[];
  modes=createModes(modesHost,{request,agentId,identity:identity.value,chat:await chatRules,draft:bridge.draft,canManage:managesModes,canEditModels:managed,
    changed:()=>shelf?.update(),onNames:names=>modeNames.splice(0,modeNames.length,...names)});
  // Each card is left out (null, its card hidden) when the identity doesn't carry its settings.
  const parts={request,agentId,identity:identity.value,draft:bridge.draft,canEditModels:managed,changed:()=>shelf?.update()};
  const final=createFinalResponse(finalHost,parts);finalHost.hidden=!final;
  const voice=createVoice(voiceHost,parts);voiceHost.hidden=!voice;
  const review=createReview(reviewHost,parts);reviewHost.hidden=!review;
  const secretGuard=createSecretGuard(secretHost,parts);secretHost.hidden=!secretGuard;
  if(managed){
    // The pill's level picker: Operator is this whole page, a lower level its own models only.
    const ladder=identity.value?.capability_levels;
    const levelHost=document.createElement('div');levelHost.className='model-level-host grid grid-one';levelHost.hidden=true;hero.after(levelHost);
    const order=ladder?.order?.length?ladder.order:['operator','member','visitor'];
    const names=ladder?.levels||{operator:{name:'Operator'},member:{name:'Member'},visitor:{name:'Visitor'}};
    levels=createModelLevels(levelHost,{request,agentId,draft:bridge.draft,order,names,
      modes:modeNames,changed:()=>shelf?.update()});
    const showLevel=id=>{
      const own=id===order[0];levelHost.hidden=own;
      for(const part of group.children)if(part!==hero&&part!==levelHost&&!part.classList.contains('save-pill'))part.hidden=!own;
      levels.draw(id);
      shelf.setLevel({levels:order.map(level=>({id:level,name:names[level]?.name||level,refusal:()=>levelRefusal(agentId,identity.value,level,names[level]?.name)})),value:id,onChange:showLevel});
    };
    levels.ready.then(()=>showLevel(order[0])).catch(()=>{});
    rowCompaction=createRowCompaction(bridge.draft);
    // Save, Reset and each undo replace the setup the page shows.
    shelf=mountDraftShelf(group,bridge.draft,{modes,final,voice,review,levels,flush:()=>card?.flush(),onChanged:()=>{card.refresh();return table.reload();}});
    card=mountCompactionCard(compactionHost,bridge.draft,{canManage:true,onExceptions:()=>table?.refreshNotices?.(),onRows:()=>table?.reload()});
  }else if(managesModes)shelf=mountDraftShelf(group,null,{modes,final,voice,review,onChanged:async()=>{}});
  paintPickers=()=>{
    void firstStep?.(!bridge.draft.roster()?.entry_ids?.length);
    modes.refresh();final?.refresh();voice?.refresh();review?.refresh();
    renderPickers(compactionPicker,bridge.draft,[['role','compaction','Compaction model','Writes the summary of older messages when a chat gets long.','text']],{canEdit:managed,beside:true});
    renderPickers(systemHost,bridge.draft,SYSTEM_SLOTS.map(slot=>['role',...slot]),{canEdit:managed});
  };
  paintPickers();
  // Clearing and resetting usage only records markers, so the latest one can be undone.
  const usageCleared=title=>{table.reload();showNotification({key:'usage-reset',title,message:'Earlier usage is hidden from the graph and the model table.',actions:[{label:'Undo',kind:'approve',run:async()=>{
    await request('/usage/models/undo?'+new URLSearchParams({agent_id:agentId}),'POST');await Promise.all([table.reload(),analytics.reload()]);
  }}]});};
  const analytics=initModelAnalytics(analyticsHost,{fetchFn:usageFetch('/usage/models'),apiPath:p=>p,scope:'user',agentId,legendPanel:true,frameless:true,description:'Compare the daily usage of every model used with this agent.',onHistoryCleared:model=>usageCleared('Usage history cleared for '+model)});
  table=mountModelTable(tableHost,{adapter:bridge.adapter,frameless:true,draftSaves:managed,rowMenuActions:managed,detailColumns:detailColumns(bridge.draft),
    // Where the agent's compaction settings don't fit a model, or work out differently on it, its name carries the reason.
    rowNotice:p=>[{title:"Compaction doesn't fit this model",lines:card?.problems(p.entry_id)||[],error:true},
      {title:'Compaction differs on this model',lines:card?.exceptions(p.entry_id)||[]}].filter(notice=>notice.lines.length),
    ...(managed?{rowDetailExtra:(body,row,save)=>rowCompaction.mount(body,row,save)}:{}),sharedAgent,myModelsHref:'/app?tab=account',agentLocalRoster:true,cardText:{savedTitle:''},userCatalog:true,inlineCatalogAdd:true,addToggle:true,providerView:true,subscriptionScope:'agent',manualModelEntry:true,
    fetchFn:bridge.blockedFetch,onRoster:p=>analytics?.setModelLabels(p),onModelFocus:m=>analytics?.setModelFocus(m),onModelChange:()=>{analytics?.reload();},
    advancedExtra:body=>{
      const row=document.createElement('div');row.className='list-item';row.dataset.ownUsage='';row.innerHTML='<div class="list-row"><span class="list-text"><span class="list-title">Reset Usage Counters</span><span class="list-hint">Clear your own usage with this agent: the tokens and cost in the table and graph above. Other users\' usage is unchanged.</span></span></div><div class="list-body cfr-form-bar"><span class="cfr-form-state" role="status"></span><select class="ac-input ctl-select" aria-label="What to clear"><option value="all">All (input + output + cost)</option><option value="input">Input Tokens only</option><option value="output">Output Tokens only</option><option value="cost">Cost only</option></select> <button type="button" class="btn" style="color:var(--danger)">Reset</button></div>';
      row.firstElementChild.onclick=()=>unfold(row.lastElementChild,row.classList.toggle('expanded'));
      const [status,select,button]=row.querySelectorAll('[role=status],select,button');
      button.onclick=async()=>{
        if(!await confirmDialog({title:'Reset your usage counters for this agent?',text:'Clears: '+select.selectedOptions[0].textContent+'. You can undo it right after.',approveLabel:'Reset',danger:true}))return;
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
      const unported=row.querySelector('.list-title')?.textContent==='Connection';
      for(const btn of row.querySelectorAll('button'))if(['Load','Save'].includes(btn.textContent)){btn.hidden=unported;btn.style.display=unported?'none':'';}
    }
    if(!canEdit){for(const el of tableHost.querySelectorAll('.ac-model-meta-editable,.ac-saved-drag-handle')){el.style.pointerEvents='none';el.tabIndex=-1;el.setAttribute('aria-disabled','true');}}
    // Resetting your own usage and switching the list's view need no roster authority.
    if(!canEdit){for(const el of tableHost.querySelectorAll('input,select,textarea,button'))if(!el.closest('[data-own-usage],.mt-view-switch'))el.disabled=true;}
  }
  // Rebuilt rows and expanded details keep their pending color after rerender.
  const observer=new MutationObserver(pending);observer.observe(group,{childList:true,subtree:true});pending();
  return {reload:()=>table.reload(),getState:()=>table.getState(),destroy:()=>{stopped=true;shelf?.destroy();observer.disconnect();bridge.destroy();table.destroy();analytics?.destroy?.();host.replaceChildren();}};
}

// MODEL-DETAIL-COLUMNS: the model table's detail columns on this page, read from the shared
// model draft as each row's Context section shows them: the row's own value, else the default.
const short=n=>{
  if(n==null||n===''||!Number.isFinite(Number(n)))return '';
  n=Number(n);
  if(n>=1e6)return +(n/1e6).toFixed(n%1e6?1:0)+'M';
  if(n>=1e3)return Math.round(n/1e3)+'K';
  return String(n);
};
const LEVEL={none:'None',minimal:'Minimal',low:'Low',medium:'Medium',high:'High',xhigh:'Extra high',max:'Max'};
export function detailColumns(draft){
  const view=()=>draft.view()||{};
  const model=p=>view().models?.[p.entry_id]||{};
  const own=(p,key)=>p.compaction?.[key];
  const contextWindow=(p,info)=>model(p).context_tokens??info.context;
  return [
    {key:'provider',label:'Provider',width:128,title:'Where the model runs',value:(p,info,ctx)=>ctx.providerName},
    {key:'context',label:'Max ctx',width:70,title:'Model limit: the context window the provider publishes, request and reply together',value:(p,info)=>short(contextWindow(p,info))},
    {key:'max_output',label:'Max out',width:70,title:'The longest reply the model can write',value:(p,info)=>short(model(p).max_output_tokens??info.max_output)},
    {key:'max_input',label:'Max in',width:70,title:'The largest request the provider accepts, when it publishes one below the context window; every request stays within it',value:p=>short(model(p).max_input_tokens)},
    {key:'ceiling',label:'Ceiling',width:70,title:'Max ceiling: the model\'s own or automatic limit, or the agent\'s ceiling if lower',value:(p,info)=>short(model(p).limits?.ceiling_tokens??contextWindow(p,info))},
    {key:'output',label:'Reserve',width:70,title:'Output reservation: room kept for the reply inside the ceiling',value:p=>short(model(p).limits?.output_tokens??view().defaults?.output_tokens??64000)},
    {key:'trigger',label:'Trigger',width:70,title:'Summary trigger: the request size at which older history is summarized',value:p=>{
      const tokens=own(p,'trigger_tokens')??model(p).limits?.trigger_tokens;
      if(tokens!=null)return short(tokens);
      const percent=view().draft?.compaction?.trigger_percent??view().defaults?.trigger_percent;
      return percent!=null?percent+'%':'';
    }},
    {key:'cache',label:'Cache',width:70,title:'Cache timeout: how long the provider keeps the prompt cache',value:p=>{
      const minutes=own(p,'cache_timeout_minutes')??(model(p).catalog?.cache_timeout_minutes||model(p).provider_cache_timeout_minutes||60);
      return minutes+' min';
    }},
    {key:'effort',label:'Effort',width:84,title:'Default reasoning effort for new chats',value:(p,info,ctx)=>{
      if(!ctx.effortLevels.length)return '';
      const level=p.default_effort||p.catalog_effort;
      return level?(LEVEL[level]||level):'Default';
    }},
  ];
}
