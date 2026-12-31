// Locates single-flight PKCE redemption, popup completion, bounded polling, and terminal popup/expiry handling.
// Popup messages are the fast path; bounded polling recovers a lost notification.
// A single in-flight redemption preserves the server's one-use PKCE handoff.
// The Connect handshake: the popup asks its opener for the challenge ('ready'), the widget frame
// answers ('challenge'), and after consent the popup hands that frame the one-time redemption code
// ('authorized'), with the chat to open for somebody who joined it by a link made on this website. Each side accepts a message only from the other window on this page's own origin.

/** Namespace of the Connect messages between a widget frame and its sign-in popup. */
export const HANDOFF='webagent.widget.auth';

/** The Connect message in `event` when it comes from `source` on `origin`; null otherwise. */
export function handoffMessage(event,source,origin){
 if(!source||event.source!==source||event.origin!==origin)return null;
 const data=event.data;
 return data&&typeof data==='object'&&data.namespace===HANDOFF&&typeof data.type==='string'?data:null;
}

/** The widget frame's message listener for its Connect `popup`: answers each 'ready' with the
 * challenge and passes the one-time code of that challenge, and the chat to open ('' for none), to
 * `authorized`. */
export function connectListener(popup,origin,challengeId,authorized){
 return(event)=>{
  const data=handoffMessage(event,popup,origin);
  if(data?.type==='ready')popup.postMessage({namespace:HANDOFF,type:'challenge',challenge_id:challengeId},origin);
  else if(data?.type==='authorized'&&data.challenge_id===challengeId&&typeof data.redeem_code==='string')authorized(data.redeem_code,typeof data.session_id==='string'?data.session_id:'');
 };
}
/** Watches a popup authorization challenge. One redemption runs at a time; complete triggers immediate redemption, while one-second polling checks closure/expiry and retries every tenth tick. Returns complete/cancel controls. */
export function watchAuthorization({redeem,connected,ended,isClosed,isExpired,setIntervalFn=setInterval,clearIntervalFn=clearInterval}){
 let stopped=false,inFlight=null,ticks=0,timer;
 // Purpose: Stop future polling and redemption attempts.
 function cancel(){stopped=true;clearIntervalFn(timer)}
 // Purpose: Redeem once at a time; report errors only on explicit completion or terminal popup/expiry state.
 function attempt(final=false){
  if(stopped)return Promise.resolve();if(inFlight)return inFlight;
  inFlight=Promise.resolve().then(redeem).then(async value=>{if(stopped)return;cancel();try{await connected(value)}catch(error){ended(error)}}).catch(error=>{if(!stopped&&(final||isClosed()||isExpired())){cancel();ended(error)}}).finally(()=>{inFlight=null});return inFlight;
 }
 timer=setIntervalFn(()=>{if(stopped)return;if(isClosed()||isExpired())void attempt(true);else if(++ticks%10===0)void attempt()},1000);
 // Methods: complete requests immediate redemption; cancel stops polling without starting another request.
 return {complete:()=>attempt(true),cancel};
}
