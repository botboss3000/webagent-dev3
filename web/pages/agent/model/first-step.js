'use strict';
import { planAddress } from '../../../components/plan-panel/payment.js';

// The first step for an agent without a model, above its empty model list: what the owner can do now.
// Catalog models are offered only when the plan or credit pays for them; own models always.
const p=(text)=>{const el=document.createElement('p');el.textContent=text;return el;};

/** Shows or hides the card in `host`: `needed` is whether the agent has no model. */
export function createFirstStep(host,request){
  let drawn=false;
  host.className='model-first-step';host.hidden=true;host.setAttribute('role','note');
  return async needed=>{
    host.hidden=!needed;
    if(!needed||drawn)return;
    drawn=true;
    const choices=await request('/models/me/catalog').catch(()=>({}));
    const title=document.createElement('strong');title.textContent='First step: give this agent a model';
    const own=choices.can_byo!==false,locked=choices.locked_platform_models?.length>0;
    const parts=[title,p('It cannot answer until it has one.')];
    if(choices.available_platform_models?.length)parts.push(p('Pick a catalog model below. '+(own?'Or choose another provider there and connect your own model.':'')));
    else{
      if(own)parts.push(p('Connect your own model: choose its provider below, and enter your key or sign in.'));
      if(locked){
        const buy=document.createElement('a');buy.className='btn';buy.href=planAddress();buy.textContent='See plan and credit';
        parts.push(p((own?'Or use a catalog model: it':'Catalog models: this')+' '+choices.locked_label.replace(/^Needs/,'needs')+'.'),buy);
      }else if(!own)parts.push(p('No model is open to your account yet. Contact the administrator.'));
    }
    host.replaceChildren(...parts);
  };
}
