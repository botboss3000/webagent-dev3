import { agentPagePath, sessionInAddress } from '../../shell/agent-address.js';

// Only authenticated snapshot metadata can request one registered navigation; tool text cannot.
export function appViewRequest(snapshot, identity, dispatch, now = Date.now()) {
  const request=snapshot?.request;
  if(!request||request.actor_id!==identity?.user_id)return false;
  // Navigation requests expire; a credential form stays until saved, dismissed or replaced.
  if(request.destination!=='credential'&&(!Number.isFinite(request.expires_at)||request.expires_at*1000<now))return false;
  if(!['chat','app:files','agents:config','agents:agent-models','agents:abilities','app:settings','automation','builds','registration','credential','handoff'].includes(request.destination))return false;
  if(typeof request.agent_id!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(request.agent_id))return false;
  if(request.destination==='handoff'&&(typeof request.target_session_id!=='string'||!/^[-a-f0-9]{36}$/i.test(request.target_session_id)))return false;
  if(request.destination==='credential'){
    if(typeof request.credential_name!=='string'||!/^[-A-Za-z0-9_]{1,64}$/.test(request.credential_name)||typeof request.credential_origin!=='string'||!/^https:\/\//.test(request.credential_origin)||typeof request.request_id!=='string'||!/^[a-f0-9]{64}$/.test(request.request_id)||!Number.isSafeInteger(request.expected_revision)||request.expected_revision<0)return false;
  }
  // Optional display fields: an invalid label or non-HTTPS link is dropped, never rendered.
  const label=typeof request.credential_label==='string'&&request.credential_label.length<=80?request.credential_label:'';
  let createUrl='';try{const url=new URL(request.credential_url);if(url.protocol==='https:'&&!url.username&&!url.password)createUrl=url.href;}catch{}
  dispatch({destination:request.destination,target_session_id:request.target_session_id,agent_id:request.agent_id,name:request.credential_name,origin:request.credential_origin,requestId:request.request_id,revision:request.expected_revision,label,createUrl});
  return true;
}

export function appViewUrl(destination,agent,current,target) {
  const route=new URL('/app',current),session=sessionInAddress(current);
  if(destination==='handoff'){if(typeof target!=='string'||!/^[-a-f0-9]{36}$/i.test(target))return null;route.searchParams.set('session_id',target);return route.href;}
  const pages={'agents:config':'dashboard','agents:agent-models':'agent-models','agents:abilities':'abilities'};
  const views={'app:files':['app','files'],'app:settings':['app','settings'],'automation':['automation'],'builds':['builds']};
  const view=views[destination];
  if(pages[destination])route.pathname=agentPagePath(agent,pages[destination]);
  else if(!view)return null;
  else{route.searchParams.set('tab',view[0]);if(view[1])route.searchParams.set('appView',view[1]);}
  if(session)route.searchParams.set('session_id',session);
  return route.href;
}

// Polls and reconnects must not reopen a dismissed form or erase a credential being typed.
// A pending credential form is session state rather than a one-shot navigation, so it bypasses the revision dispatcher.
export function credentialRequest(snapshot,identity,now=Date.now()){
  let detail=null;
  if(snapshot?.request?.destination==='credential')appViewRequest(snapshot,identity,value=>{detail=value;},now);
  return detail;
}

// The access panel is session state too: it stays open across polls until granted, dismissed or replaced.
export function accessRequest(snapshot,identity){
  const request=snapshot?.request;
  if(!request||request.destination!=='access_grant'||request.actor_id!==identity?.user_id)return null;
  if(typeof request.request_id!=='string'||!/^[a-f0-9]{64}$/.test(request.request_id))return null;
  if(typeof request.session_id!=='string'||!/^[-a-f0-9]{36}$/i.test(request.session_id))return null;
  if(!Number.isSafeInteger(request.grants_revision)||request.grants_revision<0)return null;
  if(typeof request.provider!=='string'||!['github','gitlab'].includes(request.provider))return null;
  const name=request.credential;
  if(typeof name!=='string'||!/^[-A-Za-z0-9_]{1,64}$/.test(name))return null;
  const proposal=request.proposal||{};
  const strings=value=>Array.isArray(value)?value.filter(item=>typeof item==='string'):[];
  return {
    requestId:request.request_id,
    mode:request.mode==='revoke'?'revoke':'request',
    provider:request.provider,
    credential:name,
    account:typeof request.account==='string'?request.account.slice(0,100):'',
    reason:typeof request.reason==='string'?request.reason.slice(0,300):'',
    grantsRevision:request.grants_revision,
    grantId:typeof request.grant_id==='string'&&/^[a-f0-9]{32}$/.test(request.grant_id)?request.grant_id:'',
    reach:typeof request.reach==='string'?request.reach.slice(0,300):'',
    proposal:{
      scopeKind:['account','repos','branch'].includes(proposal.scope_kind)?proposal.scope_kind:'account',
      repos:strings(proposal.repos).slice(0,32),
      repo:typeof proposal.repo==='string'?proposal.repo:'',
      branches:strings(proposal.branches).slice(0,32),
      access:proposal.access==='read_write'?'read_write':'read',
    },
  };
}

// The Allow site panel is session state as well: it stays until allowed, allowed once or dismissed.
export function siteRequest(snapshot,identity){
  const request=snapshot?.request;
  if(!request||request.destination!=='site_allow'||request.actor_id!==identity?.user_id)return null;
  if(typeof request.request_id!=='string'||!/^[a-f0-9]{64}$/.test(request.request_id))return null;
  if(typeof request.host!=='string'||!/^[a-z0-9.-]{1,253}$/.test(request.host))return null;
  return {requestId:request.request_id,host:request.host,reason:typeof request.reason==='string'?request.reason.slice(0,300):'',...(request.visitors_too===true?{visitorsToo:true}:{})};
}

export function createAppViewDispatcher(){
  const revisions=new Map();
  return (snapshot,identity,dispatch,now=Date.now())=>{
    const revision=snapshot?.revision,source=snapshot?.request?.session_id;
    if(!Number.isSafeInteger(revision)||revision<1||typeof source!=='string')return false;
    const key=identity?.user_id+'/'+source;
    if(revision<=(revisions.get(key)||0))return false;
    if(!appViewRequest(snapshot,identity,dispatch,now))return false;
    revisions.set(key,revision);
    if(revisions.size>64)revisions.delete(revisions.keys().next().value);
    return true;
  };
}
