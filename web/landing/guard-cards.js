// The app's real tool approval card on the public landing page, built by the same code the chat
// uses (web/chat/core/approval-card.js) from sample approval data. Its buttons only change this
// page: decide() records the answer here and calls the demo's own callback; nothing is sent.
// landing.js loads this module, and guard-cards.css with it, the first time a demo shows a card.
import {buildApprovalCard} from '/web/chat/core/approval-card.js';
import {helpAskCard} from '/web/chat/sharing/help-ask-card.js';

const said={approve:'Approved',deny:'Denied'};
// approval: the fields the app's run poll gives a pending call (docs/tool-policy.md, section 8).
// onDecide(decision, extra) runs after the card shows the answer; allow(), when given and false,
// leaves the card unanswered (the demo's person on screen may not answer it).
export function approvalCard(approval,{onDecide,allow,note='Demo only: nothing was sent.'}={}) {
  const wrap=document.createElement('div');wrap.className='gc';wrap.dataset.guardCard='';
  let done=false;
  const decide=async(decision,extra={})=>{
    if(done)return;if(allow&&!allow()){onDecide?.(null,extra);return;}done=true;
    const node=wrap.firstChild;node.classList.add('gc-done');node.dataset.decision=decision;
    // The card turns its buttons back on when decide() returns (in the app the answered card is
    // then removed); here the answered card stays, so they go off again just after.
    const off=()=>node.querySelectorAll('.chat-action-actions button,input').forEach(control=>{control.disabled=true;});off();setTimeout(off,0);
    const line=document.createElement('p');line.className='gc-said';line.setAttribute('role','status');
    line.textContent=said[decision]+'. '+note;node.append(line);
    onDecide?.(decision,extra);
  };
  wrap.append(buildApprovalCard({approval,run:{id:'demo'},active:null,expanded:new Set(),decide,cancel:()=>{}}));
  return wrap;
}

// The app's real "Ask a person for help" card (web/chat/sharing/help-ask-card.js), which the chat's
// owner sees before anybody is alerted. onDecide gets true for Ask for help, false for Not now.
export function helpCard({agent,reason,onDecide}) {
  const wrap=document.createElement('div');wrap.className='gc';wrap.dataset.guardCard='';
  let done=false;
  const answer=(allow)=>{
    if(done)return;done=true;const node=wrap.firstChild;node.classList.add('gc-done');node.dataset.decision=allow?'ask':'not_now';
    node.querySelectorAll('button').forEach(button=>{button.disabled=true;});
    const line=document.createElement('p');line.className='gc-said';line.setAttribute('role','status');
    line.textContent=(allow?'Asked for help.':'Not now.')+' Demo only: nothing was sent.';node.append(line);
    onDecide?.(allow);
  };
  wrap.append(helpAskCard({agent,reason,answer}));
  return wrap;
}
