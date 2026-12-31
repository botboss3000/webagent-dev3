// MODEL-DETAIL-COLUMNS: the model table's columns on an agent's Modes & Models page. A name is one of the
// table's own (web/components/models/model-columns.js); the others are the model's context limits, read from
// the shared model draft: the model's own value, else the default. An underlined one is changed in the table.
import { rowLimit, saveRowValue } from './compaction.js';

const short=n=>{
  if(n==null||n===''||!Number.isFinite(Number(n)))return '';
  n=Number(n);
  if(n>=1e6)return +(n/1e6).toFixed(n%1e6?1:0)+'M';
  if(n>=1e3)return Math.round(n/1e3)+'K';
  return String(n);
};
export function detailColumns(draft){
  const view=()=>draft.view()||{};
  const model=p=>view().models?.[p.entry_id]||{};
  const own=(p,key)=>p.compaction?.[key];
  const contextWindow=(p,info)=>model(p).context_tokens??info.context;
  // Only a text model has limits to set: the draft's view lists no other.
  const limit=key=>(p,save)=>view().models?.[p.entry_id]?{kind:'number',...rowLimit(draft,p,key,save)}:null;
  return [
    'effort','backup','provider','model',
    {key:'context',label:'Max Ctx',width:80,title:'Model limit: the context window the provider publishes, request and reply together',value:(p,info)=>short(contextWindow(p,info))},
    {key:'max_output',label:'Max Out',width:80,title:'The longest reply the model can write',value:(p,info)=>short(model(p).max_output_tokens??info.max_output)},
    {key:'max_input',label:'Max In',width:72,title:'The largest request the provider accepts, when it publishes one below the context window; every request stays within it',value:p=>short(model(p).max_input_tokens)},
    {key:'ceiling',label:'Ceiling',width:76,title:'Max ceiling: the most one call may hold, request and reply together. The model\'s own or automatic limit, or the agent\'s ceiling if lower',value:(p,info)=>short(model(p).limits?.ceiling_tokens??contextWindow(p,info)),edit:limit('ceiling_tokens')},
    {key:'output',label:'Reserve',width:80,title:'Output reservation: room kept for the reply inside the ceiling, set in the Compaction card',value:p=>short(model(p).limits?.output_tokens??view().defaults?.output_tokens??64000)},
    {key:'trigger',label:'Trigger',width:76,title:'Summary trigger: the request size at which older history is summarized',value:p=>{
      const tokens=own(p,'trigger_tokens')??model(p).limits?.trigger_tokens;
      if(tokens!=null)return short(tokens);
      const percent=view().draft?.compaction?.trigger_percent??view().defaults?.trigger_percent;
      return percent!=null?percent+'%':'';
    },edit:limit('trigger_tokens')},
    {key:'cache',label:'Cache',width:76,title:'Cache timeout: how long the provider keeps the prompt cache',value:p=>(own(p,'cache_timeout_minutes')??(model(p).catalog?.cache_timeout_minutes||model(p).provider_cache_timeout_minutes||60))+' min',edit:limit('cache_timeout_minutes')},
    {key:'warm',label:'Warm Cache',width:112,title:'Who summarizes while the cache is warm: the model itself, reusing the cached request, or the Compaction model',value:p=>!model(p).limits?'':own(p,'summarizer')==='compaction'?'Compaction':'Itself',
      edit:(p,save)=>view().models?.[p.entry_id]?{kind:'choice',name:'When the cache is warm',options:[['self_within_cache','This model summarizes'],['compaction','The Compaction model summarizes']],current:own(p,'summarizer')||'self_within_cache',
        save:next=>saveRowValue(p,'summarizer',next==='self_within_cache'?undefined:next,save)}:null},
    'runs_on','resume','abilities','price','token_size','new_agents','leave','delete',
  ];
}
