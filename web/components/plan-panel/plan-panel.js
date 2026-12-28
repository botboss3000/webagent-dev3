'use strict';
import {requestTouchVibration} from '../vibrate/vibrate.js';

// The Plan panel on the Profile page and on an agent's Dashboard: the owner's tier and its end
// date, and the money figures only when the billing service has sent a plan summary. The open
// app holds no prices: amounts and what is for sale come from the billing service.
const node=(tag,text='',cls='')=>{const el=document.createElement(tag);if(text)el.textContent=text;if(cls)el.className=cls;return el;};
const dollars=cents=>'$'+(Number(cents)/100).toFixed(2);
const date=seconds=>new Date(seconds*1000).toLocaleDateString(undefined,{year:'numeric',month:'short',day:'numeric'});
const UNAVAILABLE='Billing is unavailable right now';

/** What each tier means for the server's allowance, in owner-facing words. */
function tierText(tier){
  if(tier==='administrator')return 'No plan limits.';
  if(tier==='free')return 'A smaller server allowance that may be slowed when the server is busy.';
  return 'A larger server allowance; your agents\' runs go first when the server is busy.';
}

/** One row of the shared List look: title, hint below it, value on the right. */
function row(list,title,hint,value){
  const item=node('div','','list-row list-item-static plan-row'),label=node('span','','list-text');
  label.append(node('span',title,'list-title'));if(hint)label.append(node('span',hint,'list-hint'));
  item.append(label);if(value!=null)item.append(node('span',value,'plan-value'));list.append(item);return item;
}

/**
 * Draw the panel into `host`. `plan` is {tier,name,until,source} (from `/plan` or the
 * Dashboard); `billing` is the `/billing` answer or null (no billing connection, or not the
 * viewer's own plan). With `actions`, purchase and billing-details buttons are shown while billing
 * is connected; each asks the app for a one-time link and opens it. `request` throws errors that
 * carry the answer as `data`: its `message` is what the person reads.
 */
export function renderPlanPanel(host,{plan,billing=null,request=null,actions=false}){
  const list=node('div','','list plan-panel');list.setAttribute('aria-label','Plan');
  const until=plan.until?'Until '+date(plan.until)+(plan.source==='paid'||plan.source==='both'?' (paid)':''):'No end date';
  const timed=plan.tier!=='free'&&plan.tier!=='administrator';
  row(list,plan.name||plan.tier,tierText(plan.tier),timed?until:null);
  const summary=billing?.configured?billing.summary:null;
  if(summary){
    if(summary.allowance_cents>0)row(list,'Monthly allowance',summary.period_ends?'Resets '+date(summary.period_ends):'',
      dollars(summary.allowance_used_cents)+' of '+dollars(summary.allowance_cents)+' used');
    row(list,'Credit','Used after the allowance.',dollars(summary.credit_cents));
    if(summary.owed_cents>0)row(list,'Owed','Your next purchase pays this first.',dollars(summary.owed_cents));
    const [title,hint]={renews:['Renews',''],ends:['Plan ends','Cancelled; it stays until then.'],
      payment_failed:['Payment failed','Update your billing details to keep your plan.']}[summary.renewal]||[];
    if(title)row(list,title,hint,summary.renewal_at?date(summary.renewal_at):null);
  }
  host.replaceChildren(list);
  if(!actions||!billing?.configured||!request)return;
  const status=node('p','','ac-hint plan-status');status.setAttribute('role','status');
  if(!billing.connected){status.textContent=UNAVAILABLE+'.';host.append(status);return;}
  const offers=summary?.purchases_blocked?[]:billing.offers;
  const open=async(body,button)=>{
    button.disabled=true;status.textContent='Opening…';
    try{const {url}=await request('/billing/link','POST',body);status.textContent='';location.assign(url);}
    catch(error){
      const message=error.data?.message||UNAVAILABLE+'.';status.textContent=message;
      // Billing sells something else now: show that, and say why the button went away.
      if(error.data?.error==='unknown_offer'){
        const fresh=await request('/billing').catch(()=>null);
        if(fresh&&status.isConnected){renderPlanPanel(host,{plan,billing:fresh,request,actions});host.querySelector('.plan-status').textContent=message;}
      }
    }
    finally{button.disabled=false;}
  };
  const button=(bar,label,kind,onClick)=>{const el=node('button',label,'btn'+(kind?' btn-'+kind:''));el.type='button';el.style.webkitTapHighlightColor='transparent';
    el.addEventListener('click',event=>{requestTouchVibration(event);onClick(el);});bar.append(el);return el;};
  const buy=(bar,offer,kind)=>button(bar,offer.label,kind,el=>open({offer:offer.code},el));
  const bar=node('div','','plan-actions'),choices=node('div','','plan-actions plan-credits');choices.hidden=true;
  if(plan.tier==='free')for(const offer of offers.filter(offer=>offer.kind==='plus'))buy(bar,offer,'primary');
  const credits=offers.filter(offer=>offer.kind==='credit');
  for(const offer of credits)buy(choices,offer);
  if(credits.length){
    const more=button(bar,'Buy credits','',()=>{choices.hidden=!choices.hidden;more.setAttribute('aria-expanded',String(!choices.hidden));});
    more.setAttribute('aria-expanded','false');
  }
  button(bar,'All billing details','',el=>open({details:true},el));
  host.append(bar,choices);
  if(billing.test_mode)host.append(node('p','Billing is in test mode: no real money is taken.','ac-hint'));
  if(summary?.purchases_blocked)host.append(node('p','Buying is paused for this account. Contact the administrator.','ac-hint'));
  host.append(status);
}

/** The signed-in person's own plan and billing, as the Profile page reads them on open. */
export async function loadOwnPlan(request){
  const [plan,billing]=await Promise.all([request('/plan'),request('/billing').catch(error=>{
    // No billing routes in this build, or billing refused for this sign-in: no connection.
    if(error.status===404||error.status===403)return null;throw error;})]);
  return {plan,billing};
}
