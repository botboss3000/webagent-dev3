 'use strict';
import { mountModelTable } from '../../../ui-components/shared/models/model-table.js';
import { initModelAnalytics } from '../../../ui-components/shared/models/model-analytics.js';
import { createModelAdapter, usageFetch } from '../../../ui-components/shared/models/v3-adapter.js';
import { showNotification } from '../../../../ui/chat/core/chat-action-panel.js';

// Agent Models mount: analytics sibling + shared model table, through the agent catalog adapter.
export async function mountSelectionTable(host,{request,agentId,onAssignment}) {
  const bridge=createModelAdapter(request,agentId,onAssignment);
  // BRIDGE-SHARING: an agent open to other people or visitors, or with the website widget on,
  // shows the bridge model warning more prominently. Reads a manager may make; refused ones count as not shared.
  const id=encodeURIComponent(agentId);
  const sharing=Promise.allSettled([request('/models/agents/'+id+'/identity'),request('/agents/'+id+'/embed')]);
  await bridge.ready();
  const [identity,embed]=await sharing;
  const access=identity.value?.member_access||{};
  const sharedAgent=!!(access.visitor_access||access.app_login_members||embed.value?.config?.enabled);
  host.replaceChildren();
  const css=document.createElement('link');css.rel='stylesheet';css.href='/web/ui-components/shared/models/reference.css';
  const pendingCss=document.createElement('link');pendingCss.rel='stylesheet';pendingCss.href='/web/ui-components/shared/models/pending.css';
  const group=document.createElement('div');group.className='v3-reference-models';
  const analyticsHost=document.createElement('div');analyticsHost.className='agent-model-analytics-host';
  const tableHost=document.createElement('div');tableHost.style.marginTop='8px';
  // Chat modes may each use their own text model; the agent's Text role is the fallback.
  const modesLink=document.createElement('p');modesLink.className='ac-hint';modesLink.style.margin='8px 0 0';
  const modesAnchor=document.createElement('a');modesAnchor.textContent='Choose a model per chat mode';
  modesAnchor.href='/app?tab=agents&agent='+encodeURIComponent(agentId)+'&agentView=identity&identitySection=chat-modes';
  modesLink.append(modesAnchor,' (Ask, Plan, Auto…). Modes without one use the model marked Text here.');
  group.append(analyticsHost,modesLink,tableHost);host.append(css,pendingCss,group);
  // Clearing and resetting usage only records markers, so the latest one can be undone.
  const usageCleared=title=>{table.reload();showNotification({key:'usage-reset',title,message:'Earlier usage is hidden from the graph and the model table.',actions:[{label:'Undo',kind:'approve',run:async()=>{
    await request('/usage/models/undo?'+new URLSearchParams({agent_id:agentId}),'POST');await Promise.all([table.reload(),analytics.reload()]);
  }}]});};
  const analytics=initModelAnalytics(analyticsHost,{fetchFn:usageFetch('/usage/models'),apiPath:p=>p,scope:'user',agentId,description:'Compare the daily usage of every model used with this agent.',onHistoryCleared:model=>usageCleared('Usage history cleared for '+model)});
  const table=mountModelTable(tableHost,{adapter:bridge.adapter,sharedAgent,agentLocalRoster:true,userCatalog:true,inlineCatalogAdd:true,subscriptionScope:'agent',manualModelEntry:true,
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
    for(const el of group.querySelectorAll('.ac-model-meta-editable')){
      if(el.closest('.ac-model-meta-nameline'))continue;
      const line=el.closest('.ac-model-meta-line');markPending(line);el.setAttribute('aria-disabled','true');el.tabIndex=-1;el.style.pointerEvents='none';
    }
    // Saved subscription credentials remain unported; API keys use the agent vault.
    for(const row of tableHost.querySelectorAll('.ac-model-cfg-row')){
      const unported=row.querySelector('.ac-ability-name')?.textContent==='Connection';
      for(const btn of row.querySelectorAll('button'))if(['Load','Save'].includes(btn.textContent)){btn.hidden=unported;btn.style.display=unported?'none':'';}
    }
    if(!bridge.state()?.can_manage){for(const el of tableHost.querySelectorAll('.ac-model-meta-editable,.ac-saved-drag-handle')){el.style.pointerEvents='none';el.tabIndex=-1;el.setAttribute('aria-disabled','true');}}
    // Resetting your own usage needs no roster authority.
    if(!bridge.state()?.can_manage){for(const el of tableHost.querySelectorAll('input,select,textarea,button'))if(!el.closest('[data-own-usage]'))el.disabled=true;}
  }
  // Rebuilt rows and expanded details keep their pending color after rerender.
  const observer=new MutationObserver(pending);observer.observe(group,{childList:true,subtree:true});pending();
  return {reload:()=>table.reload(),getState:()=>table.getState(),destroy:()=>{stopped=true;observer.disconnect();bridge.destroy();table.destroy();analytics?.destroy?.();host.replaceChildren();}};
}
