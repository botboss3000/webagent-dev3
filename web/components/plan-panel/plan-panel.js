'use strict';
import {requestTouchVibration} from '../vibrate/vibrate.js';
import {arrived,forgetPayment,paymentNote,rememberPayment} from './payment.js';

// The Plan panel in Manage account and on an agent's Dashboard: the owner's tier and its end
// date, and the money figures only when the billing service has sent a plan summary. The open
// app holds no prices: amounts and what is for sale come from the billing service.
const node=(tag,text='',cls='')=>{const el=document.createElement(tag);if(text)el.textContent=text;if(cls)el.className=cls;return el;};
const dollars=cents=>'$'+(Number(cents)/100).toFixed(2);
const date=seconds=>new Date(seconds*1000).toLocaleDateString(undefined,{year:'numeric',month:'short',day:'numeric'});
const UNAVAILABLE='Billing is unavailable right now';
// How often the balance is read after a payment, and when the wait counts as long, in seconds.
const SOON=3,LATER=15,LONG=60,GIVE_UP=600;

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

function button(bar,label,kind,onClick){
  const el=node('button',label,'btn'+(kind?' btn-'+kind:''));el.type='button';el.style.webkitTapHighlightColor='transparent';
  el.addEventListener('click',event=>{requestTouchVibration(event);onClick(el);});bar.append(el);return el;
}

/** The plan in a few words, for a closed row: text, or {text, warn} when something waits for the person. */
export function planState({plan,billing}){
  const name=plan.name||plan.tier,summary=billing?.configured?billing.summary:null;
  if(!summary)return name;
  if(summary.renewal==='payment_failed')return {text:'Payment failed',warn:true};
  if(summary.owed_cents>0)return {text:dollars(summary.owed_cents)+' owed',warn:true};
  if(summary.allowance_cents>0&&summary.allowance_used_cents<summary.allowance_cents)return `${name}, ${dollars(summary.allowance_used_cents)} of ${dollars(summary.allowance_cents)}`;
  if(summary.credit_cents>0)return `${name}, ${dollars(summary.credit_cents)} credit`;
  return summary.allowance_cents>0?{text:'Allowance used up',warn:true}:name;
}

/**
 * Draw the panel into `host`. `plan` is {tier,name,until,source} (from `/plan` or the
 * Dashboard); `billing` is the `/billing` answer or null (no billing connection, or not the
 * viewer's own plan). `open(body, offer)` asks the app for a one-time link and leaves for it;
 * without it there are no buttons. `notice` stands above the figures (after a payment).
 */
export function renderPlanPanel(host,{plan,billing=null,open=null,notice=null}){
  const list=node('div','','list plan-panel');list.setAttribute('aria-label','Plan');
  const until=plan.until?'Until '+date(plan.until)+(plan.source==='paid'||plan.source==='both'?' (paid)':''):'No end date';
  const timed=plan.tier!=='free'&&plan.tier!=='administrator';
  const summary=billing?.configured?billing.summary:null,has=summary?.allowance_cents>0;
  // A plan that renews has its date in the renewal row; "Until" would say that it stops then.
  row(list,plan.name||plan.tier,tierText(plan.tier),timed&&summary?.renewal!=='renews'?until:null);
  if(summary){
    if(has)row(list,'Monthly allowance',summary.period_ends?'Resets '+date(summary.period_ends)+'.':'',
      dollars(summary.allowance_used_cents)+' of '+dollars(summary.allowance_cents)+' used');
    row(list,'Credit',has?'Used after the allowance. It does not expire.':'Pays for catalog models. It does not expire.',dollars(summary.credit_cents));
    if(summary.owed_cents>0)row(list,'Owed','Your next purchase pays this first.',dollars(summary.owed_cents)).dataset.warn='';
    // Part of the figures above, never extra; a summary from before this figure has none.
    if(summary.ready_cents>0)row(list,'Keeping chats ready between messages','In the last 30 days. Included in the amounts above.',dollars(summary.ready_cents));
    const [title,hint]={renews:['Renews',''],ends:['Plan ends','Cancelled; it stays until then.'],
      payment_failed:['Payment failed','Update your billing details to keep your plan.']}[summary.renewal]||[];
    if(title){const line=row(list,title,hint,summary.renewal_at?date(summary.renewal_at):null);if(summary.renewal==='payment_failed')line.dataset.warn='';}
  }
  host.replaceChildren(...(notice?[notice]:[]),list);
  if(!open||!billing?.configured)return;
  const say=text=>host.append(node('p',text,'ac-hint'));
  if(!billing.connected){say(UNAVAILABLE+'. '+(summary?'The figures above are the last ones it sent. ':'')+'Nothing can be bought until it is back.');return;}
  const status=node('p','','ac-hint plan-status');status.setAttribute('role','status');
  const bar=node('div','','plan-actions');
  const press=(label,kind,body,offer)=>button(bar,label,kind,async el=>{
    const all=[...bar.children];for(const one of all)one.disabled=true;status.textContent='Opening…';
    try{await open(body,offer);status.textContent='';}
    catch(error){(host.querySelector('.plan-status')||status).textContent=error.data?.message||UNAVAILABLE+'.';}
    finally{for(const one of all)one.disabled=false;if(el.isConnected)el.focus();}
  });
  if(summary?.purchases_blocked)say('Buying is paused for this account. Contact the administrator.');
  // Someone who has a plan changes it in the billing details.
  else for(const offer of billing.offers)if(offer.kind!=='plus'||plan.tier==='free')press(offer.label,offer.kind==='plus'?'primary':'',{offer:offer.code},offer);
  press('Billing details','',{details:true},null);
  host.append(bar,status);
  if(billing.test_mode)say('Billing is in test mode: no real money is taken.');
}

/** The signed-in person's own plan and billing. */
export async function loadOwnPlan(request){
  const [plan,billing]=await Promise.all([request('/plan'),request('/billing').catch(error=>{
    // No billing routes in this build, or billing refused for this sign-in: no connection.
    if(error.status===404||error.status===403)return null;throw error;})]);
  return {plan,billing};
}

/** What the return from a payment page says: [title, text], and whether it still waits. */
function returned(note,own){
  if(note.kind==='details')return null;
  const summary=own.billing?.summary,waited=Date.now()/1000-(note.paid||0);
  if(arrived(note,own))return {done:true,title:'Payment received',text:note.kind==='plus'?`You are on ${own.plan.name||own.plan.tier} now.`
    :summary.credit_cents>0?`Your credit is ${dollars(summary.credit_cents)} now.`:'It went towards what you owed.'};
  if(!note.paid)return {done:true,title:'Payment not completed',text:'Nothing was added to your account. If you did pay, open this page again in a few minutes.'};
  if(note.kind==='unknown')return {wait:LATER,title:'Thank you',text:'The figures below change by themselves once your payment is confirmed.'};
  if(waited<LONG)return {wait:SOON,busy:true,title:'Confirming your payment…',text:'Your new balance shows here in a moment.'};
  return {wait:LATER,title:'Your payment is taking longer than usual',text:'The balance changes by itself once it is confirmed. You can leave this page, and there is no need to pay again.'};
}

function noticeCard({title,text},chat){
  const card=node('div','','plan-notice'),words=node('div','','plan-notice-text');card.setAttribute('role','status');
  words.append(node('strong',title),node('p',text));card.append(words);
  if(chat){const back=node('a','Back to the chat','btn');back.href='/app?session_id='+encodeURIComponent(chat);card.append(back);}
  return card;
}

/**
 * The Plan row of Manage account: the panel with its buttons and, back from a payment page, what
 * became of the payment, read again until it shows. `user` is the signed-in person's id; `changed`
 * is called when the figures did. Returns what stops the reading.
 */
export async function mountOwnPlan(host,{request,user,changed=()=>{}}){
  let own=await loadOwnPlan(request),timer=0,stopped=false,said='';
  const open=async(body,offer)=>{
    try{
      const {url}=await request('/billing/link','POST',body);
      if(stopped)return;
      rememberPayment(user,offer,own);location.assign(url);
    }catch(error){
      // Billing sells something else now: show that, and the panel says why the button went away.
      if(error.data?.error==='unknown_offer'){const fresh=await loadOwnPlan(request).catch(()=>null);if(fresh&&!stopped){own=fresh;draw();}}
      throw error;
    }
  };
  const draw=()=>{
    const note=paymentNote(user),state=note&&returned(note,own);
    said=JSON.stringify([own,state]);
    // Nothing is sold while a payment is being confirmed, so nobody pays twice.
    renderPlanPanel(host,{...own,open:state?.busy?null:open,notice:state?noticeCard(state,note.chat):null});
    if(note&&(!state||state.done))forgetPayment();
    wait(note,state);
  };
  const wait=(note,state)=>{
    clearTimeout(timer);
    if(state?.wait&&Date.now()/1000-note.paid<GIVE_UP)timer=setTimeout(again,state.wait*1000);
  };
  const again=async()=>{
    const fresh=await loadOwnPlan(request).catch(()=>own);
    if(stopped)return;
    const moved=JSON.stringify(fresh)!==JSON.stringify(own);
    own=fresh;
    const note=paymentNote(user),state=note&&returned(note,own);
    // Drawn again only when something differs: a button in use keeps its focus.
    if(JSON.stringify([own,state])===said)wait(note,state);else draw();
    if(moved)changed();
  };
  draw();
  return ()=>{stopped=true;clearTimeout(timer);};
}
