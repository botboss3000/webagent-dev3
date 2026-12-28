// "Limits": how many people and new guests this agent serves, within the owner's plan.
import {createConfigList} from '../../../components/config-rows/config-rows.js';
import {createLimitRow,node} from './parts.js';

const lowest=(...numbers)=>{const set=numbers.filter(number=>number!=null);return set.length?Math.min(...set):null;};

/** The group's state for its row in the list. */
export function limitsState(agent) {
  const plan=agent.owner_limits||{},access=agent.member_access;
  const month=lowest(access.max_users,plan.agent_users),once=lowest(access.max_users_at_once,plan.agent_users_at_once);
  return [month==null?'Any number of people':'Up to '+month+' people in 30 days',once==null?'':once+' at once'].filter(Boolean).join(', ');
}

/** `embed` holds the widget settings, whose record carries New guests per day; null when unreadable. */
export function renderLimits(body,{agent,saveAccess,embed,saveGuests}) {
  const {owner_limits,member_access:access,can_manage:manage,visitor_messages:messages}=agent(),plan=owner_limits||{};
  body.replaceChildren(node('p','A number of people or guests above the owner\'s plan counts as the plan\'s limit.','ac-hint'));
  const list=createConfigList(body,{label:'People limits'});
  for(const [key,planKey,title,hint] of [
    ['max_users','agent_users','People in the last 30 days','At this limit new people are refused; people already using the agent keep working.'],
    ['max_users_at_once','agent_users_at_once','People at once','When this many people have replies going, anyone else waits in line and their reply starts when a place frees. Waiting messages never expire. Higher plans allow more people at once.']])
    createLimitRow(list,{title,hint,value:access[key],placeholder:plan[planKey]!=null?'Plan limit: '+plan[planKey]:'No limit',empty:'the plan\'s limit',disabled:!manage,
      save:value=>saveAccess({[key]:value})});
  if(agent().private)return;
  body.append(node('h4','Visitors and guests','ac-subheading'));
  if(embed())createLimitRow(createConfigList(body,{label:'Guest limits'}),{title:'New guests per day',value:embed().config.new_guests_per_day,placeholder:'App limit',empty:'the app\'s limit',disabled:!manage,
    hint:access.visitor_access?'A visitor becomes a guest with their first message, through the link and the website widget together. When the day\'s number is used up, new visitors see "This agent is busy, try later". Saving a new number asks open website widgets to connect again.'
      :'Counts only when visitors can use this agent.',
    save:async value=>{await saveGuests(value);drawFacts();}});
  const facts=node('div','','member-new-guests');body.append(facts);
  drawFacts();
  // The day's numbers; the server gives none while visitors can't use the agent.
  function drawFacts() {
    const guests=agent().new_guests;facts.replaceChildren();if(!guests)return;
    const daily=messages?.now,start=plan.visitor_daily_turns;
    // `paying` comes only for the owner and administrators of the app.
    const from=messages?.paying?'set on the Visitor level'+(start!=null?'; the owner\'s plan starts it at '+start:'')
      :messages?.paying===false?'the Visitor level'+(start!=null?', capped by the owner\'s plan at '+start:''):'the Visitor level and the owner\'s plan';
    const perVisitor=!messages?'unknown':daily==null?'no limit from this agent (set one on the Visitor level)':daily+' ('+from+')';
    const source=guests.plan_limit!=null&&guests.own_limit!=null?'the lower of the owner\'s plan ('+guests.plan_limit+') and this agent\'s own number ('+guests.own_limit+')'
      :guests.plan_limit!=null?'the owner\'s plan; this agent sets no lower number'
      :guests.own_limit!=null?'this agent\'s own number; the owner\'s plan sets no limit'
      :'the app\'s default; neither the owner\'s plan nor this agent sets a number';
    for(const text of ['New guests allowed now: '+guests.per_day+' per day ('+source+').','New guests in the last 24 hours: '+guests.last_24_hours+'.',
      'Messages per visitor per 24 hours: '+perVisitor+'.',
      'Guest chats are kept '+guests.retention_days+' days after their last use ('+(plan.guest_retention_days!=null?'the owner\'s plan':'the app\'s default')+'), then '
        +(guests.archive_days>0?'kept for the owner '+guests.archive_days+' more days in the Guest archive, then deleted.':'deleted.')])facts.append(node('p',text));
  }
}
