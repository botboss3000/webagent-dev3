// Locates guarded mode confirmations and pending run-approval cards in the composer
// One composer surface for confirmations issued by chat controls and the runtime.
// Mount composer confirmation slots; decisions remain caller-owned guarded callbacks.
// All chat notices use these card and action primitives, including notices owned by other controllers.
export function createChatActionButton({label,kind='neutral',run,title,disabled=false},{documentObject=globalThis.document,guard=fn=>fn}={}) {
  const button=documentObject.createElement('button');button.type='button';
  button.className='chat-action-action chat-action-'+kind;button.textContent=label;
  button.disabled=disabled;if(title)button.title=title;button.onclick=guard(run);return button;
}
// Raw code surface: a capped, internally scrolling <pre> with a Copy control pinned to its top-right corner.
// The control only reads text that is already rendered; it never changes what an action does.
export function createCodeBlock(text,{documentObject=globalThis.document}={}) {
  const wrap=documentObject.createElement('div');wrap.className='chat-action-code';
  const pre=documentObject.createElement('pre');pre.textContent=text;
  const copy=documentObject.createElement('button');copy.type='button';copy.className='chat-action-copy';
  const label=value=>{copy.textContent=value;copy.title=value==='Copy'?'Copy code':value;copy.setAttribute('aria-label',copy.title);};label('Copy');
  let reset=null;
  copy.onclick=async event=>{
    event?.preventDefault?.();event?.stopPropagation?.();
    let ok=true;try{await writeClipboard(pre.textContent,documentObject);}catch{ok=false;}
    label(ok?'Copied':'Copy failed');clearTimeout(reset);reset=setTimeout(()=>label('Copy'),1600);
  };
  wrap.append(pre,copy);return {wrap,pre,copy};
}
// Clipboard API first; the hidden-textarea fallback covers non-secure origins and older mobile browsers.
async function writeClipboard(text,documentObject) {
  const clipboard=globalThis.navigator?.clipboard;
  if(clipboard?.writeText&&globalThis.isSecureContext!==false){try{return await clipboard.writeText(text);}catch{}}
  const area=documentObject.createElement('textarea');area.value=text;area.setAttribute('readonly','');
  area.style.cssText='position:fixed;top:0;left:0;opacity:0;pointer-events:none';
  documentObject.body.append(area);area.select();let ok=false;
  try{ok=documentObject.execCommand('copy');}finally{area.remove();}
  if(!ok)throw Error('Copy failed');
}
// Render inert text and caller-owned detail content; callbacks retain their original authority checks.
export function createChatAction({title,message,details,body,actions=[],keepOrder=false,documentObject=globalThis.document,guard=fn=>fn}) {
  const node=documentObject.createElement('section');node.className='chat-action';
  node.setAttribute('role','group');node.setAttribute('aria-label',title);
  const heading=documentObject.createElement('div');heading.className='chat-action-heading';
  const label=documentObject.createElement('strong');label.textContent=title;heading.append(label);
  if(details)heading.append(details.toggle);node.append(heading);
  if(message!=null){const text=documentObject.createElement('p');text.className='chat-action-message';text.textContent=message;node.append(text);}
  if(details)node.append(details.body);if(body)node.append(body);
  // Every card's buttons sit on one row at the card's right edge, each its own width, the main act
  // (the approve-kind action) last so it is the right-most. A row wider than the card scrolls
  // sideways and starts scrolled to its end, so the main act shows first and the other choices are a
  // swipe away. `keepOrder` keeps the given order (a card whose main act must not sit where another
  // card's main act was).
  const lead=actions.length>1&&!keepOrder?actions.findIndex(item=>item.kind==='approve'):-1;
  const buttons=documentObject.createElement('div');buttons.className='chat-action-actions';
  const ordered=lead<0?actions:[...actions.filter((_,index)=>index!==lead),actions[lead]];
  ordered.forEach(item=>buttons.append(createChatActionButton(item,{documentObject,guard})));
  node.append(buttons);
  if(typeof globalThis.ResizeObserver==='function'){
    let moved=false;buttons.addEventListener?.('pointerdown',()=>{moved=true;},{passive:true});
    new globalThis.ResizeObserver(()=>{if(!moved&&buttons.scrollWidth>buttons.clientWidth)buttons.scrollLeft=buttons.scrollWidth;}).observe(buttons);
  }
  return node;
}
// Shared notices for any page: shown above the chat composer while it is on screen,
// otherwise in a floating stack. A key replaces its earlier notice; actions close
// the notice when they succeed and show their error otherwise. A notice with actions stays until it
// is used or dismissed, and an action's error keeps it open, so neither vanishes before it is read.
export function showNotification({key,title,message='',actions=[],timeout=10000,documentObject=globalThis.document}) {
  const panel=documentObject.getElementById('chat-action-panel');
  let host=panel?.closest('#composer')?.getClientRects().length?panel:documentObject.getElementById('app-notifications');
  if(!host){host=documentObject.createElement('div');host.id='app-notifications';host.setAttribute('aria-live','polite');documentObject.body.append(host);}
  const chatMount=typeof documentObject.querySelector==='function'?documentObject.querySelector('[data-chat-mount]'):null;
  if(chatMount){host.setAttribute('data-palette','');for(const p of ['--bg-0','--fg-1','--brand','--palette-lift','--palette-tint','--palette-border','--palette-muted','--font-sans','--font-mono','--font-scale']){const v=chatMount.style.getPropertyValue(p);if(v)host.style.setProperty(p,v);else host.style.removeProperty(p);}}
  if(key)for(const old of documentObject.querySelectorAll('[data-notification-key]'))if(old.dataset.notificationKey===key)old.remove();
  let timer=null,node=null;
  const close=()=>{clearTimeout(timer);node?.remove();};
  const wrap=item=>({...item,run:async()=>{
    try{await item.run();close();}catch(error){clearTimeout(timer);const text=node.querySelector('.chat-action-message');text.textContent=error?.message||'Action failed';text.setAttribute('role','alert');}
  }});
  node=createChatAction({title,message,documentObject,actions:[...actions.map(wrap),{label:'Dismiss',kind:'neutral',run:close}]});
  node.setAttribute('role','status');if(key)node.dataset.notificationKey=key;
  host.append(node);
  if(timeout&&!actions.length)timer=setTimeout(close,timeout);
  return {close};
}
export function mountChatActionPanel({root,guard,request,note}) {
  const host=root.querySelector('#chat-action-panel');
  const modeSlot=document.createElement('div');
  const toolSlot=document.createElement('div');
  host.append(modeSlot,toolSlot);
  let finishMode=null;
  // Keyed run/approval cards. A refresh with unchanged display data keeps the same nodes, so text
  // selection, scroll position, focus and typed recovery input survive the frequent run polls.
  const runCards=new Map(),toolCards=new Map();let cycle=null;
  function carryInput(from,to){
    const pairs=(selector)=>[from.querySelectorAll?.(selector)||[],to.querySelectorAll?.(selector)||[]];
    const [oldText,newText]=pairs('textarea');for(let i=0;i<Math.min(oldText.length,newText.length);i++)if(oldText[i].value)newText[i].value=oldText[i].value;
    const [oldPre,newPre]=pairs('pre');for(let i=0;i<Math.min(oldPre.length,newPre.length);i++)newPre[i].scrollTop=oldPre[i].scrollTop;
  }
  function holdsSelection(node){
    try{
      const selection=globalThis.getSelection?.();
      if(!selection||selection.isCollapsed||!selection.rangeCount)return false;
      return !!node.contains?.(selection.anchorNode)||!!node.contains?.(selection.focusNode);
    }catch{return false;}
  }
  function upsert(slot,cards,kind,key,sig,build){
    if(!cycle){const node=build();slot.append(node);return node;}
    cycle[kind].add(key);const prior=cards.get(key);let node=prior?.node;
    // While the user is highlighting text inside a card, defer its rebuild; the stored signature stays old,
    // so the next refresh after the selection ends applies the change.
    const holding=prior&&node.isConnected&&prior.sig!==sig&&holdsSelection(node);
    if(!holding&&(!prior||prior.sig!==sig||!node.isConnected)){
      const next=build();if(prior&&node.isConnected){carryInput(node,next);node.replaceWith(next);}
      node=next;cards.set(key,{sig,node});
    }
    const last=cycle.last[kind],before=last?last.nextSibling:slot.firstChild;
    if(before!==node)slot.insertBefore(node,before||null);
    cycle.last[kind]=node;return node;
  }
  // A refresh brackets its showRun/showTool calls; cards not shown again are removed at the end.
  function beginRuns(){cycle={runs:new Set(),tools:new Set(),last:{runs:null,tools:null}};}
  function endRuns(){
    const done=cycle;cycle=null;if(!done)return;
    for(const [key,entry] of runCards)if(!done.runs.has(key)){entry.node.remove();runCards.delete(key);}
    for(const [key,entry] of toolCards)if(!done.tools.has(key)){entry.node.remove();toolCards.delete(key);}
    pendingApprovals=toolCards.size>0;syncReport();fitRoom();
  }
  // Cap each action card to the room left between the chat header and the composer bar after the notices
  // strip's other rows. CSS takes the tighter of this and 35dvh; the card scrolls inside its own border.
  // The value does not depend on the card's own height, so re-measuring on resize converges.
  const band=host.closest?.('.chat-footer-notices');
  function fitRoom(){
    try{
      const pill=root.querySelector('#composer .composer-surface'),header=root.querySelector('#chat-header');
      if(!band?.style?.setProperty||!pill?.getBoundingClientRect)return;
      const top=header?.getBoundingClientRect?Math.max(0,header.getBoundingClientRect().bottom):0;
      const other=Math.max(0,(band.getBoundingClientRect?.().height||0)-(host.getBoundingClientRect?.().height||0));
      const room=Math.max(120,Math.floor(pill.getBoundingClientRect().top-top-other-24))+'px';
      if(band.style.getPropertyValue?.('--chat-action-room')!==room)band.style.setProperty('--chat-action-room',room);
    }catch{}
  }
  const roomObserver=typeof ResizeObserver==='function'&&band?new ResizeObserver(()=>fitRoom()):null;
  try{
    // The composer rebuilds its bar, so watch the composer itself rather than the bar.
    const composer=band?.closest?.('#composer'),panel=band?.closest?.('#chat-panel');
    if(roomObserver&&composer?.nodeType===1)roomObserver.observe(composer);
    if(roomObserver&&panel?.nodeType===1)roomObserver.observe(panel);
    if(roomObserver&&band?.nodeType===1)roomObserver.observe(band);
  }catch{}
  globalThis.visualViewport?.addEventListener?.('resize',fitRoom);fitRoom();

  // On a phone the composer hides while a field here is typed in. A press on a button keeps that field
  // focused: the composer coming back mid-press would move the button away from under the finger.
  host.addEventListener?.('mousedown',event=>{
    if(event.target.closest?.('button')&&document.activeElement?.matches?.('input,textarea,select')&&host.contains(document.activeElement))event.preventDefault();
  });

  // Bind the common renderers to this panel's interaction guard.
  const action=(label,kind,run)=>createChatActionButton({label,kind,run},{guard});
  const card=options=>createChatAction({...options,guard});
  let pendingApprovals=false;
  const runSlot=document.createElement('div');host.append(runSlot);
  // A send that was refused or exhausted its automatic retries (no `retry`: sending the same again cannot work); kept apart from run cards, which refresh constantly.
  const sendSlot=document.createElement('div');host.append(sendSlot);
  function showSendError({message,retry}){
    const node=card({title:'Message not sent',message,actions:[...(retry?[{label:'Retry',kind:'approve',run:async()=>{clearSendError();await retry();}}]:[]),{label:'Dismiss',kind:'neutral',run:clearSendError}]});
    node.setAttribute('role','alert');sendSlot.replaceChildren(node);
  }
  function clearSendError(){sendSlot.replaceChildren();}
  // A private credential form owned by this conversation. It is rebuilt from session state, so it follows
  // the session across devices and session switches; the value goes only to the nonce-bound vault endpoint.
  const credentialSlot=document.createElement('div');host.append(credentialSlot);let credentialKey='',credentialSaved=false;
  // What the page around this chat says before a person gives it a secret or access (root.secretWarning, web/handover/).
  function secretWarning(){
    if(!root.secretWarning)return [];
    const text=document.createElement('p');text.className='chat-action-warning';text.textContent=root.secretWarning;return [text];
  }
  function clearCredential(){credentialSlot.replaceChildren();credentialKey='';credentialSaved=false;}
  function showCredential(detail,session){
    if(!detail){if(!credentialSaved)clearCredential();return;}
    const key=session+':'+detail.requestId;if(key===credentialKey)return; // Keep a value being typed across polls.
    credentialKey=key;credentialSaved=false;
    const endpoint='/core/vault/'+encodeURIComponent(session)+'/'+encodeURIComponent(detail.name);
    const title=detail.label||'Private credential';
    const body=document.createElement('form');body.className='chat-action-credential';
    const where=document.createElement('p');where.className='chat-action-message';
    if(detail.createUrl){
      const link=document.createElement('a');link.href=detail.createUrl;link.target='_blank';link.rel='noopener noreferrer';
      const url=new URL(detail.createUrl);link.textContent=url.host+(url.pathname==='/'?'':url.pathname);
      where.append(document.createTextNode('Create it at '),link,document.createTextNode(', then paste it here.'));
    }else where.textContent='Paste the value for '+new URL(detail.origin).host+'.';
    // The privacy note expands inside the card behind an info toggle so the card stays compact.
    const note=document.createElement('p');note.id='chat-action-note-'+detail.requestId.slice(0,12);note.className='chat-action-note';note.hidden=true;
    // The same shield, larger, marks the note as security information.
    const noteShield=document.createElement('span');noteShield.className='chat-action-secure';noteShield.setAttribute('aria-hidden','true');
    const noteText=document.createElement('span');noteText.textContent='Only you see this value. It is stored privately in your vault, and the agent receives status only, never the value itself.';
    note.append(noteShield,noteText);
    const info=document.createElement('button');info.type='button';info.className='chat-action-info';info.textContent='i';info.setAttribute('aria-label','Who can see this value');
    info.setAttribute('aria-controls',note.id);info.setAttribute('aria-expanded','false');
    info.onclick=()=>{note.hidden=!note.hidden;info.setAttribute('aria-expanded',String(!note.hidden));};
    where.append(document.createTextNode(' '),info);
    body.append(...secretWarning());
    const input=document.createElement('input');input.type='password';input.autocomplete='off';input.required=true;input.maxLength=8192;input.dataset.secret='true';input.setAttribute('aria-label',title);
    const status=document.createElement('p');status.className='chat-action-message';status.setAttribute('role','status');status.setAttribute('aria-live','polite');
    body.append(where,note,input,status);
    const save=async()=>{
      if(!input.value)return input.focus();
      status.textContent='Saving…';
      try{await request(endpoint,'POST',{request_id:detail.requestId,expected_revision:detail.revision,value:input.value});}
      catch(error){input.value='';status.textContent=error.message;return;}
      input.value='';credentialSaved=true;
      credentialSlot.replaceChildren(card({title:title+' saved',message:'Saved privately. The agent continues by itself.',actions:[{label:'Dismiss',kind:'neutral',run:clearCredential}]}));
    };
    body.onsubmit=guard(async event=>{event.preventDefault();await save();});
    const node=card({title,body,actions:[
      {label:'Save',kind:'approve',run:save},
      // Dismiss clears the request server-side, so the card disappears on every device.
      {label:'Dismiss',kind:'neutral',run:async()=>{await request(endpoint,'DELETE',{request_id:detail.requestId});clearCredential();}}
    ]});
    // A shield marks the private vault form apart from ordinary approval cards.
    const shield=document.createElement('span');shield.className='chat-action-secure';shield.setAttribute('role','img');shield.setAttribute('aria-label','Private vault input');
    const heading=node.querySelector('.chat-action-heading');heading.insertBefore(shield,heading.children[0]);
    credentialSlot.replaceChildren(node);
  }
  // The user's access-grant panel: the agent proposes a reach, the user decides. It is session
  // state like the credential form, so it follows the session across devices and polls.
  const accessSlot=document.createElement('div');host.insertBefore(accessSlot,credentialSlot);let accessKey='',accessSaved=false;
  function clearAccess(){accessSlot.replaceChildren();accessKey='';accessSaved=false;}
  function showAccess(detail,session){
    if(!detail){if(!accessSaved)clearAccess();return;}
    const key=session+':'+detail.requestId;if(key===accessKey)return;
    accessKey=key;accessSaved=false;
    const endpoint='/git-hosts/grants';
    const provider=detail.provider==='gitlab'?'GitLab':'GitHub';
    const title=detail.mode==='revoke'?'Remove '+provider+' access':provider+' access';
    const body=document.createElement('form');body.className='chat-action-access';
    const status=document.createElement('p');status.className='chat-action-message';status.setAttribute('role','status');status.setAttribute('aria-live','polite');
    const split=value=>value.split(/[\s,]+/).map(item=>item.trim()).filter(Boolean).slice(0,32);
    if(detail.mode==='revoke'){
      const where=document.createElement('p');where.className='chat-action-message';
      where.textContent='Remove this access: '+(detail.reach||'the chosen reach')+'. The agent loses it at once and must ask again.';
      body.append(where,status);
      const confirm=async()=>{
        status.textContent='Removing…';
        try{await request(endpoint+'/'+encodeURIComponent(detail.grantId),'DELETE',{session,request_id:detail.requestId});}
        catch(error){status.textContent=error.message;return;}
        accessSaved=true;
        accessSlot.replaceChildren(card({title:provider+' access removed',message:'The agent is told and continues by itself.',actions:[{label:'Dismiss',kind:'neutral',run:clearAccess}]}));
      };
      body.onsubmit=guard(async event=>{event.preventDefault();await confirm();});
      const node=card({title,body,actions:[
        {label:'Remove access',kind:'deny',run:confirm},
        {label:'Cancel',kind:'neutral',run:async()=>{await request(endpoint+'/dismiss','POST',{session,request_id:detail.requestId}).catch(()=>{});clearAccess();}},
      ]});
      accessSlot.replaceChildren(node);
      return;
    }
    const reason=document.createElement('p');reason.className='chat-action-message';
    reason.textContent='The agent asks: “'+(detail.reason||'access to your repositories')+'”';
    const group=(labelText)=>{
      const field=document.createElement('fieldset');field.className='chat-action-access-group';
      const legend=document.createElement('legend');legend.textContent=labelText;field.append(legend);return field;
    };
    const choice=(name,value,text,checked)=>{
      const label=document.createElement('label');label.className='chat-action-access-choice';
      const input=document.createElement('input');input.type='radio';input.name=name;input.value=value;input.checked=checked;
      const span=document.createElement('span');span.textContent=text;label.append(input,span);return label;
    };
    const reach=group('Reach');
    reach.append(choice('reach','account','All repositories this token can reach',detail.proposal.scopeKind==='account'),
      choice('reach','repos','Only these repositories',detail.proposal.scopeKind==='repos'),
      choice('reach','branch','Only these branches of one repository',detail.proposal.scopeKind==='branch'));
    const repos=document.createElement('input');repos.type='text';repos.maxLength=2000;repos.value=detail.proposal.repos.join(', ');repos.placeholder='owner/repo, owner/other';
    repos.setAttribute('aria-label','Repositories');
    const repo=document.createElement('input');repo.type='text';repo.maxLength=201;repo.value=detail.proposal.repo;repo.placeholder='owner/repo';
    repo.setAttribute('aria-label','Repository');
    const branches=document.createElement('input');branches.type='text';branches.maxLength=1000;branches.value=detail.proposal.branches.join(', ');branches.placeholder='main, agent/*';
    branches.setAttribute('aria-label','Branches');
    const reposRow=document.createElement('div');reposRow.className='chat-action-access-row';reposRow.append(repos);
    const repoRow=document.createElement('div');repoRow.className='chat-action-access-row';repoRow.append(repo,branches);
    reach.append(reposRow,repoRow);
    const access=group('Access');
    access.append(choice('access','read','Read only',detail.proposal.access==='read'),
      choice('access','read_write','Read and write',detail.proposal.access==='read_write'));
    const extras=group('Extra permissions');
    const extra=name=>{const label=document.createElement('label');label.className='chat-action-access-choice';const input=document.createElement('input');input.type='checkbox';input.name=name;const span=document.createElement('span');span.textContent=name;label.append(input,span);return label;};
    const merge=extra('merge'),forcePush=extra('force_push'),deleteBranch=extra('delete_branch'),createRepo=extra('create_repo');
    merge.lastChild.textContent='Merge pull requests';
    forcePush.lastChild.textContent='Force push a branch';
    deleteBranch.lastChild.textContent='Delete branches';
    createRepo.lastChild.textContent='Create repositories';
    extras.append(merge,forcePush,deleteBranch,createRepo);
    const which=document.createElement('select');which.setAttribute('aria-label','Which agents');
    for(const [value,text] of [['this','Only this agent'],['all','All my agents']]){const option=document.createElement('option');option.value=value;option.textContent=text;which.append(option);}
    const expiry=document.createElement('select');expiry.setAttribute('aria-label','Expires');
    for(const [value,text] of [['0','Never'],['1','In 1 day'],['7','In 7 days'],['30','In 30 days']]){const option=document.createElement('option');option.value=value;option.textContent=text;expiry.append(option);}
    const options=group('Agents and expiry');options.append(which,expiry);
    const sync=()=>{
      const scope=body.querySelector('input[name=reach]:checked')?.value||'account';
      reposRow.hidden=scope!=='repos';repoRow.hidden=scope!=='branch';createRepo.disabled=scope!=='account';
      if(createRepo.disabled)createRepo.firstChild.checked=false;
    };
    for(const input of body.querySelectorAll('input[name=reach]'))input.addEventListener('change',sync);
    // The rarely changed choices wait behind one disclosure, so the card opens on what the agent asked.
    const more=document.createElement('details');more.className='chat-action-more';
    const moreHead=document.createElement('summary');moreHead.textContent='More options';more.append(moreHead,extras,options);
    body.append(...secretWarning(),reason,reach,access,more,status);
    sync();
    const grant=async()=>{
      const scopeKind=body.querySelector('input[name=reach]:checked')?.value||'account';
      const chosenRepos=scopeKind==='repos'?split(repos.value):[];
      const chosenRepo=scopeKind==='branch'?repo.value.trim():'';
      const chosenBranches=scopeKind==='branch'?split(branches.value):[];
      if(scopeKind==='repos'&&!chosenRepos.length){status.textContent='Enter at least one repository.';return repos.focus();}
      if(scopeKind==='branch'&&(!chosenRepo||!chosenBranches.length)){status.textContent='Enter the repository and at least one branch.';return (chosenRepo?branches:repo).focus();}
      status.textContent='Saving…';
      let saved;
      try{
        saved=await request(endpoint,'POST',{session,request_id:detail.requestId,expected_revision:detail.grantsRevision,
          scope_kind:scopeKind,repos:chosenRepos,repo:chosenRepo,branches:chosenBranches,
          access:body.querySelector('input[name=access]:checked')?.value||'read',
          allow:{merge:merge.firstChild.checked,force_push:forcePush.firstChild.checked,delete_branch:deleteBranch.firstChild.checked,create_repo:createRepo.firstChild.checked},
          agents:which.value,expires_days:Number(expiry.value)});
      }catch(error){status.textContent=error.message;return;}
      accessSaved=true;
      accessSlot.replaceChildren(card({title:provider+' access granted',message:(saved.reach||'Access')+' · '+((saved.access==='read')?'Read only':'Read and write')+'. The agent continues by itself.',actions:[{label:'Dismiss',kind:'neutral',run:clearAccess}]}));
    };
    body.onsubmit=guard(async event=>{event.preventDefault();await grant();});
    const node=card({title,body,actions:[
      {label:'Grant',kind:'approve',run:grant},
      // Cancel clears the request server-side, so the card disappears on every device.
      {label:'Cancel',kind:'neutral',run:async()=>{await request(endpoint+'/dismiss','POST',{session,request_id:detail.requestId}).catch(()=>{});clearAccess();}},
    ]});
    const shield=document.createElement('span');shield.className='chat-action-secure';shield.setAttribute('role','img');shield.setAttribute('aria-label','Access this agent may use');
    node.querySelector('.chat-action-heading').insertBefore(shield,node.querySelector('.chat-action-heading').children[0]);
    accessSlot.replaceChildren(node);
  }
  // Run status, observer approval and uncertain-outcome controls share the approval card UI. How an
  // interrupted run goes on is for the person who asked (can_decide); the chat's owner may end it.
  function showRun({run,active,canControl=false,expanded,renderRecovery,cancel,recover}) {
    if(run.status==='completed'||(!run.uncertain&&['queued','running','waiting_gate','waiting_external','failed','paused','stopped','cancelled'].includes(run.status)))return;
    // Only displayed fields form the signature; callbacks are keyed by the same run ID and remain equivalent.
    const sig=JSON.stringify([run.status,run.error||'',!!run.uncertain,run.pending||null,run.tool_failure||null,!!canControl,active?.id===run.id,run.can_decide!==false]);
    return upsert(runSlot,runCards,'runs',run.id,sig,()=>{
      let title=run.status+(run.error?' — '+run.error:''),body;const actions=[];
      if(run.pending&&run.status==='waiting_approval')title=run.pending.waiting_message||'Waiting for the authorized user';
      else {
        if((run.uncertain||run.status==='recovery')&&run.can_decide===false){
          title='This work was interrupted';
          body=document.createElement('p');body.textContent='The person who asked for it decides how it goes on.'+(canControl?' You can end it.':'');
          if(canControl)actions.push({label:'End run',kind:'deny',run:cancel});
        }
        else if((run.uncertain||run.status==='recovery')&&canControl){
          title='Run recovery';
          body=renderRecovery(run,{expanded,button:(label,fn)=>action(label,label==='Run again'||label==='Resume run'?'approve':label==='End run'?'deny':'neutral',fn),decide:recover,code:text=>createCodeBlock(text).wrap});
        }
        if(canControl&&active?.id===run.id)actions.push({label:'Cancel run',kind:'neutral',run:cancel});
      }
      return card({title,body,actions});
    });
  }
  function clearRuns(){runSlot.replaceChildren();runCards.clear();clearTools();}
  // Resolve an outstanding auto-mode prompt as denied/cancelled.
  function cancelMode() {
    finishMode?.(false);
  }
  // Replace the prior prompt and resolve from approve, deny, or Escape.
  function confirmMode(label) {
    cancelMode();
    return new Promise(resolve=>{
      const previous=document.activeElement;
      // Settle only the currently mounted prompt, restore focus if possible, and clear its DOM.
      const settle=accepted=>{
        if(finishMode!==settle)return;
        finishMode=null;
        modeSlot.replaceChildren();
        if(previous?.isConnected)previous.focus({preventScroll:true});
        resolve(accepted);
      };
      finishMode=settle;
      const node=card({
        title:'This will allow all write permitted tools',
        actions:[
          // These action callbacks resolve the confirmation promise; they do not issue a separate API request.
      {label:'Approve Auto mode',kind:'approve',run:()=>settle(true)},
          {label:'Deny',kind:'deny',run:()=>settle(false)}
        ]
      });
      // Escape denies the confirmation without changing session execution state.
      node.addEventListener('keydown',event=>{
        if(event.key==='Escape'){event.preventDefault();settle(false);}
      });
      modeSlot.replaceChildren(node);
      node.querySelector('.chat-action-deny').focus({preventScroll:true});
    });
  }
  // Show a pending approval, persist expansion in the caller's Set, and delegate decisions.
  // Approval cards are keyed by approval ID; an unchanged approval keeps its node across refreshes.
  // Someone who may not decide (can_decide false) sees the same card greyed, with who it waits for.
  function showTool(options) {
    const {approval,run,active}=options;
    const sig=JSON.stringify([approval,run?.id,active?.id===run?.id]);
    const node=upsert(toolSlot,toolCards,'tools',approval.id,sig,()=>buildTool(options));
    pendingApprovals=true;syncReport();return node;
  }
  function buildTool({approval,run,active,agentId,expanded,decide,cancel}) {
    const locked=approval.can_decide===false;
    // The raw arguments use the shared capped code surface with its top-right Copy control. The server
    // leaves them out for people they are private from; then the card names the tool only.
    const input=approval.messaging_binding||approval.arguments;
    const details=createCodeBlock(JSON.stringify(input??{},null,2)).wrap;
    details.id='approval-details-'+approval.id;
    details.hidden=!expanded.has(approval.id);
    const toggle=document.createElement('button');
    toggle.type='button';
    toggle.className='chat-action-detail-toggle';
    toggle.textContent=approval.name;
    toggle.title='Show tool call details';
    toggle.setAttribute('aria-controls',details.id);
    toggle.setAttribute('aria-expanded',String(!details.hidden));
    // Keep the caller-owned expansion Set in sync with the disclosure control.
    toggle.onclick=()=>{
      details.hidden=!details.hidden;
      if(details.hidden)expanded.delete(approval.id);
      else expanded.add(approval.id);
      toggle.setAttribute('aria-expanded',String(!details.hidden));
    };
    // A request to enter Auto offers Auto or Ask with approvals kept on; leaving Plan carries the
    // agreed plan, shown here, and denying it keeps planning.
    const toAuto=approval.name==='set_execution_mode'&&approval.arguments?.mode==='auto'&&!approval.repeat_of;
    // The engine offers "Remember this approval" only where a saved approval may apply.
    const saved=!locked&&!toAuto&&approval.remember&&typeof approval.remember==='object'?rememberPicker(approval.id,approval.remember,agentId):null;
    // The guard's question may be kept with the answer as a training example, unless unticked.
    const example=!toAuto&&approval.guard?.can_save===true?examplePicker():null;
    const plan=toAuto&&approval.arguments?.plan&&typeof approval.arguments.plan==='object'?approval.arguments.plan:null;
    // While a decision is being sent the card is busy and its buttons are off, so a double tap sends one
    // request; a failure is shown on the card and the buttons come back for a retry.
    let node=null;
    const error=document.createElement('p');error.className='chat-action-message chat-action-error';error.setAttribute('role','alert');error.hidden=true;
    const pending=fn=>async()=>{
      if(node.dataset.pending)return;
      node.dataset.pending='true';node.setAttribute('aria-busy','true');error.hidden=true;
      // Buttons that are off for good (a greyed card's) stay off afterwards.
      const buttons=[...node.querySelectorAll('.chat-action-actions button')].filter(button=>!button.disabled);buttons.forEach(button=>{button.disabled=true;});
      try{await fn();}
      catch(failure){error.textContent=(failure?.message||'Your decision was not sent')+'. Try again.';error.hidden=false;}
      finally{delete node.dataset.pending;node.removeAttribute('aria-busy');buttons.forEach(button=>{button.disabled=false;});}
    };
    const actions=toAuto?[
      {label:'Authorize Auto and continue',kind:'approve',run:pending(()=>decide('approve'))},
      {label:'Continue in Ask mode',kind:'neutral',run:pending(()=>decide('approve',{alternate_mode:'ask'}))},
      {label:plan?'Keep planning':'Deny',kind:'deny',run:pending(()=>decide('deny'))}
    ]:[
      // Decision callbacks are supplied by the panel and perform the authenticated API action.
      {label:approval.repeat_of ? 'Approve repeat' : approval.new_intent_confirmation ? 'Approve additional action' : 'Approve',kind:'approve',run:pending(()=>decide('approve',{...(saved?.choice()?{remember:saved.choice()}:{}),...example?.choice()}))},
      {label:'Deny',kind:'deny',run:pending(()=>decide('deny',{...example?.choice()}))}
    ];
    if(locked)for(const item of actions){item.disabled=true;item.run=()=>{};}
    if(active?.id===run.id&&run.can_stop!==false)actions.push({label:'Cancel run',kind:'neutral',run:pending(cancel)});
    const named=input==null?' '+(approval.name||'a tool call'):'';
    node=card({title:plan?'Start this plan':toAuto?'Switch to Auto mode':Array.isArray(approval.automation_tools)?'Approve this automation':approval.messaging_binding?'Approve agent message':approval.repeat_of ? 'Run this again?' : approval.new_intent_confirmation ? 'Next action after '+approval.separate_from : approval.guard_hold ? 'Did you ask for this?' : 'Need approval:'+named,details:toAuto||input==null?undefined:{toggle,body:details},actions});
    // The tool's repeat warning tells the user what approving may duplicate.
    if(approval.repeat_of&&typeof approval.repeat_warning==='string'){const text=document.createElement('p');text.textContent=approval.repeat_warning;node.insertBefore(text,node.lastChild);}
    // The agent's reason for repeating: required for high-risk repeats.
    if(approval.repeat_of&&typeof approval.repeat_reason==='string'&&approval.repeat_reason.trim()){const text=document.createElement('p');text.textContent='Reason: '+approval.repeat_reason;node.insertBefore(text,node.lastChild);}
    // The critical tool guard's verdict: which message it matched, or why it held the call.
    if(typeof approval.guard?.line==='string'){const text=document.createElement('p');text.textContent=approval.guard.line;node.insertBefore(text,node.lastChild);}
    if(approval.messaging_binding){const text=document.createElement('p');const b=approval.messaging_binding;text.textContent='From '+(b.source_title||b.source_session_id)+' to '+(b.target_title||b.target_session_id)+' · '+b.target_agent_id+' · '+b.delivery;node.insertBefore(text,node.lastChild);}
    if(Array.isArray(approval.automation_tools))node.insertBefore(automationTools(approval.automation_tools),node.lastChild);
    if(saved)node.insertBefore(saved.node,node.lastChild);
    if(example)node.insertBefore(example.node,node.lastChild);
    if(plan)node.insertBefore(planSummary(plan),node.lastChild);
    node.insertBefore(error,node.lastChild);
    if(locked){
      node.className+=' is-waiting';
      const row=node.querySelector('.chat-action-actions');
      for(const button of row.querySelectorAll('button'))if(button.disabled)button.setAttribute('aria-disabled','true');
      const text=document.createElement('p');text.className='chat-action-waiting';text.textContent=approval.waiting_message||'Waiting for the chat owner to decide';
      node.append(text);
    }
    return node;
  }
  // The critical tools an automation may use without asking again once this call is approved: each
  // tool, what it is for, and the values it is limited to.
  function automationTools(tools){
    const box=document.createElement('div');box.className='chat-action-automation';
    const text=(tag,value)=>{const el=document.createElement(tag);el.textContent=value;return el;};
    box.append(text('p','Approving also lets this automation use these tools without asking, every time it runs, until it ends or changes:'));
    const list=document.createElement('ul');
    for(const entry of tools){
      if(typeof entry?.tool!=='string')continue;
      const item=document.createElement('li');item.append(text('strong',entry.tool));
      if(typeof entry.purpose==='string'&&entry.purpose)item.append(document.createTextNode(' – '+entry.purpose));
      const only=Object.entries(entry.only&&typeof entry.only==='object'?entry.only:{});
      item.append(text('small',only.length?'Only with '+only.map(([key,value])=>key+': '+(typeof value==='string'?value:JSON.stringify(value))).join(', '):'With any details'));
      list.append(item);
    }
    box.append(list);return box;
  }
  // "Save this check": ticked by default; the choice goes with either answer.
  function examplePicker(){
    const node=document.createElement('div');node.className='chat-action-remember chat-action-example';
    const check=document.createElement('input');check.type='checkbox';check.checked=true;
    const label=document.createElement('label');label.className='chat-action-remember-toggle';label.append(check,document.createTextNode(' Save this check for training'));
    const about=document.createElement('small');about.textContent='Keeps your recent messages, this request and your answer to train the guard. Deleted with this chat.';
    node.append(label,about);
    return {node,choice:()=>({save_example:check.checked})};
  }
  // "Remember this approval": a checkbox, closed by default, that opens two pickers: Match (these
  // values or any values) and Where (this chat, or this agent in all the owner's chats when the
  // policy allows it). choice() is null while unticked.
  function rememberPicker(id,offer,agentId){
    const node=document.createElement('div');node.className='chat-action-remember';
    const check=document.createElement('input');check.type='checkbox';
    const label=document.createElement('label');label.className='chat-action-remember-toggle';label.append(check,document.createTextNode(' Remember this approval'));
    const pickers=document.createElement('div');pickers.className='chat-action-remember-pickers';pickers.hidden=true;
    const group=(title,name,options)=>{
      const set=document.createElement('fieldset');const legend=document.createElement('legend');legend.textContent=title;set.append(legend);
      options.forEach(([value,text],index)=>{const input=document.createElement('input');input.type='radio';input.name=name+'-'+id;input.value=value;input.checked=index===0;
        const option=document.createElement('label');option.append(input,document.createTextNode(' '+text));set.append(option);});
      return set;
    };
    const match=group('Match','remember-match',[['values','these values'],['any','any values']]);
    const reach=group('Where','remember-reach',offer.agent_wide===true?[['chat','this chat'],['agent','this agent, all my chats']]:[['chat','this chat']]);
    pickers.append(match,reach);
    // The agent's Permissions & Actions page lists, changes and revokes saved approvals.
    if(typeof agentId==='string'&&agentId){const manage=document.createElement('a');manage.className='chat-action-remember-manage';manage.textContent='Manage saved approvals →';
      manage.href='/app?tab=agents&agent='+encodeURIComponent(agentId)+'&agentView=permissions-actions';pickers.append(manage);}
    node.append(label,pickers);
    check.onchange=()=>{pickers.hidden=!check.checked;};
    const picked=set=>set.querySelector('input:checked')?.value;
    return {node,choice:()=>check.checked?{match:picked(match),reach:picked(reach)}:null};
  }
  // The plan an agent hands over when leaving Plan mode: its title, goal and numbered steps, as text.
  function planSummary(plan){
    // Collapsed to its title; the summary row expands the goal, criteria, notes and steps.
    const box=document.createElement('details');box.className='chat-action-plan';
    const text=(tag,value)=>{const el=document.createElement(tag);el.textContent=String(value);return el;};
    // One line while closed: the title gives way (ellipsis) so "Show more" always shows; open, the
    // title wraps whole and the hint reads "Show less".
    const head=document.createElement('summary');const title=text('span',typeof plan.title==='string'&&plan.title?plan.title:'Plan');title.className='chat-action-plan-title';
    const more=text('span','Show more');more.className='chat-action-plan-more';head.append(title,more);box.append(head);
    box.addEventListener('toggle',()=>{more.textContent=box.open?'Show less':'Show more';});
    for(const [label,key] of [['Goal','goal'],['Done when','criteria'],['Notes','notes']])if(typeof plan[key]==='string'&&plan[key])box.append(text('p',label+': '+plan[key]));
    const steps=document.createElement('ol');
    for(const step of Array.isArray(plan.checklist)?plan.checklist.slice(0,32):[])if(typeof step?.label==='string')steps.append(text('li',step.label));
    if(steps.children.length)box.append(steps);
    return box;
  }
  // Remove tool-approval cards without affecting a mode confirmation.
  function clearTools(){toolSlot.replaceChildren();toolCards.clear();pendingApprovals=false;syncReport();}
  // Cancel pending confirmation and remove both slots from the supplied composer host.
  function destroy(){cycle=null;roomObserver?.disconnect();globalThis.visualViewport?.removeEventListener?.('resize',fitRoom);cancelMode();clearRuns();clearSendError();clearCredential();host.replaceChildren();}
  // The Browser Control Allow site panel: an agent editor allows the site for themself (this chat
  // or all their chats with the agent, up to a day), for the agent's every user, or dismisses it. Session state like the access panel, so it follows every device.
  const siteSlot=document.createElement('div');host.insertBefore(siteSlot,credentialSlot);let siteKey='',siteDone=false;
  function clearSite(){siteSlot.replaceChildren();siteKey='';siteDone=false;}
  function showSite(detail,session){
    if(!detail){if(!siteDone)clearSite();return;}
    const key=session+':'+detail.requestId;if(key===siteKey)return;
    siteKey=key;siteDone=false;
    const body=document.createElement('div');body.className='chat-action-site';
    const where=document.createElement('p');where.className='chat-action-message';
    where.textContent='The agent asks to open '+detail.host+' and its subdomains in its private browser.';
    body.append(where);
    if(detail.reason){const why=document.createElement('p');why.className='chat-action-message';why.textContent=detail.reason;body.append(why);}
    const status=document.createElement('p');status.className='chat-action-message';status.setAttribute('role','status');status.setAttribute('aria-live','polite');
    // "Allow for me" remembers the site for the person answering: this chat or all their chats
    // with this agent, for 1, 8 or 24 hours (the server caps grants at a day).
    const pickers=document.createElement('div');pickers.className='chat-action-remember chat-action-remember-pickers';
    const group=(title,name,options)=>{
      const set=document.createElement('fieldset');const legend=document.createElement('legend');legend.textContent=title;set.append(legend);
      set.inputs=options.map(([value,text],index)=>{const input=document.createElement('input');input.type='radio';input.name=name+'-'+detail.requestId;input.value=value;input.checked=index===0;
        const option=document.createElement('label');option.append(input,document.createTextNode(' '+text));set.append(option);return input;});
      return set;
    };
    const reach=group('Allow for me in','site-reach',[['chat','this chat'],['agent','all my chats with this agent']]);
    const span=group('For','site-hours',[['1','1 hour'],['8','8 hours'],['24','24 hours']]);
    pickers.append(reach,span);
    const picked=set=>(set.inputs.find(input=>input.checked)||set.inputs[0]).value;
    body.append(pickers,status);
    const decide=decision=>async()=>{
      status.textContent=decision==='dismiss'?'Closing…':'Saving…';
      const payload={session,request_id:detail.requestId,decision};
      if(decision==='remember'){payload.scope=picked(reach);payload.hours=Number(picked(span));}
      try{await request('/browser/site-request','POST',payload);}
      catch(error){status.textContent=error.message;return;}
      // The server tells the agent, which continues by itself, so the panel just closes.
      clearSite();
    };
    siteSlot.replaceChildren(card({title:'Allow site',body,actions:[
      {label:'Allow for me',kind:'approve',run:decide('remember')},
      {label:'Allow for this agent',kind:'neutral',run:decide('allow')},
      // Dismiss clears the request server-side, so the panel disappears on every device.
      {label:'Dismiss',kind:'neutral',run:decide('dismiss')},
    ]}));
  }
  // "Send this issue report?" (docs/issue-reporting.md): the agent's report waits until the person
  // asked sends it. One report shows at a time, oldest first, and only while no other card or notice
  // shows above the composer (one composer card at a time). Each time it becomes visible its buttons
  // stay off for a second, so a tap meant for the card it replaced can't answer it; Send report sits
  // at the left, away from the spot other cards keep their main button. While an answer is sent
  // every button is off.
  const reportSlot=document.createElement('div');reportSlot.className='chat-action-reports';reportSlot.hidden=true;host.insertBefore(reportSlot,credentialSlot);
  let reportKey='',reportNode=null,reportArm=null,reportBusy=false,reportRefresh=null;
  const KIND={bug:['Problem',[['symptom','What happened'],['evidence','Evidence']]],improvement:['Idea',[['proposed_change','Change'],['benefit','Benefit']]],friction:['Something awkward',[['awkward','What was awkward'],['cost','What it cost']]]};
  const reportButtons=()=>[...(reportNode?.querySelectorAll('.chat-action-actions button')||[])];
  // Another card or notice above the composer, shown now (the report waits behind it).
  function otherCard(){
    if(pendingApprovals)return true;
    for(const node of host.querySelectorAll('.chat-action'))if(!reportSlot.contains(node)&&!node.closest('[hidden]'))return true;
    return false;
  }
  function armReport(){
    clearTimeout(reportArm);reportButtons().forEach(button=>{button.disabled=true;});
    const node=reportNode;
    reportArm=setTimeout(()=>{if(node===reportNode&&!reportSlot.hidden&&!reportBusy)reportButtons().forEach(button=>{button.disabled=false;});},1000);
  }
  function syncReport(){
    const hide=!reportNode||otherCard();
    if(reportSlot.hidden===hide)return;
    reportSlot.hidden=hide;if(!hide)armReport();
  }
  if(typeof MutationObserver==='function')new MutationObserver(()=>syncReport()).observe(host,{childList:true,subtree:true,attributes:true,attributeFilter:['hidden']});
  function clearReports(){clearTimeout(reportArm);reportSlot.replaceChildren();reportKey='';reportNode=null;reportSlot.hidden=true;}
  function showReports(detail,session,refresh){
    if(refresh)reportRefresh=refresh;
    const items=Array.isArray(detail?.items)?detail.items:[];
    if(!items.length){if(!reportBusy)clearReports();return;}
    const count=Number(detail.count)||items.length;
    const item=items[0];const key=session+':'+item.id+':'+count;
    if(key===reportKey||reportBusy){syncReport();return;}
    reportKey=key;
    const fields=item.fields||{};const [kind,rows]=KIND[fields.kind]||['Report',[]];
    const body=document.createElement('div');body.className='chat-action-report';
    const say=text=>{const p=document.createElement('p');p.className='chat-action-message';p.textContent=text;return p;};
    body.append(say('The agent wants to send this report to the app\u2019s administrators. Nothing is sent unless you press Send report.'));
    if(count>1)body.append(say('Report 1 of '+count));
    // The agent's words: their own heading (always in sight) over a framed box that scrolls.
    const head=document.createElement('div');head.className='chat-action-report-head';head.textContent='Written by the agent, not checked';
    const box=document.createElement('div');box.className='chat-action-report-box';box.tabIndex=0;box.setAttribute('aria-label','The agent\u2019s report');
    const line=(label,value)=>{if(!value)return;const row=document.createElement('p');const b=document.createElement('b');b.textContent=label+': ';row.append(b,document.createTextNode(String(value)));box.append(row);};
    line(kind+' \u00b7 Area',fields.feature);line('Title',fields.title);
    if(fields.priority&&fields.priority!=='normal')line('Priority',fields.priority);
    rows.forEach(([field,label])=>line(label,fields[field]));line('Error text',fields.error_signature);
    const more=document.createElement('div');more.className='chat-action-report-more';more.textContent='More below \u2193';more.hidden=true;
    const showMore=()=>{more.hidden=box.scrollTop+box.clientHeight>=box.scrollHeight-2;};
    box.addEventListener('scroll',showMore,{passive:true});
    if(typeof ResizeObserver==='function')new ResizeObserver(showMore).observe(box);
    body.append(head,box,more,say(detail.sent_as||'Sent under your account name, with a link to this chat, and kept. You can\u2019t take it back.'));
    if(detail.access)body.append(say(detail.access));
    const status=say('');status.setAttribute('role','status');status.setAttribute('aria-live','polite');body.append(status);
    let node=null;
    const finish=text=>{
      if(reportNode!==node)return;
      // Only an unexpected end is told (a notice also holds the next report back while it shows).
      clearReports();if(text)showNotification({key:'issue-report-answer',title:'Issue report',message:text,timeout:5000});
      reportRefresh?.();
    };
    const answer=value=>async()=>{
      if(reportBusy)return;
      reportBusy=true;node.setAttribute('aria-busy','true');reportButtons().forEach(button=>{button.disabled=true;});
      status.textContent=value==='send'?'Sending\u2026':'Saving\u2026';
      try{
        const reply=await request('/sessions/'+encodeURIComponent(session)+'/issue-reports/'+encodeURIComponent(item.id),'POST',{answer:value});
        reportBusy=false;
        finish(reply?.already_sent?'This report was already sent.':'');
      }catch(error){
        reportBusy=false;node.removeAttribute('aria-busy');
        // Answered elsewhere (another device, or a reply that was lost): close, and say so.
        if(error?.status===404){finish('This report was already answered.');return;}
        status.textContent=error?.message||'Your answer was not sent. Try again.';
        reportButtons().forEach(button=>{button.disabled=false;});
      }
    };
    node=card({title:'Send this issue report?',body,keepOrder:true,actions:[
      {label:'Send report',kind:'approve',run:answer('send'),disabled:true},
      {label:'Don\u2019t send',kind:'neutral',run:answer('dont_send'),disabled:true},
      {label:'Don\u2019t ask again in this chat',kind:'neutral',run:answer('quiet'),disabled:true},
    ]});
    node.classList.add('chat-action-report-card');
    reportSlot.replaceChildren(node);reportNode=node;
    reportSlot.hidden=true;syncReport();
  }
  return {confirmMode,cancelMode,showTool,clearTools,showRun,clearRuns,beginRuns,endRuns,showSendError,clearSendError,showCredential,clearCredential,showAccess,clearAccess,showSite,clearSite,showReports,clearReports,destroy};
}
