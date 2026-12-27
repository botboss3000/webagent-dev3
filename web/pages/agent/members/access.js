// "Who can use this agent": the two choices, and the open link of the app.
import { brand } from '../../../shared-assets/brand/brand.js';
import {createActionRow,createChoiceRow,createConfigList,createToggleRow} from '../../../components/config-rows/config-rows.js';
import {node} from './parts.js';

/** The group's state for its row in the list. */
export function accessState(agent) {
  if(agent.private)return 'Private: only people you add';
  const access=agent.member_access;
  if(!access.visitor_access)return 'Registered: people with an account';
  return 'Visitors: anyone, open link '+(access.share_link?'on':'off');
}

/** Draws the choice; the link rows below it are redrawn after each save, as they depend on it. */
export function renderAccess(body,{agentId,agent,saveAccess}) {
  body.replaceChildren();
  const manage=agent().can_manage;
  if(agent().private){
    // The server keeps this agent private whatever is stored, so there is no choice to offer.
    body.append(node('p','This agent is built into the app and stays private. Only the people you add under People can use it.','ac-hint'));
    return;
  }
  createChoiceRow(createConfigList(body,{label:'Who can use this agent'}),{title:'Who can use this agent',disabled:!manage,
    value:agent().member_access.visitor_access?'visitors':'registered',
    options:[{value:'registered',title:'Registered',hint:'People need an account. Everyone who signs in can use the agent as a Member. Visitors can\'t use it anywhere: not through the link, your website widget or outside agents.'},
      {value:'visitors',title:'Visitors',hint:'Anyone can use the agent without an account, at the Visitor level. People who sign in are Members.'}],
    onSave:async value=>{await saveAccess({visitor_access:value==='visitors'});drawLink();}});
  const links=node('div','','member-links');body.append(links);
  const link=location.origin+'/app#/chat/'+encodeURIComponent(agent().short_name||agentId);
  function drawLink() {
    const {member_access:access,owner_limits:plan}=agent(),excluded=plan?.public_visitors===false;
    const list=createConfigList(node('div'),{label:`Share a ${brand.name} link`});
    createToggleRow(list,{title:`Share a ${brand.name} link`,value:Boolean(access.share_link),disabled:!manage||(excluded&&!access.share_link),
      hint:excluded?'The owner\'s plan does not include visitors through a link. Visitors can still use your website widget.'
        :access.visitor_access?'Visitors can chat through the link below. While this is off they can only use your website widget. People with an account can always use the link.'
        :'Matters only when visitors can use this agent. Now only people with an account can use the link.',
      onSave:value=>saveAccess({share_link:value})});
    const copy=createActionRow(list,{title:'Link to this agent',hint:link,actions:[{label:'Copy link',onClick:async()=>{
      try{await navigator.clipboard.writeText(link);}catch{throw Error('Could not copy. Select the link above instead.');}
      copy.buttons[0].textContent='Copied';setTimeout(()=>{copy.buttons[0].textContent='Copy link';},1500);}}]});
    copy.row.classList.add('member-link');
    links.replaceChildren(list);
  }
  drawLink();
  body.append(node('p','You can give one person another level, or block them, under People. That counts before this choice.','ac-hint'));
}
