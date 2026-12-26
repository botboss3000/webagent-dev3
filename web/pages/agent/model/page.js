 'use strict';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { mountModelTable } from '../../../components/models/model-table.js';
import { initModelAnalytics } from '../../../components/models/model-analytics.js';
import { createModelAdapter, usageFetch } from '../../../components/models/v3-adapter.js';
import { showNotification } from '../../../chat/core/chat-action-panel.js';
import { mountDraftShelf, draftedEntries } from './draft-shelf.js';
import { createModelLevels } from './levels.js';
import { _markDrafted } from '../../../components/models/dom-utils.js';
import { createRowCompaction } from './compaction.js';
import { mountCompactionCard } from './compaction-slider.js';
import { modelSection, renderPickers, SYSTEM_SLOTS } from './pickers.js';
import { levelRefusal } from '../visitor-level.js';
import { lookHero, lookColumns, count } from '../settings-look/settings-look.js';

// Agent Models mount, in the settings look: a hero with summary chips, the Models list (one marked
// Modes and System defaults), then the jobs (chat Modes and System pickers, beside Compaction), the usage graph, and
// the save shelf, through the agent catalog adapter. Edits save to the shared model draft; Save publishes it.
export async function mountSelectionTable(host,{request,agentId,onAssignment}) {
  let levels=null,shelf=null,card=null,rowCompaction=null,table=null,paintPickers=()=>{},paintStats=()=>{};
  const bridge=createModelAdapter(request,agentId,onAssignment,{
    onDraft:()=>{shelf?.update();rowCompaction?.refresh();card?.tint();tintRows();paintPickers();paintStats();table?.refreshColumns?.();},
    // Another manager saved the draft first: show theirs.
    onConflict:()=>{card?.refresh();table?.reload();paintPickers();paintStats();}});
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
  const compactionHost=document.createElement('div');compactionHost.className='model-compaction-host';
  tableHost=document.createElement('div');tableHost.style.marginTop='8px';
  host.append(css,pendingCss,modelCss,shelfCss,group);
  const hero=lookHero(group,{title:'Models',lead:'Pick the models this agent runs on and how each one behaves, then choose which model does each job: every chat mode, summaries, and the app\'s own work.'});
  group.append(hero.element);
  const modelsSection=modelSection(group,'Your models','');
  // USAGE-CHART-LAYOUT: the usage chart heads the models it measures.
  modelsSection.append(analyticsHost,tableHost);
  // The Compaction model and the agent-wide compaction settings are one card, just below the models.
  const compactionSection=modelSection(group,'Compaction','','look-jobs model-compaction-one');
  const compactionPicker=document.createElement('div');compactionSection.append(compactionPicker,compactionHost);
  const jobs=lookColumns();jobs.element.classList.add('model-jobs');group.append(jobs.element);
  // Each chat mode (Identity → Chat modes) may use its own text model; unset uses the Modes default.
  const modesSection=modelSection(jobs.main,'Chat modes','','look-jobs');
  const modesHost=document.createElement('div');modesSection.append(modesHost);
  const modesLink=document.createElement('p');modesLink.className='ac-hint';modesLink.style.margin='10px 0 0';
  const modesAnchor=document.createElement('a');modesAnchor.textContent='Edit chat modes';
  modesAnchor.href='/app?tab=agents&agent='+encodeURIComponent(agentId)+'&agentView=identity&identitySection=chat-modes';
  modesLink.append(modesAnchor,' (names, prompts, custom modes) in Identity.');modesSection.append(modesLink);
  const systemSection=modelSection(jobs.main,'App jobs','','look-jobs');
  const systemHost=document.createElement('div');systemSection.append(systemHost);
  // OWNER-ONLY-MODELS: only the agent's owner changes its models; everyone else reads them.
  const state=bridge.state()||{};
  const canEdit=state.can_manage===true&&(!state.agent_owner_id||state.agent_owner_id===state.caller_id);
  if(!canEdit){const note=document.createElement('p');note.className='ac-hint';note.style.margin='8px 0 0';
    note.textContent='Only the agent\'s owner can change its models.';modelsSection.insertBefore(note,tableHost);}
  else{const mine=document.createElement('p');mine.className='ac-hint';mine.style.margin='8px 0 0';
    const a=document.createElement('a');a.href='/app?tab=account';a.textContent='My models';
    mine.append('Add your own models in ',a,'.');modelsSection.insertBefore(mine,tableHost);}
  // The hero's chips: how many models, the Modes and System defaults, how many jobs have their own model.
  paintStats=()=>{
    const roster=bridge.draft.roster()||{};const ids=roster.entry_ids||[];
    const standard=roster.roles?.standard?.entry_id,system=roster.roles?.system_default?.entry_id,decision=roster.roles?.decision_default?.entry_id;
    const picked=Object.entries(roster.roles||{}).filter(([role,value])=>!['standard','system_default','decision_default'].includes(role)&&value?.entry_id).length+Object.values(roster.mode_models||{}).filter(Boolean).length;
    hero.setStats([count(ids.length,'model'),
      standard?{text:'Modes default: '+bridge.draft.modelName(standard),tone:'accent'}:(ids.length?{text:'No Modes default',tone:'warning'}:null),
      system&&system!==standard?{text:'System default: '+bridge.draft.modelName(system)}:null,
      decision?{text:'Decision default: '+bridge.draft.modelName(decision)}:null,
      picked?count(picked,'job')+' on their own model':'Every job uses its default',
      canEdit?null:{text:'Read only',title:'Only the agent\'s owner can change its models.'}]);
  };
  paintStats();
  const managed=canEdit&&!!bridge.draft.view();
  if(managed){
    // The bar's level picker: Operator is this whole page, a lower level its own models only.
    const ladder=identity.value?.capability_levels;
    const levelHost=document.createElement('div');levelHost.className='model-level-host';levelHost.hidden=true;hero.element.after(levelHost);
    const order=ladder?.order?.length?ladder.order:['operator','member','visitor'];
    const names=ladder?.levels||{operator:{name:'Operator'},member:{name:'Member'},visitor:{name:'Visitor'}};
    levels=createModelLevels(levelHost,{request,agentId,draft:bridge.draft,order,names,
      modes:(identity.value?.execution_modes||[]).map(m=>[m.id,m.label||m.id]),changed:()=>shelf?.update()});
    const showLevel=id=>{
      const own=id===order[0];levelHost.hidden=own;
      for(const part of group.children)if(part!==hero.element&&part!==levelHost&&!part.classList.contains('save-shelf'))part.hidden=!own;
      levels.draw(id);
      shelf.setLevel({levels:order.map(level=>({id:level,name:names[level]?.name||level,refusal:()=>levelRefusal(agentId,access,embed.value?.config,level,names[level]?.name)})),value:id,onChange:showLevel});
    };
    levels.ready.then(()=>showLevel(order[0])).catch(()=>{});
    rowCompaction=createRowCompaction(bridge.draft);
    // Save, Reset and each undo replace the setup the page shows.
    shelf=mountDraftShelf(group,bridge.draft,{levels,flush:()=>card?.flush(),onChanged:()=>{card.refresh();return table.reload();}});
    card=mountCompactionCard(compactionHost,bridge.draft,{canManage:true});
  }
  const modes=(identity.value?.execution_modes||[]).map(m=>['mode',m.id,m.label||m.id,m.description||'','text']);
  paintPickers=()=>{
    if(modes.length)renderPickers(modesHost,bridge.draft,modes,{canEdit:managed});
    else{modesHost.replaceChildren();const p=document.createElement('p');p.className='ac-hint';p.textContent='Chat modes are unavailable.';modesHost.append(p);}
    renderPickers(compactionPicker,bridge.draft,[['role','compaction','Compaction model','Starts on the System default.','text']],{canEdit:managed});
    renderPickers(systemHost,bridge.draft,SYSTEM_SLOTS.map(slot=>['role',...slot]),{canEdit:managed});
  };
  paintPickers();
  // Clearing and resetting usage only records markers, so the latest one can be undone.
  const usageCleared=title=>{table.reload();showNotification({key:'usage-reset',title,message:'Earlier usage is hidden from the graph and the model table.',actions:[{label:'Undo',kind:'approve',run:async()=>{
    await request('/usage/models/undo?'+new URLSearchParams({agent_id:agentId}),'POST');await Promise.all([table.reload(),analytics.reload()]);
  }}]});};
  const analytics=initModelAnalytics(analyticsHost,{fetchFn:usageFetch('/usage/models'),apiPath:p=>p,scope:'user',agentId,description:'Compare the daily usage of every model used with this agent.',onHistoryCleared:model=>usageCleared('Usage history cleared for '+model)});
  table=mountModelTable(tableHost,{adapter:bridge.adapter,draftSaves:managed,rowMenuActions:managed,detailColumns:detailColumns(bridge.draft),
    ...(managed?{rowDetailExtra:(body,row,save)=>rowCompaction.mount(body,row,save)}:{}),sharedAgent,myModelsHref:'/app?tab=account',agentLocalRoster:true,cardText:{savedTitle:''},userCatalog:true,inlineCatalogAdd:true,addToggle:true,providerView:true,subscriptionScope:'agent',manualModelEntry:true,
    fetchFn:bridge.blockedFetch,onRoster:p=>analytics?.setModelLabels(p),onModelFocus:m=>analytics?.setModelFocus(m),onModelChange:()=>{analytics?.reload();},
    advancedExtra:body=>{
      const row=document.createElement('div');row.className='ac-row';row.dataset.ownUsage='';row.innerHTML='<div class="ac-ability-row"><span class="ac-ability-label"><span class="ac-ability-name">Reset Usage Counters</span><span class="ac-ability-desc">Clear your own usage with this agent: the tokens and cost in the table and graph above. Other users\' usage is unchanged.</span></span></div><div class="ac-ability-body"><select class="ac-input"><option value="all">All (input + output + cost)</option><option value="input">Input Tokens only</option><option value="output">Output Tokens only</option><option value="cost">Cost only</option></select> <button type="button" class="ac-btn ac-btn-ghost" style="color:var(--danger)">Reset</button> <span class="ac-ability-desc" role="status"></span></div>';
      row.firstElementChild.onclick=()=>row.classList.toggle('expanded');
      const [select,button,status]=row.querySelectorAll('select,button,[role=status]');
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
  paintStats();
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
    {key:'provider',label:'Provider',width:104,title:'Where the model runs',value:(p,info,ctx)=>ctx.providerName},
    {key:'context',label:'Max ctx',title:'Model limit: the context window the provider publishes, request and reply together',value:(p,info)=>short(contextWindow(p,info))},
    {key:'max_output',label:'Max out',title:'The longest reply the model can write',value:(p,info)=>short(model(p).max_output_tokens??info.max_output)},
    {key:'max_input',label:'Max in',title:'The largest request the provider accepts, when it publishes one below the context window; every request stays within it',value:p=>short(model(p).max_input_tokens)},
    {key:'ceiling',label:'Ceiling',title:'Max ceiling: the model\'s own or automatic limit, or the agent\'s ceiling if lower',value:(p,info)=>short(model(p).limits?.ceiling_tokens??contextWindow(p,info))},
    {key:'output',label:'Reserve',title:'Output reservation: room kept for the reply inside the ceiling',value:p=>short(model(p).limits?.output_tokens??view().defaults?.output_tokens??64000)},
    {key:'trigger',label:'Trigger',title:'Summary trigger: the request size at which older history is summarized',value:p=>{
      const tokens=own(p,'trigger_tokens')??model(p).limits?.trigger_tokens;
      if(tokens!=null)return short(tokens);
      const percent=view().draft?.compaction?.trigger_percent??view().defaults?.trigger_percent;
      return percent!=null?percent+'%':'';
    }},
    {key:'cache',label:'Cache',title:'Cache timeout: how long the provider keeps the prompt cache',value:p=>{
      const minutes=own(p,'cache_timeout_minutes')??(model(p).catalog?.cache_timeout_minutes||model(p).provider_cache_timeout_minutes||60);
      return minutes+' min';
    }},
    {key:'effort',label:'Effort',title:'Default reasoning effort for new chats',value:(p,info,ctx)=>{
      if(!ctx.effortLevels.length)return '';
      const level=p.default_effort||p.catalog_effort;
      return level?(LEVEL[level]||level):'Default';
    }},
  ];
}
