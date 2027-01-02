import { el, request, button, openAccountManager } from './support.js';
import { confirmDialog } from '../../../components/confirm-dialog/confirm-dialog.js';
import { guestLogSection } from './guest-log.js';
import { usersBilling } from './billing.js';
import { clientPeopleSection } from './client-people.js';
const askAppoint=account=>confirmDialog({title:'Appoint '+account.username+' as an App Administrator?',text:'App Administrators can change every account and setting of this app.',approveLabel:'Appoint'});
export async function mountUsers(host){
  const status=el('p','members-loading','Loading users…');status.setAttribute('role','status');host.replaceChildren(status);
  try{
    const [data,tiers,me]=await Promise.all([request('/admin/access/accounts'),request('/admin/access/tiers'),fetch('/api/v3/auth/me').then(r=>r.json())]);
    const billing=await usersBilling(data,tiers.order);
    host.replaceChildren();host.append(button('Refresh',()=>mountUsers(host)),status,el('p','members-empty','Restrict stops an account from using the app and also stops its agents from serving anyone else, until it is authorized again.'),guestLogSection(),clientPeopleSection());status.textContent='';
    for(const [title,filter] of [['Admins',a=>a.role==='administrator'],['Users',a=>a.role==='user'],['Anonymous',a=>a.role==='guest']]){
      const section=el('section','members-section');section.append(el('div','members-policy-title',title));
      const rows=data.accounts.filter(filter);if(!rows.length){section.append(el('p','members-empty','No '+title.toLowerCase()+' yet.'));host.append(section);continue;}
      const wrap=el('div','members-table-wrap'),table=el('table','members-table');
      const head=el('thead'),tr=el('tr');for(const label of ['User','Experience','Sessions','Messages','Last login','Status','Actions'])tr.append(el('th','',label));head.append(tr);table.append(head);const tbody=el('tbody');table.append(tbody);
      for(const account of rows){
        const row=el('tr'),name=el('td');name.append(el('div','members-user-name',account.profile?.display_name||account.username),el('div','members-user-sub',account.username));if(account.role!=='guest')name.append(emailLine(account));
        const damaged=[account.profile?.unreadable&&'profile',account.session_count===null&&'chats'].filter(Boolean);if(damaged.length)name.append(el('div','members-user-sub members-damaged','Damaged: '+damaged.join(', ')));row.append(name);
        const tierCell=el('td'),select=el('select','ac-input ac-config-sel');select.setAttribute('aria-label','Tier for '+account.username);
        for(const tier of tiers.tiers){if(tier.id==='anonymous'&&account.role!=='guest')continue;const option=el('option','',tier.name||tier.id);option.value=tier.id;select.append(option);}select.value=account.tier_id;select.disabled=account.user_id==='admin'||account.role==='guest';tierCell.append(select);
        if(canEnd(tiers.order,account.tier_id))tierCell.append(endDate(account,(until,control)=>save({tier_until:until},control)));
        const monthly=billing.monthly(account);if(monthly)tierCell.append(monthly);
        row.append(tierCell);
        row.append(el('td','members-num',String(account.session_count??'—')),el('td','members-num',String(account.message_count??'—')),el('td','',account.profile?.last_login_at?new Date(account.profile.last_login_at*1000).toLocaleString():'—'),el('td','members-status',account.status));
        const actions=el('td','members-actions');row.append(actions);
        async function save(patch,control){control.disabled=true;status.textContent='Saving…';try{await request('/admin/access/accounts/'+encodeURIComponent(account.user_id),'PUT',{expected_revision:account.access_revision,status:account.status,tier_id:account.tier_id,tier_until:account.tier_until??null,...patch});await mountUsers(host);}catch(e){status.textContent=e.message;control.disabled=false;select.value=account.tier_id;}}
        select.onchange=async()=>{const appoint=select.value==='administrator'&&account.tier_id!=='administrator';if(appoint&&!await askAppoint(account)){select.value=account.tier_id;return;}save({tier_id:select.value,tier_until:null},select);};
        if(account.user_id!==me.user_id&&account.user_id!=='admin'){
          const access=button(account.status==='active'?'Restrict':'Authorize',()=>save({status:account.status==='active'?'suspended':'active'},access));if(account.status==='active')access.title='Also stops this account\'s agents from serving anyone else';actions.append(access);
          if(account.role!=='guest'){const role=button(account.role==='administrator'?'Remove admin':'Make admin',async()=>{if(await(account.role==='administrator'?confirmDialog({title:'End the App Administrator appointment of '+account.username+'?',text:'The account moves to the Free level.',approveLabel:'Remove admin',danger:true}):askAppoint(account)))save({tier_id:account.tier_id==='administrator'?'free':'administrator',tier_until:null},role);});actions.append(role);}
        }
        if(account.email?.verified){const reset=button('Send password reset',async()=>{reset.disabled=true;status.textContent='Sending…';try{const data=await request('/admin/access/accounts/'+encodeURIComponent(account.user_id)+'/password-reset','POST',{});status.textContent=data.message||'Sent';}catch(e){status.textContent=e.message;}reset.disabled=false;});actions.append(reset);}
        // Help for someone locked out by a lost or someone else's passkey or authenticator:
        // every text that tells people to ask the administrator leads here.
        // Same rows as the two controls above: never one's own account (Manage account asks for a
        // fresh proof) and never the original administrator's (recovered on the server); the server
        // refuses both too, and answers when there is nothing to remove.
        if(account.role!=='guest'&&account.user_id!==me.user_id&&account.user_id!=='admin'){const factors=button('Remove passkeys & authenticator',async()=>{if(!await confirmDialog({title:'Remove every passkey and the authenticator app of '+account.username+'?',text:'Do this only after confirming who they are outside the app. All their sign-ins end, and they are told.\n\nAfterwards only the password opens this account: if they do not know it and have no confirmed email address, nobody can let them back in.',approveLabel:'Remove',danger:true}))return;factors.disabled=true;status.textContent='Removing…';try{await request('/admin/access/accounts/'+encodeURIComponent(account.user_id)+'/second-factors','DELETE');status.textContent='Removed. '+account.username+' signs in with the password and can add new ones.';}catch(e){status.textContent=e.message;}factors.disabled=false;});actions.append(factors);}
        if(account.role!=='guest'&&account.status==='active')actions.append(button('Message this user',()=>{window.location.hash='#/admin/messages/to/'+encodeURIComponent(account.user_id);}));
        const manage=button('Profile & sign-ins',()=>openAccountManager(account,host,status));actions.append(manage);
        // Administrators and guests are never charged, so there is nothing to decide for them.
        if(account.role==='user')actions.append(button('Catalog & billing',()=>billing.openPanel(account,host,()=>mountUsers(host))));
        tbody.append(row);
      }
      wrap.append(table);section.append(wrap);host.append(section);
    }
    if(data.unreadable?.length){
      const section=el('section','members-section');section.append(el('div','members-policy-title','Cannot be read'),el('p','members-empty','The records of these accounts are damaged. They stay closed, and nothing can be changed here, until the record is repaired on the server.'));
      for(const id of data.unreadable)section.append(el('p','members-user-sub members-unreadable',id));
      host.append(section);
    }
  }catch(e){status.textContent='Users unavailable: '+e.message;}
}
// Whether a tier can be given an end date: ranked above Free and below Administrator (the
// server checks the same rule); an ended tier returns the account to Free.
function canEnd(order,tier){const rank=order.indexOf(tier),free=order.indexOf('free');return tier!=='administrator'&&rank>=0&&free>=0&&rank<free;}
// The tier's optional end date: a date field (the tier ends after that day, local time) and a
// button that removes it; `save(untilSeconds|null, control)` stores the change.
function endDate(account,save){
  const wrap=el('div','members-tier-end'),label=el('label','members-user-sub','Ends'),input=el('input','ac-input members-tier-end-date');
  input.type='date';input.setAttribute('aria-label','Tier end date for '+account.username);
  if(account.tier_until){const d=new Date(account.tier_until*1000);input.value=d.getFullYear()+'-'+String(d.getMonth()+1).padStart(2,'0')+'-'+String(d.getDate()).padStart(2,'0');}
  input.onchange=()=>{if(!input.value)return save(null,input);const [y,m,d]=input.value.split('-').map(Number);save(Math.floor(new Date(y,m-1,d,23,59,59).getTime()/1000),input);};
  label.append(input);wrap.append(label);
  if(account.tier_until){const clear=button('No end',()=>save(null,clear));wrap.append(clear);}
  return wrap;
}
// The account's email: masked and tagged verified, with a Show button that asks the server
// for the full address (the server records each Show as an event).
function emailLine(account){
  const line=el('div','members-user-sub');
  if(!account.email?.verified){line.textContent='No verified email';return line;}
  const text=el('span','',account.email.masked+' (verified)');line.append(text,' ');
  const show=button('Show',async()=>{show.disabled=true;try{const data=await request('/admin/access/accounts/'+encodeURIComponent(account.user_id)+'/email');text.textContent=(data.email||'—')+' (verified)';show.remove();}catch(error){text.textContent=error.message;show.disabled=false;}});
  line.append(show);return line;
}
