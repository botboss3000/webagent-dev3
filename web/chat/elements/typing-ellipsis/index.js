// Owns modular chat elements.
// Typing ellipsis uses public run state and never requests private activity.
import {isLive} from '../../controls/session-dropdown/row.js';
/** Own a simple activity indicator; an optional action can open a transcript later. */
export function createTypingEllipsis({onActivate}={}) {
  const element=document.createElement(onActivate?'button':'div');
  element.className='chat-typing-ellipsis';element.hidden=true;
  element.setAttribute('aria-label','Agent is working');
  if(onActivate){element.type='button';element.addEventListener('click',onActivate);}
  else element.setAttribute('role','status');
  for(let i=0;i<3;i++){const dot=document.createElement('span');dot.setAttribute('aria-hidden','true');element.append(dot);}
  return {element,
    // Shown while any run is live (isLive, docs/live-activity.md); hiding also stops the animation.
    update(runs,{enabled=true}={}){element.hidden=!enabled||!runs.some(run=>isLive({run_status:run.status||run.state}));},
    // Remove any optional activation handler and the mount-owned DOM.
    dispose(){if(onActivate)element.removeEventListener('click',onActivate);element.remove();}};
}
